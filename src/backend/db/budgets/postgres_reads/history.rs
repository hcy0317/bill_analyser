async fn fetch_postgres_budget_execution_history_items(
    pool: &PostgresPool,
    user_id: i64,
    filters: &BudgetExecutionFilters,
    filter_summary: &str,
) -> DbResult<Vec<BudgetRecord>> {
    let mut builder = QueryBuilder::<Postgres>::new(
        r#"
        SELECT
            bh.id AS id,
            bh.budget_id AS budget_id,
            bh.period_start AS period_start,
            bh.period_end AS period_end,
            bh.currency AS currency,
            bh.budget_amount_cents AS budget_amount_cents,
            bh.spent_amount_cents AS spent_amount_cents,
            bh.remaining_amount_cents AS remaining_amount_cents,
            bh.execution_rate::DOUBLE PRECISION AS execution_rate,
            bh.status AS status,
            bh.filter_summary AS filter_summary,
            bh.calculated_at AS calculated_at,
            b.name AS name,
            b.category AS category,
            b.sub_category AS sub_category,
            b.period_type AS period_type,
            b.alert_threshold AS alert_threshold,
            b.enabled AS enabled
        FROM budget_history bh
        INNER JOIN budgets b ON b.id = bh.budget_id
        WHERE bh.user_id =
        "#,
    );
    builder.push_bind(user_id);
    builder.push(" AND b.user_id = ");
    builder.push_bind(user_id);
    if let Some(budget_id) = filters.budget_id {
        builder.push(" AND bh.budget_id = ");
        builder.push_bind(budget_id);
    }
    if let Some(start_date) = text_filter(filters.start_date.as_deref()) {
        builder.push(" AND bh.period_end >= ");
        builder.push_bind(start_date);
        builder.push("::date");
    }
    if let Some(end_date) = text_filter(filters.end_date.as_deref()) {
        builder.push(" AND bh.period_start <= ");
        builder.push_bind(end_date);
        builder.push("::date");
    }
    builder.push(" AND bh.filter_summary = ");
    builder.push_bind(filter_summary.to_string());
    builder.push(" ORDER BY bh.period_start DESC, bh.calculated_at DESC, bh.budget_id ASC");

    let rows = builder.build().fetch_all(pool).await?;
    rows.into_iter()
        .map(budget_history_record_from_postgres_row)
        .collect()
}

async fn build_postgres_budget_execution_history_on_demand(
    pool: &PostgresPool,
    user_id: i64,
    filters: &BudgetExecutionFilters,
    period_kind: BudgetPeriodKind,
    filter_summary: &str,
    context: &bill_analyser_core::budgets::BudgetCategoryContext,
    snapshots: &[BudgetRecord],
) -> DbResult<Vec<BudgetRecord>> {
    let (Some(start), Some(end)) = (filters.start_date.as_deref(), filters.end_date.as_deref()) else {
        return Ok(Vec::new());
    };
    let periods = iter_budget_history_period_ranges(period_kind, start, end)
        .map_err(DbError::InvalidOperation)?;
    let budgets = load_budget_candidates(pool, user_id, filters, context).await?;
    let existing = snapshots.iter().filter_map(|row| Some((
        record_i64(row, "budget_id")?,
        row.get("period_start")?.as_str()?,
        row.get("period_end")?.as_str()?,
    ))).collect::<BTreeSet<_>>();
    let mut windows = Vec::new();
    let mut pairs = Vec::new();
    let mut period_filters = filters.clone();
    for period in &periods {
        period_filters.start_date = Some(period.start_date.clone());
        period_filters.end_date = Some(period.end_date.clone());
        for budget in &budgets {
            let id = record_i64(budget, "id").unwrap_or_default();
            if existing.contains(&(id, period.start_date.as_str(), period.end_date.as_str()))
                || !super::budget_overlaps_request_period(budget, &period_filters) {
                continue;
            }
            let key = windows.len() as i64;
            windows.push(budget_actual_window(key, budget, &period_filters));
            pairs.push((key, budget, period));
        }
    }
    let mut actuals = query_postgres_budget_actuals_for_windows(
        pool, user_id, windows, get_budget_type_name(filters.budget_type), filters,
    ).await?;
    let mut items = Vec::with_capacity(pairs.len());
    for (key, budget, period) in pairs {
        let detail = actual_execution_detail(
            budget, actuals.remove(&key).unwrap_or_default(), context, filters.budget_type,
        );
        if let Value::Object(item) = build_budget_history_item_from_detail_with_context(
            &detail, period, filters.budget_type, period_kind.as_str(), filter_summary,
        ) {
            items.push(item);
        }
    }
    Ok(items)
}

fn budget_history_record_from_postgres_row(row: PgRow) -> DbResult<BudgetRecord> {
    let mut record = Map::new();
    record.insert("id".to_string(), json_i64(row.try_get("id")?));
    record.insert("budget_id".to_string(), json_i64(row.try_get("budget_id")?));
    record.insert(
        "period_start".to_string(),
        row.try_get::<NaiveDate, _>("period_start")?
            .to_string()
            .into(),
    );
    record.insert(
        "period_end".to_string(),
        row.try_get::<NaiveDate, _>("period_end")?
            .to_string()
            .into(),
    );
    for key in [
        "status",
        "filter_summary",
        "name",
        "category",
        "sub_category",
        "period_type",
    ] {
        record.insert(
            key.to_string(),
            optional_string_value(row.try_get::<Option<String>, _>(key)?),
        );
    }
    let currency: Option<String> = row.try_get("currency")?;
    record.insert("currency".to_string(), optional_string_value(currency.clone()));
    let budget_cents: i64 = row.try_get("budget_amount_cents")?;
    record.insert("budget_amount_cents".to_string(), json_i64(budget_cents));
    for key in ["spent_amount_cents", "remaining_amount_cents"] {
        let cents: i64 = row.try_get(key)?;
        record.insert(key.to_string(), if currency.is_some() { json_i64(cents) } else { Value::Null });
    }
    let rate: Option<f64> = row.try_get("execution_rate")?;
    record.insert("execution_rate".to_string(), if currency.is_some() { rate.map(json_real).unwrap_or(Value::Null) } else { Value::Null });
    if currency.is_none() {
        record.insert("status".to_string(), Value::String("incomplete".into()));
    }
    insert_timestamp(&mut record, "calculated_at", row.try_get("calculated_at")?);
    record.insert(
        "alert_threshold".to_string(),
        json_i64(i64::from(row.try_get::<i32, _>("alert_threshold")?)),
    );
    record.insert(
        "enabled".to_string(),
        json_i64(i64::from(row.try_get::<bool, _>("enabled")?)),
    );
    Ok(record)
}
