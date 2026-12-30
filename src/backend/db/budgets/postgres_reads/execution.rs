async fn query_postgres_budget_execution_candidates(
    pool: &PostgresPool,
    user_id: i64,
    filters: &BudgetExecutionFilters,
) -> DbResult<Vec<BudgetRecord>> {
    let mut builder = QueryBuilder::<Postgres>::new(
        r#"
        SELECT id, user_id, name, category, sub_category, period_type,
            amount_cents, start_date, end_date, alert_threshold, enabled, currency, metadata,
            created_at, updated_at
        FROM budgets
        WHERE user_id =
        "#,
    );
    builder.push_bind(user_id);
    builder.push(" AND enabled = true");
    if let Some(period_type) = text_filter(filters.period_type.as_deref()) {
        builder.push(" AND period_type = ");
        builder.push_bind(period_type);
    }
    if let Some(budget_id) = filters.budget_id {
        builder.push(" AND id = ");
        builder.push_bind(budget_id);
    }
    builder.push(" ORDER BY created_at DESC, id DESC");
    let rows = builder.build().fetch_all(pool).await?;
    rows.into_iter()
        .map(budget_record_from_postgres_row)
        .collect()
}

async fn load_budget_candidates(
    pool: &PostgresPool,
    user_id: i64,
    filters: &BudgetExecutionFilters,
    category_context: &bill_analyser_core::budgets::BudgetCategoryContext,
) -> DbResult<Vec<BudgetRecord>> {
    let category_filter = match filters.category_id {
        Some(category_id) => load_postgres_category_filter(pool, user_id, category_id).await?,
        None => None,
    };
    if filters.category_id.is_some() && category_filter.is_none() {
        return Ok(Vec::new());
    }

    let mut budgets = query_postgres_budget_execution_candidates(pool, user_id, filters).await?;
    if let Some((category, sub_category)) = category_filter {
        budgets.retain(|budget| {
            record_text(budget, "category") == category
                && (sub_category.is_empty()
                    || normalize_sub_category(budget.get("sub_category")) == sub_category)
        });
    }
    budgets = super::filter_budget_execution_candidates(budgets, filters, category_context);
    Ok(super::dedupe_budget_execution_candidates(budgets))
}

const VERIFIED_BUDGET_CURRENCY: &str = r#"CASE
        WHEN b.standard_payload->'currency' IS NULL OR b.standard_payload->'currency' = 'null'::jsonb
          OR (jsonb_typeof(b.standard_payload->'currency') = 'string' AND BTRIM(b.standard_payload->>'currency') = '')
        THEN CASE WHEN a.currency ~ '^[A-Z]{3}$' THEN a.currency END
        WHEN jsonb_typeof(b.standard_payload->'currency') = 'string'
          AND UPPER(BTRIM(b.standard_payload->>'currency')) ~ '^[A-Z]{3}$'
          AND (a.currency IS NULL OR a.currency = UPPER(BTRIM(b.standard_payload->>'currency')))
        THEN UPPER(BTRIM(b.standard_payload->>'currency'))
        ELSE NULL END"#;

fn budget_actual_window(window_key: i64, budget: &BudgetRecord, filters: &BudgetExecutionFilters) -> Value {
    let (start_date, end_date) = super::resolve_budget_execution_window(budget, filters);
    json!({
        "window_key": window_key,
        "start_date": start_date,
        "end_date": end_date,
        "category": optional_text(budget.get("category")),
        "sub_category": optional_text(budget.get("sub_category")),
    })
}

// One statement for all actual-spending budgets. Preserve each budget's date intersection
// and category predicates without querying each budget on a separate connection round trip.
async fn query_postgres_budget_actuals(
    pool: &PostgresPool,
    user_id: i64,
    budgets: &[BudgetRecord],
    type_name: &str,
    filters: &BudgetExecutionFilters,
) -> DbResult<BTreeMap<i64, super::BudgetActuals>> {
    let windows = budgets.iter().map(|budget| {
        budget_actual_window(record_i64(budget, "id").unwrap_or_default(), budget, filters)
    }).collect();
    query_postgres_budget_actuals_for_windows(pool, user_id, windows, type_name, filters).await
}

async fn query_postgres_budget_actuals_for_windows(
    pool: &PostgresPool,
    user_id: i64,
    windows: Vec<Value>,
    type_name: &str,
    filters: &BudgetExecutionFilters,
) -> DbResult<BTreeMap<i64, super::BudgetActuals>> {
    if windows.is_empty() {
        return Ok(BTreeMap::new());
    }
    // A category equality join can hash the windows instead of evaluating the category
    // path expression for every bill/window pair. Keep wildcard and open windows intact.
    let bounded_category_batch = windows.len() > 1
        && windows.iter().all(|window| {
            window["category"].is_string()
                && window["start_date"].is_string()
                && window["end_date"].is_string()
        });
    let mut builder = QueryBuilder::<Postgres>::new("WITH scope AS (SELECT * FROM jsonb_to_recordset(");
    builder.push_bind(Value::Array(windows));
    builder.push("::jsonb) AS s(window_key bigint, start_date date, end_date date, category text, sub_category text)), ");
    crate::matching::transfer_accounting::push_transfer_principal_allocations_cte(
        &mut builder,
        user_id,
    );
    builder.push(", eligible AS (SELECT b.occurred_at, GREATEST(0::numeric, ABS(b.amount_cents::numeric) - COALESCE(tpa.allocated_cents, 0::numeric)) AS cents, ");
    push_postgres_bill_main_category_expr(&mut builder);
    builder.push(" AS category, ");
    push_postgres_bill_sub_category_expr(&mut builder);
    builder.push(" AS sub_category, ").push(VERIFIED_BUDGET_CURRENCY);
    builder.push(r#" AS currency
        FROM bills b
        LEFT JOIN categories c ON c.user_id = b.user_id AND c.id = b.category_id
        LEFT JOIN accounts a ON a.user_id = b.user_id AND a.id = COALESCE(b.source_account_id, b.account_id)
        LEFT JOIN transfer_principal_allocations tpa ON tpa.bill_id = b.id
        WHERE NOT b.is_deleted AND b.user_id = "#);
    builder.push_bind(user_id);
    if bounded_category_batch {
        // Bound the initial scan using the same PostgreSQL dates as the per-window join.
        builder.push(
            " AND b.occurred_at >= (SELECT MIN(start_date) FROM scope)
              AND b.occurred_at < (SELECT MAX(end_date) FROM scope) + interval '1 day'",
        );
    }
    builder.push(" AND (COALESCE(tpa.allocated_cents, 0::numeric) = 0 OR GREATEST(0::numeric, ABS(b.amount_cents::numeric) - tpa.allocated_cents) > 0)");
    builder.push(" AND (b.transaction_type = ");
    builder.push_bind(canonical_budget_transaction_type(type_name));
    builder.push(" OR b.transaction_type = ");
    builder.push_bind(type_name.to_owned());
    builder.push(" OR b.standard_payload->>'type' = ");
    builder.push_bind(type_name.to_owned());
    builder.push(")");
    if let Some(account_ids) = filters.account_ids.as_deref().filter(|ids| !ids.is_empty()) {
        builder.push(" AND ARRAY[b.account_id,b.source_account_id,b.target_account_id,b.transfer_target_account_id] && ")
            .push_bind(account_ids);
    }
    if let Some(tag_ids) = filters.tag_ids.as_deref().filter(|ids| !ids.is_empty()) {
        builder.push(" AND EXISTS (SELECT 1 FROM bill_tags t WHERE t.user_id = b.user_id AND t.bill_id = b.id AND t.tag_id = ANY(")
            .push_bind(tag_ids).push("))");
    }
    builder.push(r#")
        SELECT scope.window_key, b.currency, COUNT(*) AS n,
               SUM(b.cents) FILTER (WHERE b.currency IS NOT NULL)::bigint AS cents
        FROM scope JOIN eligible b ON (scope.start_date IS NULL OR b.occurred_at >= scope.start_date)
          AND (scope.end_date IS NULL OR b.occurred_at < scope.end_date + interval '1 day')
          AND "#);
    builder.push(if bounded_category_batch {
        "b.category = scope.category"
    } else {
        "(scope.category IS NULL OR b.category = scope.category)"
    });
    builder.push(r#"
          AND (scope.sub_category IS NULL OR b.sub_category = scope.sub_category)
        GROUP BY scope.window_key, b.currency ORDER BY scope.window_key, b.currency
    "#);
    let mut results = BTreeMap::<i64, super::BudgetActuals>::new();
    for row in builder.build().fetch_all(pool).await? {
        let item = results.entry(row.try_get("window_key")?).or_default();
        let count: i64 = row.try_get("n")?;
        match row.try_get::<Option<String>, _>("currency")? {
            Some(currency) => item.currencies.push(super::BudgetActualCurrency {
                currency, count, amount_cents: row.try_get("cents")?,
            }),
            None => item.unknown_count = count,
        }
    }
    Ok(results)
}

fn actual_execution_detail(
    budget: &BudgetRecord,
    actual: super::BudgetActuals,
    category_context: &bill_analyser_core::budgets::BudgetCategoryContext,
    budget_type: i32,
) -> Value {
    let currency = budget.get("currency").and_then(Value::as_str);
    let spent = actual.complete_spent(currency);
    let mut item = super::build_budget_execution_item(budget, spent, category_context, budget_type);
    item["actual_breakdown"] = actual.breakdown(currency, spent.is_some());
    item
}
