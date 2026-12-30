#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：创建注册用户并可选写入 standard_daily_v1 默认包，整个流程在同一事务内完成。
pub async fn create_postgres_registered_user_with_defaults(
    pool: &PostgresPool,
    draft: &RegisterUserDraft,
    preset_categories: &[RegisterPresetCategory],
    default_package: RegisterDefaultSeedPackage,
    auth_log: &AuthLogDraft,
) -> DbResult<RegisterUserResult> {
    let mut transaction = pool.begin().await.map_err(postgres_auth_error)?;
    if !draft.email.is_empty()
        && lock_postgres_normalized_email(&mut transaction, &draft.email, None)
            .await?
            .is_some()
    {
        return Err(DbError::InvalidOperation(EMAIL_EXISTS.into()));
    }
    let result =
        insert_registered_user(&mut transaction, draft, preset_categories, default_package).await?;
    transaction.commit().await.map_err(postgres_auth_error)?;
    create_postgres_auth_log(
        pool,
        &AuthLogDraft {
            user_id: Some(user_id_from_i64(result.user_id)?),
            ..auth_log.clone()
        },
    )
    .await?;
    Ok(result)
}

async fn insert_registered_user(
    transaction: &mut sqlx::Transaction<'_, Postgres>,
    draft: &RegisterUserDraft,
    preset_categories: &[RegisterPresetCategory],
    default_package: RegisterDefaultSeedPackage,
) -> DbResult<RegisterUserResult> {
    let mut metadata = Map::new();
    metadata.insert(
        "nickname".to_string(),
        Value::String(draft.nickname.clone()),
    );
    metadata.insert(
        "language".to_string(),
        Value::String(draft.language.clone()),
    );
    metadata.insert(
        "default_currency".to_string(),
        Value::String(draft.default_currency.clone()),
    );
    metadata.insert(
        "first_day_of_week".to_string(),
        Value::from(draft.first_day_of_week),
    );
    metadata.insert(
        "email_verified".to_string(),
        Value::from(draft.email_verified),
    );
    metadata.insert("is_active".to_string(), Value::Bool(true));
    metadata.insert("import_learning_enabled".to_string(), Value::Bool(true));

    let row = sqlx::query(
        r#"
        INSERT INTO users (
            username, email, display_name, password_hash, metadata, created_at, updated_at
        ) VALUES ($1, $2, $3, $4, $5, $6::timestamptz, $6::timestamptz)
        RETURNING id
        "#,
    )
    .bind(&draft.username)
    .bind(&draft.email)
    .bind(&draft.nickname)
    .bind(&draft.password_hash)
    .bind(Json(Value::Object(metadata.clone())))
    .bind(&draft.created_at)
    .fetch_one(&mut **transaction)
    .await?;
    let user_id: i64 = row.try_get("id").map_err(postgres_auth_error)?;

    let (default_account_id, cash_account_id) = insert_postgres_default_accounts(
        transaction,
        user_id,
        draft,
        default_package.includes_accounts(),
    )
    .await?;
    if let Some(default_account_id) = default_account_id {
        metadata.insert(
            "default_account_id".to_string(),
            Value::from(default_account_id),
        );
    }
    if let Some(cash_account_id) = cash_account_id {
        metadata.insert("cash_account_id".to_string(), Value::from(cash_account_id));
    }
    sqlx::query("UPDATE users SET metadata = $1, updated_at = $2::timestamptz WHERE id = $3")
        .bind(Json(Value::Object(metadata)))
        .bind(&draft.created_at)
        .bind(user_id)
        .execute(&mut **transaction)
        .await
        .map_err(postgres_auth_error)?;

    // A selected authoritative category package replaces legacy client templates, never appends to them.
    if !default_package.includes_categories() {
        insert_postgres_preset_categories(transaction, user_id, preset_categories, draft).await?;
    }
    let default_seed =
        insert_postgres_selected_defaults(transaction, user_id, draft, default_package).await?;

    Ok(RegisterUserResult {
        user_id,
        preset_categories_saved: !preset_categories.is_empty()
            || default_package.includes_categories(),
        preset_accounts_saved: default_account_id.is_some(),
        cash_account_id,
        default_account_id,
        default_seed,
    })
}

pub struct OidcProvisionDraft<'a> {
    pub identity: &'a str,
    pub label: &'a str,
    pub metadata: &'a Value,
    pub email: Option<&'a str>,
    pub email_verified: Option<bool>,
    pub username: Option<&'a str>,
    pub display_name: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum OidcProvisionResult {
    Bound(i64),
    ExistingEmailUser(i64),
}

/// Create the local profile, standard defaults, binding and binding audit as one unit.
pub async fn create_and_bind_tailscale_oidc_user(
    pool: &PostgresPool,
    provision: OidcProvisionDraft<'_>,
) -> DbResult<OidcProvisionResult> {
    let OidcProvisionDraft {
        identity,
        label,
        metadata,
        email,
        email_verified,
        username,
        display_name,
    } = provision;
    let mut base: String = username
        .or(email)
        .unwrap_or_default()
        .split('@')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(20)
        .collect();
    if base.len() < 3 || !base.starts_with(|c: char| c.is_ascii_alphabetic()) {
        base = "tailscale".into();
    }
    let mut draft = RegisterUserDraft {
        username: base.clone(),
        nickname: display_name.or(username).unwrap_or(label).to_owned(),
        email: email.unwrap_or_default().to_owned(),
        email_verified: email.is_some() && email_verified == Some(true),
        password_hash: String::new(),
        language: "zh_Hans".into(),
        default_currency: "CNY".into(),
        first_day_of_week: 1,
        created_at: chrono::Utc::now().to_rfc3339(),
    };
    for attempt in 0..8 {
        let mut tx = pool.begin().await?;
        // Serialize different subjects arriving with the same email; never auto-link by email.
        if let Some(email) = email {
            if let Some(id) = lock_postgres_normalized_email(&mut tx, email, None).await? {
                tx.rollback().await?;
                return Ok(
                    match crate::auth_credentials::tailscale_oidc_identity_user(pool, identity)
                        .await?
                    {
                        Some(winner) => OidcProvisionResult::Bound(winner),
                        None => OidcProvisionResult::ExistingEmailUser(id),
                    },
                );
            }
        }
        let result = insert_registered_user(
            &mut tx,
            &draft,
            &[],
            RegisterDefaultSeedPackage::StandardDailyV1,
        )
        .await;
        let user_id = match result {
            Err(DbError::Postgres(sqlx::Error::Database(e)))
                if e.constraint() == Some("users_username_key") =>
            {
                tx.rollback().await?;
                let suffix = format!("{:x}", Sha256::digest(format!("{identity}:{attempt}")));
                draft.username = format!("{base}_{}", &suffix[..10]);
                continue;
            }
            other => other?.user_id,
        };
        if let Err(error) = crate::auth_credentials::insert_tailscale_oidc_identity(
            &mut tx, user_id, identity, label, metadata,
        )
        .await
        {
            tx.rollback().await?;
            if matches!(&error, DbError::Postgres(sqlx::Error::Database(e)) if e.constraint() == Some("uq_tailscale_oidc_identity"))
            {
                return crate::auth_credentials::tailscale_oidc_identity_user(pool, identity)
                    .await?
                    .map(OidcProvisionResult::Bound)
                    .ok_or(error);
            }
            return Err(error);
        }
        tx.commit().await?;
        create_postgres_auth_log(
            pool,
            &AuthLogDraft {
                user_id: Some(user_id_from_i64(user_id)?),
                username: draft.username,
                event_type: "register_success".into(),
                ip_address: "tailscale_oidc".into(),
                user_agent: String::new(),
                success: true,
                error_message: None,
                metadata: None,
                created_at: draft.created_at,
            },
        )
        .await?;
        return Ok(OidcProvisionResult::Bound(user_id));
    }
    Err(DbError::InvalidOperation(
        "OIDC username unavailable".into(),
    ))
}

async fn insert_postgres_default_accounts(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: i64,
    draft: &RegisterUserDraft,
    standard_accounts: bool,
) -> DbResult<(Option<i64>, Option<i64>)> {
    let zh = standard_accounts || draft.language.to_ascii_lowercase().starts_with("zh");
    let accounts = if zh {
        [("现金", "1", 0), ("银行卡", "2", 1)]
    } else {
        [("Cash", "1", 0), ("Bank Card", "2", 1)]
    };
    let mut created = Vec::new();
    for (name, account_type, display_order) in accounts {
        let row = sqlx::query(
            r#"
            INSERT INTO accounts (
                user_id, name, account_type, currency, balance_cents,
                is_active, display_order, metadata, created_at, updated_at
            ) VALUES ($1, $2, $3, $4, 0, TRUE, $5, $6, $7::timestamptz, $7::timestamptz)
            ON CONFLICT (user_id, name) DO UPDATE
                SET updated_at = EXCLUDED.updated_at
            RETURNING id
            "#,
        )
        .bind(user_id)
        .bind(name)
        .bind(account_type)
        .bind(&draft.default_currency)
        .bind(display_order)
        .bind(Json(
            json!({ "source": "register_default", "initial_balance_cents": 0 }),
        ))
        .bind(&draft.created_at)
        .fetch_one(&mut **transaction)
        .await
        .map_err(postgres_auth_error)?;
        created.push(row.try_get::<i64, _>("id").map_err(postgres_auth_error)?);
    }
    Ok((created.first().copied(), created.first().copied()))
}
