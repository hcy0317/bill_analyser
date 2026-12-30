async fn get_postgres_budget_by_id_on_pool(
    pool: &PostgresPool,
    user_id: i64,
    budget_id: i64,
) -> DbResult<Option<BudgetRecord>> {
    sqlx::query(
        r#"
        SELECT id, user_id, name, category, sub_category, period_type,
            amount_cents, start_date, end_date, alert_threshold, enabled, currency, metadata,
            created_at, updated_at
        FROM budgets
        WHERE id = $1 AND user_id = $2
        "#,
    )
    .bind(budget_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await?
    .map(budget_record_from_postgres_row)
    .transpose()
}

async fn get_postgres_budget_by_id_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    budget_id: i64,
) -> DbResult<Option<BudgetRecord>> {
    sqlx::query(
        r#"
        SELECT id, user_id, name, category, sub_category, period_type,
            amount_cents, start_date, end_date, alert_threshold, enabled, currency, metadata,
            created_at, updated_at
        FROM budgets
        WHERE id = $1 AND user_id = $2
        "#,
    )
    .bind(budget_id)
    .bind(user_id)
    .fetch_optional(&mut **tx)
    .await?
    .map(budget_record_from_postgres_row)
    .transpose()
}

async fn insert_postgres_budget_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    payload: &BudgetRecord,
) -> DbResult<i64> {
    let category = optional_text(payload.get("category"));
    crate::category_reference_coordination::lock_legacy_budget_category_reference_on_tx(
        tx,
        user_id,
        category.as_deref(),
    )
    .await?;
    let row = sqlx::query(
        r#"
        INSERT INTO budgets (
            user_id, name, category, sub_category, period_type, amount_cents,
            start_date, end_date, alert_threshold, enabled, currency, metadata, created_at, updated_at
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, now(), now())
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(value_string(payload.get("name")))
    .bind(category)
    .bind(normalize_sub_category(payload.get("sub_category")))
    .bind(required_text(payload, "period_type")?)
    .bind(amount_cents_from_record(payload, "amount_cents")?)
    .bind(required_date(payload, "start_date")?)
    .bind(optional_date(payload.get("end_date"))?)
    .bind(i32_value(payload.get("alert_threshold")).unwrap_or(80))
    .bind(bool_value(payload.get("enabled")).unwrap_or(true))
    .bind(optional_text(payload.get("currency")))
    .bind(payload.get("metadata").cloned().unwrap_or_else(|| json!({})))
    .fetch_one(&mut **tx)
    .await?;
    row.try_get("id").map_err(DbError::from)
}

async fn update_postgres_budget_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    budget_id: i64,
    payload: &BudgetRecord,
) -> DbResult<bool> {
    let mut keys = payload
        .keys()
        .filter(|key| BUDGET_UPDATE_COLUMNS.contains(&key.as_str()))
        .cloned()
        .collect::<Vec<_>>();
    keys.sort();
    if keys.is_empty() {
        return Err(DbError::InvalidOperation("empty budget update".to_string()));
    }

    if payload.contains_key("category") {
        let category = optional_text(payload.get("category"));
        crate::category_reference_coordination::lock_legacy_budget_category_reference_on_tx(
            tx,
            user_id,
            category.as_deref(),
        )
        .await?;
    }

    let mut builder = QueryBuilder::<Postgres>::new("UPDATE budgets SET ");
    let mut first_assignment = true;
    for key in keys {
        if !first_assignment {
            builder.push(", ");
        }
        first_assignment = false;
        let value = payload.get(&key);
        match key.as_str() {
            "name" => {
                builder.push("name = ").push_bind(value_string(value));
            }
            "category" => {
                builder.push("category = ").push_bind(optional_text(value));
            }
            "sub_category" => {
                builder
                    .push("sub_category = ")
                    .push_bind(normalize_sub_category(value));
            }
            "period_type" => {
                builder
                    .push("period_type = ")
                    .push_bind(required_text(payload, "period_type")?);
            }
            "currency" => {
                builder.push("currency = ").push_bind(optional_text(value));
            }
            "amount_cents" => {
                builder
                    .push("amount_cents = ")
                    .push_bind(amount_cents_from_record(payload, "amount_cents")?);
            }
            "start_date" => {
                builder
                    .push("start_date = ")
                    .push_bind(required_date(payload, "start_date")?);
            }
            "end_date" => {
                builder.push("end_date = ").push_bind(optional_date(value)?);
            }
            "alert_threshold" => {
                builder
                    .push("alert_threshold = ")
                    .push_bind(i32_value(value).unwrap_or(80));
            }
            "enabled" => {
                builder
                    .push("enabled = ")
                    .push_bind(bool_value(value).unwrap_or(true));
            }
            "metadata" => {
                // Manual overrides revoke only the rollup marker, preserving unrelated JSON.
                builder.push("metadata = metadata - 'auto_derived' - 'derived_origin'");
            }
            "updated_at" => {
                builder.push("updated_at = now()");
            }
            invalid => {
                return Err(DbError::InvalidOperation(format!(
                    "invalid budget update field: {invalid}"
                )));
            }
        }
    }
    builder
        .push(" WHERE id = ")
        .push_bind(budget_id)
        .push(" AND user_id = ")
        .push_bind(user_id);
    let result = builder.build().execute(&mut **tx).await?;
    Ok(result.rows_affected() > 0)
}

async fn import_postgres_budget_row_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    budget: &BudgetRecord,
    overwrite_existing: bool,
) -> DbResult<ImportBudgetRowAction> {
    let existing_id = sqlx::query_scalar::<_, i64>(
        r#"
        SELECT id FROM budgets
        WHERE user_id = $1
          AND category IS NOT DISTINCT FROM $2
          AND COALESCE(sub_category, '') = $3
          AND period_type = $4
          AND start_date = $5
          AND currency IS NOT DISTINCT FROM $6
        ORDER BY id LIMIT 1 FOR UPDATE
        "#,
    )
    .bind(user_id)
    .bind(optional_text(budget.get("category")))
    .bind(normalize_sub_category(budget.get("sub_category")))
    .bind(required_text(budget, "period_type")?)
    .bind(required_date(budget, "start_date")?)
    .bind(optional_text(budget.get("currency")))
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(id) = existing_id {
        if !overwrite_existing {
            return Ok(ImportBudgetRowAction::Skipped);
        }
        let mut fields = BudgetRecord::new();
        for key in ["name", "amount_cents", "end_date", "alert_threshold", "enabled"] {
            fields.insert(key.into(), field_or_null(budget, key));
        }
        fields.insert("metadata".into(), Value::Null);
        fields.insert("updated_at".into(), Value::Null);
        update_postgres_budget_on_tx(tx, user_id, id, &fields).await?;
        Ok(ImportBudgetRowAction::Updated(id))
    } else {
        let id = insert_postgres_budget_on_tx(tx, user_id, budget).await?;
        Ok(ImportBudgetRowAction::Created(id))
    }
}
