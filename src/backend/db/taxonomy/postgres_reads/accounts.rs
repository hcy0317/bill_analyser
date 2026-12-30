/// 中文说明：按当前用户读取账户主数据列表，并保持 display_order 与名称排序合同。
pub async fn list_postgres_accounts(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<Vec<AccountRecord>> {
    let rows = sqlx::query(
        r#"
        SELECT id, user_id, name, account_type, payment_method, currency,
            balance_cents, is_active, display_order, metadata, created_at, updated_at
        FROM accounts
        WHERE user_id = $1
        ORDER BY display_order ASC, name ASC
        "#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(account_from_postgres_row).collect()
}

/// 中文说明：按账户 ID 与用户边界读取单个账户，避免跨用户访问恢复或编辑数据。
pub async fn get_postgres_account_by_id(
    pool: &PostgresPool,
    account_id: i64,
    user_id: i64,
) -> DbResult<Option<AccountRecord>> {
    let row = sqlx::query(&account_select_sql("WHERE id = $1 AND user_id = $2"))
        .bind(account_id)
        .bind(user_id)
        .fetch_optional(pool)
        .await?;
    row.map(account_from_postgres_row).transpose()
}

/// 中文说明：读取指定父账户下的子账户，用于前端父子账户编辑和删除级联编排。
pub async fn get_postgres_sub_accounts(
    pool: &PostgresPool,
    parent_id: i64,
    user_id: i64,
) -> DbResult<Vec<AccountRecord>> {
    let rows = sqlx::query(
        r#"
        SELECT id, user_id, name, account_type, payment_method, currency,
            balance_cents, is_active, display_order, metadata, created_at, updated_at
        FROM accounts
        WHERE user_id = $1 AND metadata->>'parent_id' = $2
        ORDER BY display_order ASC, name ASC
        "#,
    )
    .bind(user_id)
    .bind(parent_id.to_string())
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(account_from_postgres_row).collect()
}

/// 中文说明：创建账户主数据，并复用账户插入 helper 统一处理金额分、metadata 与排序字段。
pub async fn create_postgres_account(
    pool: &PostgresPool,
    payload: &Value,
    user_id: i64,
) -> DbResult<i64> {
    let mut transaction = pool.begin().await?;
    let account_id = insert_postgres_account(&mut transaction, payload, user_id, None).await?;
    transaction.commit().await?;
    Ok(account_id)
}

/// Save account details and any explicitly supplied sub-account changes atomically.
pub async fn update_postgres_account(
    pool: &PostgresPool,
    account_id: i64,
    patch: &AccountProfilePatch,
    children: &[SubAccountEdit],
    user_id: i64,
) -> DbResult<bool> {
    let mut tx = pool.begin().await?;
    let found: Option<i64> =
        sqlx::query_scalar("SELECT id FROM accounts WHERE id = $1 AND user_id = $2 FOR UPDATE")
            .bind(account_id)
            .bind(user_id)
            .fetch_optional(&mut *tx)
            .await?;
    if found.is_none() {
        return Ok(false);
    }
    if !children.is_empty() {
        edit_postgres_sub_accounts(&mut tx, user_id, account_id, children).await?;
    }
    apply_account_profile_patch(&mut tx, user_id, account_id, patch).await?;
    tx.commit().await?;
    Ok(true)
}

async fn edit_postgres_sub_accounts(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    parent_id: i64,
    children: &[SubAccountEdit],
) -> DbResult<()> {
    let existing: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM accounts WHERE user_id = $1 AND metadata->>'parent_id' = $2 ORDER BY id FOR UPDATE",
    )
    .bind(user_id)
    .bind(parent_id.to_string())
    .fetch_all(&mut **tx)
    .await?;
    let mut remaining: BTreeSet<i64> = existing.into_iter().collect();
    for child in children {
        if let SubAccountEdit::Update { id, .. } = child {
            if !remaining.remove(id) {
                return Err(DbError::InvalidOperation(
                    "Sub-account is duplicated or does not belong to this account".to_string(),
                ));
            }
        }
    }
    for child in children {
        match child {
            SubAccountEdit::Update { id, patch } => {
                apply_account_profile_patch(tx, user_id, *id, patch).await?;
            }
            SubAccountEdit::Create(payload) => {
                insert_postgres_account(tx, payload, user_id, Some(parent_id)).await?;
            }
        }
    }
    if !remaining.is_empty() {
        sqlx::query("DELETE FROM accounts WHERE user_id = $1 AND id = ANY($2)")
            .bind(user_id)
            .bind(remaining.into_iter().collect::<Vec<_>>())
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

async fn apply_account_profile_patch(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    account_id: i64,
    patch: &AccountProfilePatch,
) -> DbResult<()> {
    let mut metadata = Map::new();
    for (key, value) in [
        ("category", patch.category.map(Value::from)),
        (
            "credit_card_statement_date",
            patch.credit_card_statement_date
                .map(|day| day.map_or(Value::Null, Value::from)),
        ),
        ("icon", patch.icon.as_deref().map(Value::from)),
        ("color", patch.color.as_deref().map(Value::from)),
        ("comment", patch.comment.as_deref().map(Value::from)),
    ] {
        if let Some(value) = value {
            metadata.insert(key.to_owned(), value);
        }
    }
    if patch.name.is_none()
        && patch.account_type.is_none()
        && patch.hidden.is_none()
        && patch.display_order.is_none()
        && metadata.is_empty()
    {
        return Ok(());
    }
    let mut query = QueryBuilder::<Postgres>::new(
        "UPDATE accounts SET updated_at = now(), version = version + 1",
    );
    if let Some(name) = &patch.name {
        query.push(", name = ").push_bind(name);
    }
    if let Some(account_type) = patch.account_type {
        query
            .push(", account_type = ")
            .push_bind(account_type.to_string());
    }
    if let Some(hidden) = patch.hidden {
        query.push(", is_active = ").push_bind(!hidden);
    }
    if let Some(display_order) = patch.display_order {
        query.push(", display_order = ").push_bind(display_order);
    }
    if !metadata.is_empty() {
        query.push(", metadata = CASE WHEN jsonb_typeof(metadata) = 'object' THEN metadata ELSE '{}'::jsonb END || ")
            .push_bind(Value::Object(metadata));
    }
    query
        .push(" WHERE user_id = ")
        .push_bind(user_id)
        .push(" AND id = ")
        .push_bind(account_id);
    query.build().execute(&mut **tx).await.map_err(|error| {
        if error.as_database_error().is_some_and(|error| error.is_unique_violation()) {
            DbError::InvalidOperation("Account name already exists".to_owned())
        } else {
            DbError::from(error)
        }
    })?;
    Ok(())
}

/// 中文说明：按用户边界删除账户记录；父子账户级联由上层 handler 显式编排。
pub async fn delete_postgres_account(
    pool: &PostgresPool,
    account_id: i64,
    user_id: i64,
) -> DbResult<bool> {
    let changed = sqlx::query("DELETE FROM accounts WHERE id = $1 AND user_id = $2")
        .bind(account_id)
        .bind(user_id)
        .execute(pool)
        .await?
        .rows_affected();
    Ok(changed > 0)
}

/// 中文说明：批量保存账户展示顺序，事务内逐项校验 user-scope 防止排序串号。
pub async fn update_postgres_account_display_orders(
    pool: &PostgresPool,
    orders: &[AccountDisplayOrder],
    user_id: i64,
) -> DbResult<bool> {
    let mut transaction = pool.begin().await?;
    for order in orders {
        sqlx::query(
            r#"
            UPDATE accounts
            SET display_order = $1, updated_at = now(), version = version + 1
            WHERE id = $2 AND user_id = $3
            "#,
        )
        .bind(i64_to_i32(order.display_order))
        .bind(order.account_id)
        .bind(user_id)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(true)
}
