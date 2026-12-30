use std::{env, error::Error, fs, str::FromStr};

use bill_analyser_db::{
    create_postgres_account, postgres_migrations_dir, run_postgres_migrations,
    taxonomy::postgres_reads::{
        create_postgres_account_rule, create_postgres_template, get_postgres_template_by_id,
        list_postgres_account_rules, update_postgres_account_rule, update_postgres_template,
    },
    DbError,
};
use serde_json::{json, Value};
use sqlx::{postgres::PgConnectOptions, postgres::PgPoolOptions, Executor, Row};

#[tokio::test]
async fn account_rule_repository_ignores_deprecated_scope_payload_without_columns(
) -> Result<(), Box<dyn Error>> {
    let Ok(postgres_url) = env::var("BILL_ANALYSER_TEST_POSTGRES_URL") else {
        return Ok(());
    };
    let unique = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let test_db = format!("account_rule_repo_test_{unique}");
    let base_options = PgConnectOptions::from_str(&postgres_url)?;
    let admin_pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(base_options.clone().database("postgres"))
        .await?;
    admin_pool
        .execute(format!(r#"CREATE DATABASE "{}""#, test_db).as_str())
        .await?;

    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(base_options.database(&test_db))
        .await?;
    run_postgres_migrations(&pool).await?;

    assert_account_rule_scope_columns_absent(&pool).await?;

    let user_id: i64 =
        sqlx::query("INSERT INTO users (username, email) VALUES ($1, $2) RETURNING id")
            .bind(format!("account-rule-repo-{unique}"))
            .bind(format!("account-rule-repo-{unique}@example.test"))
            .fetch_one(&pool)
            .await?
            .try_get("id")?;
    let error = create_postgres_account(
        &pool,
        &json!({
            "name": format!("非法余额账户-{unique}"),
            "type": "1",
            "currency": "CNY",
            "balanceCents": "18.5"
        }),
        user_id,
    )
    .await
    .expect_err("decimal balance cents should be rejected");
    assert_invalid_cents_error(error, "balanceCents");

    let account_id = create_postgres_account(
        &pool,
        &json!({
            "name": format!("工资卡-{unique}"),
            "type": "1",
            "currency": "CNY",
            "balance_cents": 0
        }),
        user_id,
    )
    .await?;

    let error = create_postgres_template(
        &pool,
        &json!({
            "templateType": 1,
            "name": format!("非法模板-{unique}"),
            "sourceAmountCents": "18.5"
        }),
        user_id,
    )
    .await
    .expect_err("decimal template create cents should be rejected");
    assert_invalid_cents_error(error, "sourceAmountCents");
    let template_id = create_postgres_template(
        &pool,
        &json!({
            "templateType": 1,
            "name": format!("合法模板-{unique}"),
            "sourceAmountCents": 1234,
            "destinationAmountCents": 0
        }),
        user_id,
    )
    .await?;
    let error = update_postgres_template(
        &pool,
        template_id,
        &json!({
            "name": format!("合法模板-{unique}"),
            "destinationAmountCents": true
        }),
        user_id,
        Some(1),
    )
    .await
    .expect_err("boolean template update cents should be rejected");
    assert_invalid_cents_error(error, "destinationAmountCents");

    let plan_id = create_postgres_template(
        &pool,
        &json!({
            "templateType": 2, "name": "隐藏但启用的计划", "sourceAmountCents": 12345,
            "sourceAccountId": account_id.to_string(), "hidden": true, "enabled": true,
            "scheduledFrequencyType": 2, "scheduledFrequency": "5",
            "scheduledStartDate": "2026-10-05", "scheduledNextDate": "2026-11-05"
        }),
        user_id,
    )
    .await?;
    let plan = get_postgres_template_by_id(&pool, plan_id, user_id, Some(2))
        .await?
        .unwrap();
    assert_eq!(plan["enabled"], true);
    assert_eq!(plan["hidden"], true);
    assert_eq!(plan["scheduledNextDate"], "2026-11-05");
    assert!(
        update_postgres_template(
            &pool,
            plan_id,
            &json!({"templateType": 2, "enabled": false}),
            user_id,
            Some(2)
        )
        .await?
    );
    assert!(
        update_postgres_template(&pool, plan_id, &json!({"hidden": false}), user_id, Some(2))
            .await?
    );
    let paused = get_postgres_template_by_id(&pool, plan_id, user_id, Some(2))
        .await?
        .unwrap();
    assert_eq!(paused["enabled"], false);
    assert_eq!(paused["hidden"], false);
    assert_eq!(paused["sourceAmountCents"], 12345);
    assert_eq!(paused["scheduledNextDate"], "2026-11-05");
    assert_eq!(paused["name"], "隐藏但启用的计划");
    assert!(update_postgres_template(
        &pool,
        plan_id,
        &json!({"templateType": 2, "enabled": "false"}),
        user_id,
        Some(2)
    )
    .await
    .is_err());
    assert!(
        !update_postgres_template(
            &pool,
            plan_id,
            &json!({"enabled": true}),
            user_id + 1,
            Some(2)
        )
        .await?
    );
    assert!(
        !update_postgres_template(&pool, plan_id, &json!({"enabled": true}), user_id, Some(1))
            .await?
    );
    assert!(
        update_postgres_template(&pool, plan_id, &json!({"enabled": true}), user_id, Some(2))
            .await?
    );
    let resumed = get_postgres_template_by_id(&pool, plan_id, user_id, Some(2))
        .await?
        .unwrap();
    assert_eq!(resumed["enabled"], true);
    assert_eq!(resumed["autoCreate"], false);
    assert_eq!(resumed["scheduledNextDate"], "2026-11-05");
    assert!(
        update_postgres_template(
            &pool,
            plan_id,
            &json!({"name": "调整后的计划", "enabled": false}),
            user_id,
            Some(2),
        )
        .await?
    );
    let renamed = get_postgres_template_by_id(&pool, plan_id, user_id, Some(2))
        .await?
        .unwrap();
    assert_eq!(renamed["enabled"], false);
    assert_eq!(renamed["name"], "调整后的计划");
    assert_eq!(renamed["scheduledNextDate"], "2026-11-05");

    let rule_id = create_postgres_account_rule(
        &pool,
        &json!({
            "account_id": account_id,
            "name": "工资卡识别",
            "rule_expression": format!("OR={{工资卡-{unique}}}"),
            "regex_enabled": true,
            "enabled": false,
            "priority": 5,
            "source": "llm",
            "account_role_scope": "destination",
            "transaction_type_scope": "income",
            "field_scope": ["parser"]
        }),
        user_id,
    )
    .await?
    .expect("created account rule");

    let rules = list_postgres_account_rules(&pool, user_id, None, false).await?;
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0]["id"], rule_id);
    assert_eq!(
        rules[0]["rule_expression"],
        format!("OR={{工资卡-{unique}}}")
    );
    assert!(rules[0].get("account_role_scope").is_none());
    assert!(rules[0].get("transaction_type_scope").is_none());
    assert!(rules[0].get("field_scope").is_none());

    let updated = update_postgres_account_rule(
        &pool,
        rule_id,
        &json!({
            "priority": 2,
            "id": rule_id,
            "user_id": user_id,
            "userId": user_id,
            "created_at": "ignored",
            "createdAt": "ignored",
            "updated_at": "ignored",
            "updatedAt": "ignored",
            "applied_count": 1,
            "appliedCount": 1,
            "last_applied_at": "ignored",
            "lastAppliedAt": "ignored",
            "match_count": 9,
            "matchCount": 9,
            "last_matched_at": "ignored",
            "lastMatchedAt": "ignored",
            "source_key": "ignored",
            "sourceKey": "ignored",
            "account_name": "ignored",
            "accountName": "ignored",
            "account_type": "ignored",
            "accountType": "ignored",
            "account_hidden": true,
            "accountHidden": true,
            "account_role_scope": "source",
            "accountRoleScope": "destination",
            "transaction_type_scope": "expense",
            "transactionTypeScope": "income",
            "field_scope": ["counterparty"],
            "fieldScope": ["parser"]
        }),
        user_id,
    )
    .await?;
    assert!(updated);

    let rules = list_postgres_account_rules(&pool, user_id, Some(account_id), false).await?;
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0]["priority"], 2);
    assert!(rules[0].get("account_role_scope").is_none());
    assert!(rules[0].get("transaction_type_scope").is_none());
    assert!(rules[0].get("field_scope").is_none());

    let expression = "OR={奖金}";
    for (patch, expression, regex_enabled) in [
        (json!({"rule_expression": expression}), expression, true),
        (json!({"regex_enabled": false}), expression, false),
        (
            json!({"ruleExpression": "OR={示例}", "regexEnabled": true}),
            "OR={示例}",
            true,
        ),
        (
            json!({
                "ruleExpression": "OR={alias}", "rule_expression": expression,
                "regexEnabled": true, "regex_enabled": false
            }),
            expression,
            false,
        ),
    ] {
        assert!(update_postgres_account_rule(&pool, rule_id, &patch, user_id).await?);
        let stored: Value = sqlx::query_scalar(
            r#"
            SELECT jsonb_build_object(
                'rule_expression', rule_expression, 'regex_enabled', regex_enabled,
                'account_id', account_id, 'name', name, 'priority', priority,
                'enabled', enabled, 'source', source
            )
            FROM account_rules WHERE id = $1 AND user_id = $2
            "#,
        )
        .bind(rule_id)
        .bind(user_id)
        .fetch_one(&pool)
        .await?;
        assert_eq!(
            stored,
            json!({
                "rule_expression": {"expression": expression, "regex_enabled": regex_enabled},
                "regex_enabled": regex_enabled,
                "account_id": account_id,
                "name": "工资卡识别",
                "priority": 2,
                "enabled": false,
                "source": "llm",
            }),
            "after patch {patch}"
        );
    }

    // Metadata-only edits retain legacy JSON exactly; regex-only edits canonicalize its text.
    let legacy = json!({"operator": "contains_any", "values": ["示例"], "extra": true});
    sqlx::query("UPDATE account_rules SET rule_expression = $1 WHERE id = $2 AND user_id = $3")
        .bind(&legacy)
        .bind(rule_id)
        .bind(user_id)
        .execute(&pool)
        .await?;
    for (patch, expected, flag) in [
        (json!({"priority": 2}), legacy, false),
        (
            json!({"regex_enabled": true}),
            json!({"expression": "OR={示例}", "regex_enabled": true}),
            true,
        ),
    ] {
        assert!(update_postgres_account_rule(&pool, rule_id, &patch, user_id).await?);
        let stored: (Value, bool) = sqlx::query_as(
            "SELECT rule_expression, regex_enabled FROM account_rules WHERE id = $1 AND user_id = $2",
        )
        .bind(rule_id)
        .bind(user_id)
        .fetch_one(&pool)
        .await?;
        assert_eq!(stored, (expected, flag));
    }

    // Even when a later alias is valid, an earlier invalid value must be rejected.
    for patch in [
        json!({"ruleExpression": null, "rule_expression": expression}),
        json!({"regexEnabled": {}, "regex_enabled": false}),
    ] {
        assert!(
            update_postgres_account_rule(&pool, rule_id, &patch, user_id)
                .await
                .is_err()
        );
    }

    // A valid account-id patch must also work when the transaction owns the only connection.
    assert!(
        update_postgres_account_rule(
            &pool,
            rule_id,
            &json!({"account_id": account_id, "name": "更新后的工资卡"}),
            user_id,
        )
        .await?
    );
    let before_version: i64 =
        sqlx::query_scalar("SELECT version FROM account_rules WHERE id = $1 AND user_id = $2")
            .bind(rule_id)
            .bind(user_id)
            .fetch_one(&pool)
            .await?;

    // Ordinary independent edits on the same fixture rule must compose.
    let concurrent_pool = PgPoolOptions::new()
        .max_connections(2)
        .connect_with(PgConnectOptions::from_str(&postgres_url)?.database(&test_db))
        .await?;
    let expression_patch = json!({"rule_expression": "OR={薪资}"});
    let metadata_patch = json!({"regex_enabled": true, "enabled": true, "priority": 8});
    let (expression_result, metadata_result) = tokio::join!(
        update_postgres_account_rule(&concurrent_pool, rule_id, &expression_patch, user_id),
        update_postgres_account_rule(&concurrent_pool, rule_id, &metadata_patch, user_id),
    );
    assert!(expression_result?);
    assert!(metadata_result?);
    concurrent_pool.close().await;

    assert!(!update_postgres_account_rule(
        &pool,
        rule_id,
        &json!({"field_scope": ["parser"]}),
        user_id,
    )
    .await?);
    assert!(update_postgres_account_rule(
        &pool,
        rule_id,
        &json!({"name": "不应保存", "priority": {}}),
        user_id,
    )
    .await
    .is_err());

    let stored: Value = sqlx::query_scalar(
        r#"
        SELECT jsonb_build_object(
            'rule_expression', rule_expression, 'regex_enabled', regex_enabled,
            'account_id', account_id, 'name', name, 'priority', priority,
            'enabled', enabled, 'source', source, 'version', version
        )
        FROM account_rules WHERE id = $1 AND user_id = $2
        "#,
    )
    .bind(rule_id)
    .bind(user_id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(
        stored,
        json!({
            "rule_expression": {"expression": "OR={薪资}", "regex_enabled": true},
            "regex_enabled": true,
            "account_id": account_id,
            "name": "更新后的工资卡",
            "priority": 8,
            "enabled": true,
            "source": "llm",
            "version": before_version + 2,
        })
    );

    pool.close().await;
    admin_pool
        .execute(format!(r#"DROP DATABASE IF EXISTS "{}" WITH (FORCE)"#, test_db).as_str())
        .await?;

    Ok(())
}

fn assert_invalid_cents_error(error: DbError, field: &str) {
    match error {
        DbError::InvalidOperation(message) => {
            assert!(message.contains(field), "{message}");
            assert!(message.contains("integer cents"), "{message}");
        }
        other => panic!("expected invalid cents error, got {other:?}"),
    }
}

#[tokio::test]
async fn account_rule_scope_cleanup_migrates_existing_database_with_original_initial_schema(
) -> Result<(), Box<dyn Error>> {
    let Ok(postgres_url) = env::var("BILL_ANALYSER_TEST_POSTGRES_URL") else {
        return Ok(());
    };
    let unique = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let test_db = format!("account_rule_scope_migration_test_{unique}");
    let base_options = PgConnectOptions::from_str(&postgres_url)?;
    let admin_pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(base_options.clone().database("postgres"))
        .await?;
    admin_pool
        .execute(format!(r#"CREATE DATABASE "{}""#, test_db).as_str())
        .await?;

    let old_migrations_dir = env::temp_dir().join(format!("bill-analyser-old-migrations-{unique}"));
    fs::create_dir_all(&old_migrations_dir)?;
    for entry in fs::read_dir(postgres_migrations_dir())? {
        let entry = entry?;
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        if file_name.ends_with(".sql") && !file_name.starts_with("0012_") {
            fs::copy(entry.path(), old_migrations_dir.join(file_name.as_ref()))?;
        }
    }

    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(base_options.database(&test_db))
        .await?;

    let old_migrator = sqlx::migrate::Migrator::new(old_migrations_dir.clone()).await?;
    old_migrator.run(&pool).await?;
    assert_account_rule_scope_columns_present(&pool).await?;
    assert_index_present(&pool, "idx_account_rules_user_enabled_type_priority").await?;

    let user_id: i64 =
        sqlx::query("INSERT INTO users (username, email) VALUES ($1, $2) RETURNING id")
            .bind(format!("account-rule-migration-{unique}"))
            .bind(format!("account-rule-migration-{unique}@example.test"))
            .fetch_one(&pool)
            .await?
            .try_get("id")?;
    let account_id = create_postgres_account(
        &pool,
        &json!({
            "name": format!("迁移账户-{unique}"),
            "type": "1",
            "currency": "CNY",
            "balance_cents": 0
        }),
        user_id,
    )
    .await?;

    sqlx::query(
        r#"
        INSERT INTO account_rules (
            user_id,
            account_id,
            name,
            account_role_scope,
            transaction_type_scope,
            field_scope,
            rule_expression,
            regex_enabled,
            enabled,
            priority
        ) VALUES ($1, $2, $3, 'source', 'expense', '["summary"]'::jsonb, '{}'::jsonb, false, true, 7)
        "#,
    )
    .bind(user_id)
    .bind(account_id)
    .bind(format!("旧 scope 规则-{unique}"))
    .execute(&pool)
    .await?;
    let before_count: i64 = sqlx::query_scalar("SELECT COUNT(*)::BIGINT FROM account_rules")
        .fetch_one(&pool)
        .await?;

    run_postgres_migrations(&pool).await?;

    assert_account_rule_scope_columns_absent(&pool).await?;
    assert_index_present(&pool, "idx_account_rules_user_enabled_priority").await?;
    let after_count: i64 = sqlx::query_scalar("SELECT COUNT(*)::BIGINT FROM account_rules")
        .fetch_one(&pool)
        .await?;
    assert_eq!(after_count, before_count);

    pool.close().await;
    admin_pool
        .execute(format!(r#"DROP DATABASE IF EXISTS "{}" WITH (FORCE)"#, test_db).as_str())
        .await?;
    fs::remove_dir_all(&old_migrations_dir)?;

    Ok(())
}

async fn assert_account_rule_scope_columns_absent(
    pool: &bill_analyser_db::PostgresPool,
) -> Result<(), Box<dyn Error>> {
    let count: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)::BIGINT
        FROM information_schema.columns
        WHERE table_name = 'account_rules'
          AND column_name IN ('account_role_scope', 'transaction_type_scope', 'field_scope')
        "#,
    )
    .fetch_one(pool)
    .await?;
    assert_eq!(count, 0);
    Ok(())
}

async fn assert_account_rule_scope_columns_present(
    pool: &bill_analyser_db::PostgresPool,
) -> Result<(), Box<dyn Error>> {
    let count: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)::BIGINT
        FROM information_schema.columns
        WHERE table_name = 'account_rules'
          AND column_name IN ('account_role_scope', 'transaction_type_scope', 'field_scope')
        "#,
    )
    .fetch_one(pool)
    .await?;
    assert_eq!(count, 3);
    Ok(())
}

async fn assert_index_present(
    pool: &bill_analyser_db::PostgresPool,
    index_name: &str,
) -> Result<(), Box<dyn Error>> {
    let exists: bool = sqlx::query_scalar(
        r#"
        SELECT EXISTS (
            SELECT 1
            FROM pg_indexes
            WHERE schemaname = 'public'
              AND indexname = $1
        )
        "#,
    )
    .bind(index_name)
    .fetch_one(pool)
    .await?;
    assert!(exists, "missing index {index_name}");
    Ok(())
}
