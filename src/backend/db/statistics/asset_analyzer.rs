/// 查询资产趋势 payload，聚合账单流水、账户余额和图例数据。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn query_postgres_asset_trends_payload(
    pool: &PostgresPool,
    user_id: UserId,
    start_date: NaiveDate,
    end_date: NaiveDate,
) -> DbResult<Value> {
    let user_id = UserScope::new(user_id).bind_value()?;
    // An account move must not expose new ledger legs against the old account set.
    let mut tx = pool
        .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .await?;
    let accounts = load_postgres_statistics_accounts(&mut *tx, user_id).await?;
    let replay =
        load_postgres_asset_replay(&mut *tx, user_id, &accounts, start_date, end_date).await?;
    tx.commit().await?;
    let days = build_asset_trends_from_ledger(
        &replay.bills_by_date,
        &accounts,
        &replay.opening_deltas,
        start_date,
        end_date,
    )
    .map_err(|error| DbError::InvalidOperation(error.to_string()))?;
    let legend = build_asset_trend_legend(&accounts, &days);
    Ok(json!({
        "items": days,
        "legend": legend
    }))
}

/// Query the home overview in original-currency minor units, without display FX.
pub async fn query_postgres_transaction_amount_period(
    pool: &PostgresPool,
    user_id: UserId,
    start_time: i64,
    end_time: i64,
    start_date: String,
    end_date: String,
) -> DbResult<TransactionAmountPeriodResult> {
    query_postgres_filtered_transaction_amount_period(
        pool,
        user_id,
        start_time,
        end_time,
        start_date,
        end_date,
        &TransactionAmountExclusions::default(),
    )
    .await
}

#[derive(Debug, Default)]
pub struct TransactionAmountExclusions {
    pub account_ids: Vec<i64>,
    pub category_ids: Vec<i64>,
}

pub async fn query_postgres_filtered_transaction_amount_period(
    pool: &PostgresPool,
    user_id: UserId,
    start_time: i64,
    end_time: i64,
    start_date: String,
    end_date: String,
    exclusions: &TransactionAmountExclusions,
) -> DbResult<TransactionAmountPeriodResult> {
    let parse_date = |value: &str| {
        value
            .parse::<NaiveDate>()
            .map_err(|error| DbError::InvalidOperation(error.to_string()))
    };
    let window = TransactionAmountWindow {
        start_time,
        end_time,
        start_date: parse_date(&start_date)?,
        end_date: parse_date(&end_date)?,
    };
    let mut results =
        query_postgres_transaction_amount_windows(pool, user_id, &[window], exclusions).await?;
    Ok(results.remove(0))
}

/// Original Unix endpoints for the response and inclusive wall-clock dates for filtering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransactionAmountWindow {
    pub start_time: i64,
    pub end_time: i64,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
}

// $1 scopes the principal allocations, $2/$3 are parallel arrays of inclusive dates.
// Tag the bounds (not the indexed column) as UTC, independent of the session timezone.
fn statistics_window_ctes() -> String {
    format!(
        r#"WITH RECURSIVE {}, windows AS (
            SELECT position - 1 AS ordinal,
                   start_date::timestamp AT TIME ZONE 'UTC' AS window_start,
                   (end_date + 1)::timestamp AT TIME ZONE 'UTC' AS window_end
            FROM UNNEST($2::date[], $3::date[]) WITH ORDINALITY AS w(start_date, end_date, position)
        )"#,
        crate::matching::transfer_accounting::TRANSFER_PRINCIPAL_ALLOCATIONS_CTE_USER_PARAM_1,
    )
}

/// Return one result per input, in order, even for empty, identical or overlapping windows.
pub async fn query_postgres_transaction_amount_windows(
    pool: &PostgresPool,
    user_id: UserId,
    windows: &[TransactionAmountWindow],
    exclusions: &TransactionAmountExclusions,
) -> DbResult<Vec<TransactionAmountPeriodResult>> {
    let user_id = UserScope::new(user_id).bind_value()?;
    let mut results = windows
        .iter()
        .map(|window| TransactionAmountPeriodResult {
            start_time: window.start_time,
            end_time: window.end_time,
            amounts: Vec::new(),
            unknown_currency_income_count: 0,
            unknown_currency_expense_count: 0,
        })
        .collect::<Vec<_>>();
    if windows.is_empty() {
        return Ok(results);
    }
    let (starts, ends): (Vec<_>, Vec<_>) =
        windows.iter().map(|w| (w.start_date, w.end_date)).unzip();
    let mut query_sql = statistics_window_ctes();
    query_sql.push_str(r#", excluded_categories(id) AS (
            SELECT id FROM categories WHERE user_id = $1 AND id = ANY($5)
            UNION
            SELECT child.id FROM categories child JOIN excluded_categories parent ON child.parent_id = parent.id
            WHERE child.user_id = $1
        ), eligible AS (
            SELECT w.ordinal, lower(trim(b.transaction_type)) IN ('income', '收入', '2') AS is_income,
                   GREATEST(0::numeric, ABS(b.amount_cents::numeric) - COALESCE(tpa.allocated_cents, 0::numeric)) AS cents,
                   b.standard_payload->'currency' AS currency_evidence,
                   NULLIF(UPPER(BTRIM(b.standard_payload->>'currency')), '') AS bill_currency,
                   UPPER(BTRIM(a.currency)) AS account_currency
            FROM windows w JOIN bills b ON b.occurred_at >= w.window_start AND b.occurred_at < w.window_end
            LEFT JOIN accounts a ON a.user_id = b.user_id AND a.id = COALESCE(b.source_account_id, b.account_id)
            LEFT JOIN transfer_principal_allocations tpa ON tpa.bill_id = b.id
            WHERE b.user_id = $1 AND NOT b.is_deleted
              AND lower(trim(b.transaction_type)) IN ('income', '收入', '2', 'expense', '支出', '3')
              AND NOT ARRAY[b.account_id,b.source_account_id,b.target_account_id,b.transfer_target_account_id] && $4::bigint[]
              AND NOT EXISTS (SELECT 1 FROM excluded_categories WHERE id = b.category_id)
              AND (COALESCE(tpa.allocated_cents, 0::numeric) = 0 OR GREATEST(0::numeric, ABS(b.amount_cents::numeric) - tpa.allocated_cents) > 0)
        ), resolved AS (
            SELECT ordinal, is_income, cents, CASE
                WHEN currency_evidence IS NULL OR currency_evidence = 'null'::jsonb
                  OR (jsonb_typeof(currency_evidence) = 'string' AND bill_currency IS NULL)
                THEN CASE WHEN account_currency ~ '^[A-Z]{3}$' THEN account_currency END
                WHEN jsonb_typeof(currency_evidence) = 'string' AND bill_currency ~ '^[A-Z]{3}$'
                  AND (account_currency IS NULL OR account_currency = bill_currency)
                THEN bill_currency
                ELSE NULL END AS currency
            FROM eligible
        )
        SELECT ordinal, currency,
               COALESCE(SUM(cents) FILTER (WHERE is_income AND currency IS NOT NULL), 0)::bigint AS income_amount_cents,
               COALESCE(SUM(cents) FILTER (WHERE NOT is_income AND currency IS NOT NULL), 0)::bigint AS expense_amount_cents,
               COUNT(*) FILTER (WHERE is_income) AS income_count,
               COUNT(*) FILTER (WHERE NOT is_income) AS expense_count
        FROM resolved GROUP BY ordinal, currency ORDER BY ordinal, currency NULLS LAST
        "#);
    let rows = sqlx::query(&query_sql)
        .bind(user_id)
        .bind(starts)
        .bind(ends)
        .bind(&exclusions.account_ids)
        .bind(&exclusions.category_ids)
        .fetch_all(pool)
        .await?;
    for row in rows {
        let result = &mut results[row.try_get::<i64, _>("ordinal")? as usize];
        if let Some(currency) = row.try_get::<Option<String>, _>("currency")? {
            result.amounts.push(TransactionAmountBucket {
                currency,
                income_amount_cents: row.try_get("income_amount_cents")?,
                expense_amount_cents: row.try_get("expense_amount_cents")?,
            });
        } else {
            result.unknown_currency_income_count = row.try_get("income_count")?;
            result.unknown_currency_expense_count = row.try_get("expense_count")?;
        }
    }
    Ok(results)
}

/// 查询统计分析报告 payload，按请求周期加载账单并构造报告。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn query_postgres_statistics_analyzer_report_payload(
    pool: &PostgresPool,
    user_id: UserId,
    period: &str,
) -> DbResult<Value> {
    let user_id = UserScope::new(user_id).bind_value()?;
    let today = Local::now().date_naive();
    let range = statistics_analyzer_period_range(period, today);
    let filters = StatisticsBillFilters {
        start_date: Some(range.start_date.clone()),
        end_date: Some(range.end_date.clone()),
        ..StatisticsBillFilters::default()
    };
    let bills = load_postgres_statistics_bills(pool, user_id, &filters).await?;
    let generated_at = Local::now().naive_local().to_string();
    Ok(build_statistics_analyzer_report(
        period,
        &range,
        &bills,
        &generated_at,
    ))
}

/// 查询统计分析趋势 payload，按过去 12 个周期聚合可选分类数据。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn query_postgres_statistics_analyzer_trends_payload(
    pool: &PostgresPool,
    user_id: UserId,
    period: &str,
    category: Option<&str>,
) -> DbResult<Value> {
    let user_id = UserScope::new(user_id).bind_value()?;
    let today = Local::now().date_naive();
    let windows = (1..=12)
        .rev()
        .filter_map(|offset| analyzer_trend_period_window(period, today, offset))
        .collect::<Vec<_>>();
    let mut buckets: Vec<StatisticsAnalyzerTrendBucket> = windows
        .iter()
        .map(|(key, _, _)| build_statistics_analyzer_trend_bucket(key, &[]))
        .collect();
    let (starts, ends): (Vec<_>, Vec<_>) =
        windows.iter().map(|(_, start, end)| (*start, *end)).unzip();
    let mut query_sql = QueryBuilder::<Postgres>::new(statistics_window_ctes());
    // Match str::trim, as in category_path.rs; PostgreSQL trim(text) only strips spaces.
    const POSTGRES_RUST_WHITESPACE_CHARS_SQL: &str = r#"U&' \0009\000A\000B\000C\000D\0085\00A0\1680\2000\2001\2002\2003\2004\2005\2006\2007\2008\2009\200A\2028\2029\202F\205F\3000'"#;
    query_sql.push(format!(r#", eligible AS (
            SELECT w.ordinal, lower(btrim(b.transaction_type, {POSTGRES_RUST_WHITESPACE_CHARS_SQL})) IN ('income', '收入') AS is_income,
                   GREATEST(0::numeric, ABS(b.amount_cents::numeric) - COALESCE(tpa.allocated_cents, 0::numeric))::bigint AS cents
            FROM windows w JOIN bills b ON b.occurred_at >= w.window_start AND b.occurred_at < w.window_end
            LEFT JOIN transfer_principal_allocations tpa ON tpa.bill_id = b.id
            LEFT JOIN categories c ON c.user_id = b.user_id AND c.id = b.category_id
            WHERE b.user_id = $1 AND NOT b.is_deleted
              AND lower(btrim(b.transaction_type, {POSTGRES_RUST_WHITESPACE_CHARS_SQL})) IN ('income', '收入', 'expense', '支出')
              AND ($4::text IS NULL OR "#));
    push_postgres_bill_main_category_expr(&mut query_sql);
    query_sql.push(
        r#" = $4)
        )
        SELECT ordinal,
               COALESCE(SUM(cents) FILTER (WHERE is_income), 0)::bigint AS income_cents,
               -COALESCE(SUM(cents) FILTER (WHERE NOT is_income), 0)::bigint AS expense_cents,
               SUM(CASE WHEN is_income THEN cents ELSE -cents END)::bigint AS net_cents
        FROM eligible GROUP BY ordinal"#,
    );
    let rows = sqlx::query(query_sql.sql())
        .bind(user_id)
        .bind(starts)
        .bind(ends)
        .bind(category.filter(|value| !value.trim().is_empty()))
        .fetch_all(pool)
        .await?;
    for row in rows {
        let bucket = &mut buckets[row.try_get::<i64, _>("ordinal")? as usize];
        bucket.income_cents = row.try_get("income_cents")?;
        bucket.expense_cents = row.try_get("expense_cents")?;
        bucket.net_cents = row.try_get("net_cents")?;
    }
    Ok(build_statistics_analyzer_trends_result(
        period, category, &buckets,
    ))
}

/// 查询统计分析对比 payload，按指定 compare_type 构建对比结果。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn query_postgres_statistics_analyzer_comparison_payload(
    pool: &PostgresPool,
    user_id: UserId,
    period: &str,
    compare_type: &str,
) -> DbResult<Value> {
    let user_id = UserScope::new(user_id).bind_value()?;
    let today = Local::now().date_naive();
    let range = statistics_analyzer_period_range(period, today);
    let filters = StatisticsBillFilters {
        start_date: Some(range.start_date),
        end_date: Some(range.end_date),
        ..StatisticsBillFilters::default()
    };
    let bills = load_postgres_statistics_bills(pool, user_id, &filters).await?;
    Ok(build_statistics_analyzer_comparison_result(
        period,
        compare_type,
        &bills,
    ))
}

/// 查询统计分析分类 payload，按主分类筛选并汇总子分类支出。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn query_postgres_statistics_analyzer_category_payload(
    pool: &PostgresPool,
    user_id: UserId,
    period: &str,
    main_category: Option<&str>,
) -> DbResult<Value> {
    let user_id = UserScope::new(user_id).bind_value()?;
    let today = Local::now().date_naive();
    let range = statistics_analyzer_period_range(period, today);
    let filters = StatisticsBillFilters {
        start_date: Some(range.start_date),
        end_date: Some(range.end_date),
        ..StatisticsBillFilters::default()
    };
    let mut bills = load_postgres_statistics_bills(pool, user_id, &filters).await?;
    if let Some(main_category) = main_category.filter(|value| !value.trim().is_empty()) {
        bills.retain(|bill| bill.main_category == main_category);
    }
    Ok(build_statistics_analyzer_category_result(
        period,
        main_category,
        &bills,
    ))
}

/// 查询净资产 payload，基于账户当前余额构造资产/负债快照。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn query_postgres_net_worth_payload(
    pool: &PostgresPool,
    user_id: UserId,
) -> DbResult<Value> {
    let user_id = UserScope::new(user_id).bind_value()?;
    let accounts = load_postgres_statistics_accounts(pool, user_id).await?;
    Ok(json!(build_net_worth_snapshot(&accounts)))
}

/// 查询统计日历 payload，合并账单事件和周期账单投影。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn query_postgres_calendar_events_payload(
    pool: &PostgresPool,
    user_id: UserId,
    start_date: NaiveDate,
    end_date: NaiveDate,
) -> DbResult<CalendarEventsData> {
    let user_id = UserScope::new(user_id).bind_value()?;
    let filters = StatisticsBillFilters {
        start_date: Some(start_date.to_string()),
        end_date: Some(end_date.to_string()),
        ..StatisticsBillFilters::default()
    };
    let bills = load_postgres_statistics_bills(pool, user_id, &filters).await?;
    let recurring_rules = load_postgres_calendar_recurring_rules(pool, user_id).await?;
    Ok(build_calendar_events_data(
        &bills,
        &recurring_rules,
        start_date,
        end_date,
    ))
}

/// 查询统计洞察异常摘要 payload，按最近月份窗口分析异常交易。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn query_postgres_insight_anomaly_summary_payload(
    pool: &PostgresPool,
    user_id: UserId,
    analyzed_months: u32,
    today: NaiveDate,
) -> DbResult<Value> {
    let user_id = UserScope::new(user_id).bind_value()?;
    let end_date = today.to_string();
    let start_date = (today - Duration::days(i64::from(analyzed_months) * 30)).to_string();
    let filters = StatisticsBillFilters {
        start_date: Some(start_date.clone()),
        end_date: Some(end_date.clone()),
        ..StatisticsBillFilters::default()
    };
    let bills = load_postgres_statistics_bills(pool, user_id, &filters).await?;
    Ok(build_insight_anomaly_summary(
        &bills,
        analyzed_months,
        &start_date,
        &end_date,
    ))
}
