fn is_auto_derived_budget(budget: &BudgetRecord) -> bool {
    budget.get("auto_derived").and_then(Value::as_bool) == Some(true)
}

async fn synchronize_postgres_budget_period_hierarchy(
    tx: &mut Transaction<'_, Postgres>,
    budget: &BudgetRecord,
    user_id: i64,
) -> DbResult<Vec<i64>> {
    let mut deleted_ids = Vec::new();
    let period_kind = budget_period_kind(budget)?;
    let child_start = parse_date_prefix(&record_text(budget, "start_date"))?;
    for &parent_period_kind in period_kind.rollup_parent_kinds() {
        let parent_period = parent_period_kind
            .containing(child_start)
            .map_err(DbError::InvalidOperation)?;
        let mut reference_data = budget.clone();
        reference_data.insert(
            "period_type".to_string(),
            Value::String(parent_period_kind.as_str().to_string()),
        );
        reference_data.insert(
            "start_date".to_string(),
            Value::String(parent_period.start_date.clone()),
        );
        reference_data.insert(
            "end_date".to_string(),
            Value::String(parent_period.end_date.clone()),
        );
        deleted_ids.extend(synchronize_postgres_period_parent_budget_for_group(
            tx,
            build_postgres_budget_period_group_key(
                budget,
                parent_period_kind,
                &parent_period.start_date,
                user_id,
            ),
            Some(&parent_period.end_date),
            Some(&reference_data),
        )
        .await?);
        deleted_ids.extend(synchronize_postgres_primary_budget_for_group(
            tx,
            build_postgres_budget_group_key(&reference_data, user_id)?,
            Some(&reference_data),
        )
        .await?);
    }
    Ok(deleted_ids)
}

async fn synchronize_postgres_period_parent_budget_for_group(
    tx: &mut Transaction<'_, Postgres>,
    group_key: Option<BudgetPeriodGroupKey>,
    period_end: Option<&str>,
    reference_data: Option<&BudgetRecord>,
) -> DbResult<Option<i64>> {
    let (Some(group_key), Some(period_end)) = (group_key, period_end) else {
        return Ok(None);
    };
    let child_total = get_postgres_period_child_budgets_total(tx, &group_key, period_end).await?;
    let parent_budget = get_postgres_period_parent_budget(tx, &group_key).await?;
    if child_total <= 0 {
        if let Some(parent_budget) = parent_budget.filter(is_auto_derived_budget) {
            return delete_postgres_budget_record_on_tx(tx, &parent_budget).await;
        }
        return Ok(None);
    }
    if let Some(parent_budget) = parent_budget {
        update_postgres_parent_budget_floor(tx, &parent_budget, child_total, period_end).await?;
    } else {
        let period_type = group_key.period_type().to_string();
        let mut payload = reference_data.cloned().unwrap_or_default();
        payload.insert("metadata".into(), json!({"auto_derived": true, "derived_origin": "period_rollup"}));
        payload.insert("currency".to_string(), optional_string_value(group_key.currency));
        payload.insert("category".to_string(), Value::String(group_key.category));
        payload.insert(
            "sub_category".to_string(),
            Value::String(group_key.sub_category),
        );
        payload.insert(
            "period_type".to_string(),
            Value::String(period_type),
        );
        payload.insert("amount_cents".to_string(), json_i64(child_total));
        payload.insert(
            "start_date".to_string(),
            Value::String(group_key.start_date),
        );
        payload.insert(
            "end_date".to_string(),
            Value::String(period_end.to_string()),
        );
        insert_postgres_budget_on_tx(tx, group_key.user_id, &payload).await?;
    }
    Ok(None)
}

async fn synchronize_postgres_primary_budget_for_group(
    tx: &mut Transaction<'_, Postgres>,
    group_key: Option<BudgetGroupKey>,
    reference_data: Option<&BudgetRecord>,
) -> DbResult<Option<i64>> {
    let Some(group_key) = group_key else {
        return Ok(None);
    };
    let sub_total = get_postgres_sub_category_budgets_total(tx, &group_key).await?;
    if sub_total <= 0 {
        if reference_data
            .map(|record| !normalize_sub_category(record.get("sub_category")).is_empty())
            .unwrap_or(false)
        {
            if let Some(primary_budget) =
                get_postgres_primary_category_budget(tx, &group_key).await?.filter(is_auto_derived_budget)
            {
                return delete_postgres_budget_record_on_tx(tx, &primary_budget).await;
            }
        }
        return Ok(None);
    }
    let primary_budget = get_postgres_primary_category_budget(tx, &group_key).await?;
    if let Some(primary_budget) = primary_budget {
        let expected_end_date = reference_data
            .map(|record| record_text(record, "end_date"))
            .unwrap_or_default();
        update_postgres_parent_budget_floor(tx, &primary_budget, sub_total, &expected_end_date)
            .await?;
    } else {
        let period_type = group_key.period_type().to_string();
        let reference = reference_data.cloned().unwrap_or_default();
        let mut payload = BudgetRecord::new();
        payload.insert("metadata".into(), json!({"auto_derived": true, "derived_origin": "sub_category_rollup"}));
        payload.insert(
            "name".to_string(),
            reference
                .get("name")
                .cloned()
                .unwrap_or_else(|| Value::String(String::new())),
        );
        payload.insert("currency".to_string(), optional_string_value(group_key.currency));
        payload.insert("category".to_string(), Value::String(group_key.category));
        payload.insert("sub_category".to_string(), Value::String(String::new()));
        payload.insert(
            "period_type".to_string(),
            Value::String(period_type),
        );
        payload.insert("amount_cents".to_string(), json_i64(sub_total));
        payload.insert(
            "start_date".to_string(),
            Value::String(group_key.start_date),
        );
        payload.insert(
            "end_date".to_string(),
            reference.get("end_date").cloned().unwrap_or(Value::Null),
        );
        payload.insert(
            "alert_threshold".to_string(),
            reference
                .get("alert_threshold")
                .cloned()
                .unwrap_or_else(|| json_i64(80)),
        );
        payload.insert(
            "enabled".to_string(),
            reference
                .get("enabled")
                .cloned()
                .unwrap_or_else(|| json_i64(1)),
        );
        insert_postgres_budget_on_tx(tx, group_key.user_id, &payload).await?;
    }
    Ok(None)
}

async fn get_postgres_primary_category_budget(
    tx: &mut Transaction<'_, Postgres>,
    group_key: &BudgetGroupKey,
) -> DbResult<Option<BudgetRecord>> {
    sqlx::query(
        r#"
        SELECT id, user_id, name, category, sub_category, period_type,
            amount_cents, start_date, end_date, alert_threshold, enabled, currency, metadata,
            created_at, updated_at
        FROM budgets
        WHERE category = $1
          AND (sub_category IS NULL OR sub_category = '')
          AND period_type = $2
          AND start_date = $3
          AND user_id = $4
          AND currency IS NOT DISTINCT FROM $5
        ORDER BY id
        LIMIT 1
        "#,
    )
    .bind(&group_key.category)
    .bind(group_key.period_type())
    .bind(parse_date_prefix(&group_key.start_date)?)
    .bind(group_key.user_id)
    .bind(group_key.currency.as_deref())
    .fetch_optional(&mut **tx)
    .await?
    .map(budget_record_from_postgres_row)
    .transpose()
}

async fn get_postgres_period_parent_budget(
    tx: &mut Transaction<'_, Postgres>,
    group_key: &BudgetPeriodGroupKey,
) -> DbResult<Option<BudgetRecord>> {
    let row = if group_key.sub_category.is_empty() {
        sqlx::query(
            r#"
            SELECT id, user_id, name, category, sub_category, period_type,
                amount_cents, start_date, end_date, alert_threshold, enabled, currency, metadata,
                created_at, updated_at
            FROM budgets
            WHERE category = $1
              AND (sub_category IS NULL OR sub_category = '')
              AND period_type = $2
              AND start_date = $3
              AND user_id = $4
              AND currency IS NOT DISTINCT FROM $5
            ORDER BY id
            LIMIT 1
            "#,
        )
        .bind(&group_key.category)
        .bind(group_key.period_type())
        .bind(parse_date_prefix(&group_key.start_date)?)
        .bind(group_key.user_id)
        .bind(group_key.currency.as_deref())
        .fetch_optional(&mut **tx)
        .await?
    } else {
        sqlx::query(
            r#"
            SELECT id, user_id, name, category, sub_category, period_type,
                amount_cents, start_date, end_date, alert_threshold, enabled, currency, metadata,
                created_at, updated_at
            FROM budgets
            WHERE category = $1
              AND sub_category = $2
              AND period_type = $3
              AND start_date = $4
              AND user_id = $5
              AND currency IS NOT DISTINCT FROM $6
            ORDER BY id
            LIMIT 1
            "#,
        )
        .bind(&group_key.category)
        .bind(&group_key.sub_category)
        .bind(group_key.period_type())
        .bind(parse_date_prefix(&group_key.start_date)?)
        .bind(group_key.user_id)
        .bind(group_key.currency.as_deref())
        .fetch_optional(&mut **tx)
        .await?
    };
    row.map(budget_record_from_postgres_row).transpose()
}

async fn get_postgres_sub_category_budgets_total(
    tx: &mut Transaction<'_, Postgres>,
    group_key: &BudgetGroupKey,
) -> DbResult<i64> {
    let row = sqlx::query(
        r#"
        SELECT COALESCE(SUM(amount_cents), 0)::BIGINT AS total_cents
        FROM budgets
        WHERE category = $1
          AND sub_category IS NOT NULL
          AND sub_category != ''
          AND period_type = $2
          AND start_date = $3
          AND user_id = $4
          AND currency IS NOT DISTINCT FROM $5
        "#,
    )
    .bind(&group_key.category)
    .bind(group_key.period_type())
    .bind(parse_date_prefix(&group_key.start_date)?)
    .bind(group_key.user_id)
    .bind(group_key.currency.as_deref())
    .fetch_one(&mut **tx)
    .await?;
    row.try_get("total_cents").map_err(DbError::from)
}

async fn get_postgres_period_child_budgets_total(
    tx: &mut Transaction<'_, Postgres>,
    group_key: &BudgetPeriodGroupKey,
    period_end: &str,
) -> DbResult<i64> {
    match group_key.period_kind {
        BudgetPeriodKind::Quarterly => {
            sum_postgres_budget_period_children(
                tx,
                group_key,
                BudgetPeriodKind::Monthly,
                period_end,
            )
            .await
        }
        BudgetPeriodKind::Yearly => {
            sum_postgres_yearly_budget_period_children(tx, group_key, period_end).await
        }
        BudgetPeriodKind::Daily | BudgetPeriodKind::Weekly | BudgetPeriodKind::Monthly => Ok(0),
    }
}

async fn sum_postgres_budget_period_children(
    tx: &mut Transaction<'_, Postgres>,
    group_key: &BudgetPeriodGroupKey,
    child_period_kind: BudgetPeriodKind,
    period_end: &str,
) -> DbResult<i64> {
    let amounts = get_postgres_budget_period_child_amounts_by_start(
        tx,
        group_key,
        child_period_kind,
        period_end,
    )
    .await?;
    Ok(amounts.values().copied().sum())
}

async fn sum_postgres_yearly_budget_period_children(
    tx: &mut Transaction<'_, Postgres>,
    group_key: &BudgetPeriodGroupKey,
    period_end: &str,
) -> DbResult<i64> {
    let quarterly_amounts = get_postgres_budget_period_child_amounts_by_start(
        tx,
        group_key,
        BudgetPeriodKind::Quarterly,
        period_end,
    )
    .await?;
    let monthly_amounts = get_postgres_budget_period_child_amounts_by_start(
        tx,
        group_key,
        BudgetPeriodKind::Monthly,
        period_end,
    )
    .await?;
    let mut monthly_totals_by_quarter: BTreeMap<u32, i64> = BTreeMap::new();
    for (monthly_start, amount) in monthly_amounts {
        let Ok(date) =
            NaiveDate::parse_from_str(&monthly_start[..10.min(monthly_start.len())], "%Y-%m-%d")
        else {
            continue;
        };
        let quarter = ((date.month() - 1) / 3) + 1;
        *monthly_totals_by_quarter.entry(quarter).or_default() += amount;
    }
    let mut quarterly_by_quarter: BTreeMap<u32, i64> = BTreeMap::new();
    for (quarterly_start, amount) in quarterly_amounts {
        let Ok(date) = NaiveDate::parse_from_str(
            &quarterly_start[..10.min(quarterly_start.len())],
            "%Y-%m-%d",
        ) else {
            continue;
        };
        let quarter = ((date.month() - 1) / 3) + 1;
        quarterly_by_quarter.insert(quarter, amount);
    }
    let mut total = 0_i64;
    for quarter in 1..=4 {
        total += quarterly_by_quarter
            .get(&quarter)
            .copied()
            .unwrap_or_default()
            .max(
                monthly_totals_by_quarter
                    .get(&quarter)
                    .copied()
                    .unwrap_or_default(),
            );
    }
    Ok(total)
}

async fn get_postgres_budget_period_child_amounts_by_start(
    tx: &mut Transaction<'_, Postgres>,
    group_key: &BudgetPeriodGroupKey,
    child_period_kind: BudgetPeriodKind,
    period_end: &str,
) -> DbResult<BTreeMap<String, i64>> {
    let rows = if group_key.sub_category.is_empty() {
        sqlx::query(
            r#"
            SELECT start_date, amount_cents
            FROM budgets
            WHERE category = $1
              AND (sub_category IS NULL OR sub_category = '')
              AND period_type = $2
              AND start_date >= $3
              AND start_date <= $4
              AND user_id = $5
              AND currency IS NOT DISTINCT FROM $6
            "#,
        )
        .bind(&group_key.category)
        .bind(child_period_kind.as_str())
        .bind(parse_date_prefix(&group_key.start_date)?)
        .bind(parse_date_prefix(period_end)?)
        .bind(group_key.user_id)
        .bind(group_key.currency.as_deref())
        .fetch_all(&mut **tx)
        .await?
    } else {
        sqlx::query(
            r#"
            SELECT start_date, amount_cents
            FROM budgets
            WHERE category = $1
              AND sub_category = $2
              AND period_type = $3
              AND start_date >= $4
              AND start_date <= $5
              AND user_id = $6
              AND currency IS NOT DISTINCT FROM $7
            "#,
        )
        .bind(&group_key.category)
        .bind(&group_key.sub_category)
        .bind(child_period_kind.as_str())
        .bind(parse_date_prefix(&group_key.start_date)?)
        .bind(parse_date_prefix(period_end)?)
        .bind(group_key.user_id)
        .bind(group_key.currency.as_deref())
        .fetch_all(&mut **tx)
        .await?
    };
    let mut amounts = BTreeMap::new();
    for row in rows {
        let start_date: NaiveDate = row.try_get("start_date")?;
        let amount: i64 = row.try_get("amount_cents")?;
        let entry = amounts.entry(start_date.to_string()).or_insert(0_i64);
        *entry = (*entry).max(amount);
    }
    Ok(amounts)
}

async fn delete_postgres_budget_record_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    budget: &BudgetRecord,
) -> DbResult<Option<i64>> {
    let budget_id = record_i64(budget, "id").unwrap_or_default();
    let user_id = record_i64(budget, "user_id").unwrap_or_default();
    if budget_id <= 0 || user_id <= 0 {
        return Ok(None);
    }
    sqlx::query_scalar("DELETE FROM budgets WHERE id = $1 AND user_id = $2 RETURNING id")
        .bind(budget_id)
        .bind(user_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(DbError::from)
}

async fn update_postgres_parent_budget_floor(
    tx: &mut Transaction<'_, Postgres>,
    budget: &BudgetRecord,
    child_total: i64,
    expected_end_date: &str,
) -> DbResult<()> {
    let current_amount = record_amount_cents(budget).unwrap_or_default();
    let set_amount = current_amount < child_total;
    let set_end_date = is_auto_derived_budget(budget)
        && !expected_end_date.trim().is_empty()
        && record_text(budget, "end_date").trim() != expected_end_date.trim();
    if !set_amount && !set_end_date {
        return Ok(());
    }

    let mut builder = QueryBuilder::<Postgres>::new("UPDATE budgets SET ");
    let mut first_assignment = true;
    if set_amount {
        builder.push("amount_cents = ").push_bind(child_total);
        first_assignment = false;
    }
    if set_end_date {
        if !first_assignment {
            builder.push(", ");
        }
        builder
            .push("end_date = ")
            .push_bind(parse_date_prefix(expected_end_date)?);
        first_assignment = false;
    }
    if !first_assignment {
        builder.push(", ");
    }
    builder.push("updated_at = now()");
    builder
        .push(" WHERE id = ")
        .push_bind(record_i64(budget, "id").unwrap_or_default())
        .push(" AND user_id = ")
        .push_bind(record_i64(budget, "user_id").unwrap_or_default());
    builder.build().execute(&mut **tx).await?;
    Ok(())
}

fn budget_period_kind(budget: &BudgetRecord) -> DbResult<BudgetPeriodKind> {
    BudgetPeriodKind::parse(record_text(budget, "period_type").trim())
        .map_err(DbError::InvalidOperation)
}

fn build_postgres_budget_group_key(
    budget: &BudgetRecord,
    user_id: i64,
) -> DbResult<Option<BudgetGroupKey>> {
    let category = record_text(budget, "category");
    let start_date = record_text(budget, "start_date");
    if category.trim().is_empty() || start_date.trim().is_empty() {
        return Ok(None);
    }
    Ok(Some(BudgetGroupKey {
        category,
        period_kind: budget_period_kind(budget)?,
        start_date,
        user_id,
        currency: budget.get("currency").and_then(Value::as_str).map(str::to_owned),
    }))
}

fn build_postgres_budget_period_group_key(
    budget: &BudgetRecord,
    period_kind: BudgetPeriodKind,
    start_date: &str,
    user_id: i64,
) -> Option<BudgetPeriodGroupKey> {
    let category = record_text(budget, "category");
    if category.trim().is_empty() || start_date.trim().is_empty() {
        return None;
    }
    Some(BudgetPeriodGroupKey {
        category,
        sub_category: normalize_sub_category(budget.get("sub_category")),
        period_kind,
        start_date: start_date.to_string(),
        user_id,
        currency: budget.get("currency").and_then(Value::as_str).map(str::to_owned),
    })
}
