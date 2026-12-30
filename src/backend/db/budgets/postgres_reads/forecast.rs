async fn query_postgres_budget_forecast_rows(
    pool: &PostgresPool,
    user_id: i64,
    filters: &BudgetForecastFilters,
    period_kind: BudgetPeriodKind,
    history_window: &bill_analyser_core::budgets::BudgetPeriodRange,
) -> DbResult<Vec<BudgetForecastRow>> {
    let group_by = postgres_budget_forecast_group_expr(period_kind);
    let type_name = get_budget_type_name(filters.budget_type);
    let mut builder = QueryBuilder::<Postgres>::new("WITH ");
    crate::matching::transfer_accounting::push_transfer_principal_allocations_cte(
        &mut builder,
        user_id,
    );
    builder.push(", eligible AS (SELECT ");
    builder.push(group_by);
    builder.push(" AS period, ");
    push_postgres_bill_main_category_expr(&mut builder);
    builder.push(" AS main_category, ").push(VERIFIED_BUDGET_CURRENCY);
    builder.push(r#" AS currency,
        GREATEST(0::numeric, ABS(b.amount_cents::numeric) - COALESCE(tpa.allocated_cents, 0::numeric)) AS cents
        FROM bills b LEFT JOIN categories c ON c.user_id = b.user_id AND c.id = b.category_id
        LEFT JOIN accounts a ON a.user_id = b.user_id AND a.id = COALESCE(b.source_account_id, b.account_id)
        LEFT JOIN transfer_principal_allocations tpa ON tpa.bill_id = b.id WHERE b.user_id = "#);
    builder.push_bind(user_id);
    builder.push(" AND b.is_deleted = false");
    builder.push(" AND (COALESCE(tpa.allocated_cents, 0::numeric) = 0 OR GREATEST(0::numeric, ABS(b.amount_cents::numeric) - tpa.allocated_cents) > 0)");
    builder.push(" AND (b.transaction_type = ");
    builder.push_bind(canonical_budget_transaction_type(type_name));
    builder.push(" OR b.transaction_type = ");
    builder.push_bind(type_name.to_string());
    builder.push(" OR b.standard_payload->>'type' = ");
    builder.push_bind(type_name.to_string());
    builder.push(")");
    if let Some(start_date) = text_filter(Some(&history_window.start_date)) {
        builder.push(" AND b.occurred_at >= ");
        builder.push_bind(start_date);
        builder.push("::date");
    }
    if let Some(end_date) = super::normalize_budget_query_end_date(Some(&history_window.end_date)) {
        builder.push(" AND b.occurred_at < (");
        builder.push_bind(end_date);
        builder.push("::date + interval '1 day')");
    }
    builder.push(r#")
        SELECT period, main_category, currency,
            COALESCE(SUM(cents) FILTER (WHERE currency IS NOT NULL), 0)::bigint AS total_cents,
            COUNT(*) FILTER (WHERE currency IS NULL) AS unknown_count
        FROM eligible GROUP BY period, main_category, currency
        ORDER BY period DESC, total_cents DESC"#);

    let rows = builder.build().fetch_all(pool).await?;
    rows.into_iter()
        .map(|row| {
            let category = row
                .try_get::<Option<String>, _>("main_category")?
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| "未分类".to_string());
            let cents: i64 = row.try_get("total_cents")?;
            Ok(BudgetForecastRow {
                period: row.try_get("period")?,
                category,
                amount_cents: cents,
                currency: row.try_get("currency")?,
                unknown_count: row.try_get("unknown_count")?,
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()
        .map_err(DbError::from)
}

type ForecastKey = (String, Option<String>);

fn aggregate_postgres_budget_forecast_rows(
    rows: Vec<BudgetForecastRow>,
) -> (BTreeMap<ForecastKey, BudgetForecastCategoryTotals>, usize) {
    let mut category_totals: BTreeMap<ForecastKey, BudgetForecastCategoryTotals> = BTreeMap::new();
    let mut period_keys = BTreeSet::new();
    for row in rows {
        period_keys.insert(row.period.clone());
        let bucket = category_totals.entry((row.category, row.currency)).or_default();
        bucket.unknown_count += row.unknown_count;
        if let Some(period) = bucket
            .periods
            .iter_mut()
            .find(|period| period.period == row.period)
        {
            period.amount_cents += row.amount_cents;
        } else {
            bucket.periods.push(BudgetForecastPeriodAmount {
                period: row.period,
                amount_cents: row.amount_cents,
            });
        }
    }
    let period_count = if period_keys.is_empty() {
        1
    } else {
        period_keys.len()
    };
    (category_totals, period_count)
}

async fn query_postgres_budget_forecast_budget_map(
    pool: &PostgresPool,
    user_id: i64,
    filters: &BudgetForecastFilters,
    period_kind: BudgetPeriodKind,
    category_context: &bill_analyser_core::budgets::BudgetCategoryContext,
) -> DbResult<BTreeMap<ForecastKey, BudgetForecastBudgetAmount>> {
    let mut builder = QueryBuilder::<Postgres>::new(
        r#"
        SELECT category, sub_category, amount_cents, currency
        FROM budgets
        WHERE user_id =
        "#,
    );
    builder.push_bind(user_id);
    builder.push(" AND period_type = ");
    builder.push_bind(period_kind.as_str());
    builder.push(" AND enabled = true");
    if let Some(start_date) = text_filter(Some(&filters.start_date)) {
        builder.push(" AND (end_date IS NULL OR end_date >= ");
        builder.push_bind(start_date);
        builder.push("::date)");
    }
    if let Some(end_date) = text_filter(Some(&filters.end_date)) {
        builder.push(" AND start_date <= ");
        builder.push_bind(end_date);
        builder.push("::date");
    }
    let rows = builder.build().fetch_all(pool).await?;
    let mut budget_map: BTreeMap<ForecastKey, BudgetForecastBudgetAmount> = BTreeMap::new();
    for row in rows {
        let category = row
            .try_get::<Option<String>, _>("category")?
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "未分类".to_string());
        let sub_category = row
            .try_get::<Option<String>, _>("sub_category")?
            .unwrap_or_default();
        let amount_cents: i64 = row.try_get("amount_cents")?;
        let resolved_type = resolve_budget_category_type(
            category_context,
            &category,
            Some(&sub_category),
            Some(filters.budget_type),
        );
        if resolved_type.is_none_or(|category_type| category_type.code() != filters.budget_type) {
            continue;
        }
        let bucket = budget_map.entry((category, row.try_get("currency")?)).or_default();
        if sub_category.trim().is_empty() {
            bucket.primary_cents += amount_cents;
        } else {
            bucket.sub_total_cents += amount_cents;
        }
    }
    Ok(budget_map)
}
