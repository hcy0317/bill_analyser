use std::{env, error::Error, str::FromStr};

use bill_analyser_db::{
    run_postgres_migrations,
    taxonomy::settings_bundle::{
        export_taxonomy_sections, import_postgres_settings_bundle,
        normalize_settings_bundle_sections,
    },
};
use serde_json::{json, Value};
use sqlx::{postgres::PgConnectOptions, postgres::PgPoolOptions, Executor, Row};

#[test]
fn settings_bundle_taxonomy_export_preserves_importable_refs_and_minor_units(
) -> Result<(), Box<dyn Error>> {
    let sections = export_taxonomy_sections(&json!({
        "accounts": [
            {"id": 1, "name": "现金", "type": 1, "currency": "CNY", "balanceCents": 1234},
            {"id": 2, "name": "工资卡", "type": 1, "currency": "CNY", "balanceCents": 0}
        ],
        "categories": [{
            "id": 3,
            "type": 3,
            "main_category": "餐饮",
            "sub_category": "午餐"
        }],
        "tags": [{"id": 7, "name": "项目"}],
        "templates": [{
            "id": "8",
            "templateType": 1,
            "name": "午餐模板",
            "type": 3,
            "categoryId": "3",
            "sourceAccountId": "1",
            "sourceAmountCents": 1999,
            "destinationAmountCents": 0,
            "tagIds": ["7"]
        }],
        "scheduled": [{
            "id": "9",
            "templateType": 2,
            "name": "房租计划",
            "type": 4,
            "categoryId": "3",
            "sourceAccountId": "1",
            "destinationAccountId": "2",
            "sourceAmountCents": 250000,
            "destinationAmountCents": 250000,
            "tagIds": ["7"],
            "scheduledStartDate": "2026-06-01"
        }]
    }))?;

    let account = &sections["accounts"][0];
    assert_eq!(account["externalRef"], "account:1");
    assert_eq!(account["balanceCents"], 1234);

    let template = &sections["transactionTemplates"][0];
    assert_eq!(template["sourceAccountRef"], "account:1");
    assert_eq!(template["sourceAccountName"], "现金");
    assert_eq!(template["categoryRef"], "category:3");
    assert_eq!(template["tagRefs"], json!(["tag:7"]));
    assert_eq!(template["sourceAmountCents"], 1999);
    assert!(template.get("id").is_none());
    assert!(template.get("tagIds").is_none());

    let scheduled = &sections["scheduledTransactions"][0];
    assert_eq!(scheduled["sourceAccountRef"], "account:1");
    assert_eq!(scheduled["destinationAccountRef"], "account:2");
    assert_eq!(scheduled["categoryRef"], "category:3");
    assert_eq!(scheduled["tagRefs"], json!(["tag:7"]));
    assert_eq!(scheduled["sourceAmountCents"], 250000);
    assert_eq!(scheduled["destinationAmountCents"], 250000);
    assert!(scheduled.get("id").is_none());
    assert!(scheduled.get("tagIds").is_none());

    let normalized = normalize_settings_bundle_sections(&json!({
        "schemaVersion": 1,
        "sections": sections
    }))?;
    assert_eq!(
        normalized["transactionTemplates"][0]["sourceAmountCents"],
        1999
    );
    assert_eq!(
        normalized["scheduledTransactions"][0]["destinationAmountCents"],
        250000
    );
    assert!(normalized["accountRecognitionRules"]
        .as_array()
        .unwrap()
        .is_empty());
    Ok(())
}

#[test]
fn settings_bundle_normalization_locks_identity_sections_and_errors() -> Result<(), Box<dyn Error>>
{
    let normalized = normalize_settings_bundle_sections(&json!({
        "schemaVersion": 1,
        "accounts": [
            {"externalRef": "account:cash", "name": "现金", "balanceCents": 1234},
            "ignored-non-object"
        ],
        "transactionCategories": [
            {"externalRef": "category:food", "mainCategory": "餐饮", "subCategory": "午餐"}
        ],
        "transactionTags": [
            {"externalRef": "tag:project", "name": "项目"}
        ],
        "transactionTemplates": [],
        "scheduledTransactions": [],
        "categoryRecognitionRules": [],
        "accountRecognitionRules": [],
        "llmConfigs": [{"provider": "local"}],
        "ocrConfig": []
    }))?;

    assert_eq!(normalized["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(normalized["accounts"][0]["balanceCents"], 1234);
    assert_eq!(
        normalized["transactionCategories"][0]["mainCategory"],
        "餐饮"
    );
    assert_eq!(normalized["transactionTags"][0]["name"], "项目");
    assert_eq!(normalized["llmConfigs"][0]["provider"], "local");
    assert!(normalized["ocrConfig"].as_array().unwrap().is_empty());

    let section_wrapped = normalize_settings_bundle_sections(&json!({
        "schemaVersion": 1,
        "sections": {
            "accounts": [{"externalRef": "account:bank", "name": "工资卡"}]
        }
    }))?;
    assert_eq!(section_wrapped["accounts"][0]["name"], "工资卡");
    assert!(section_wrapped["transactionCategories"]
        .as_array()
        .unwrap()
        .is_empty());

    let err = normalize_settings_bundle_sections(&json!({
        "schemaVersion": 1,
        "sections": {
            "accounts": {"externalRef": "account:not-list"}
        }
    }))
    .expect_err("non-list sections must be rejected");
    assert!(err
        .to_string()
        .contains("Settings bundle section accounts must be a list"));

    Ok(())
}

#[tokio::test]
async fn settings_bundle_import_upserts_templates_when_postgres_available(
) -> Result<(), Box<dyn Error>> {
    let Ok(postgres_url) = env::var("BILL_ANALYSER_TEST_POSTGRES_URL") else {
        return Ok(());
    };
    let unique = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let test_db = format!("settings_bundle_test_{unique}");
    let base_options = PgConnectOptions::from_str(&postgres_url)?;
    let admin_pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(base_options.clone().database("postgres"))
        .await?;
    admin_pool
        .execute(format!(r#"CREATE DATABASE "{}""#, test_db).as_str())
        .await?;

    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect_with(base_options.database(&test_db))
        .await?;
    run_postgres_migrations(&pool).await?;

    let user_id: i64 =
        sqlx::query("INSERT INTO users (username, email) VALUES ($1, $2) RETURNING id")
            .bind(format!("settings-bundle-{unique}"))
            .bind(format!("settings-bundle-{unique}@example.test"))
            .fetch_one(&pool)
            .await?
            .try_get("id")?;
    let cash_name = format!("现金-{unique}");
    let bank_name = format!("工资卡-{unique}");

    let bundle = settings_bundle_payload(unique, 1234, 250000, false);
    let dry_run = import_postgres_settings_bundle(&pool, &bundle, user_id, true).await?;
    assert_eq!(dry_run["dryRun"], true);
    assert_eq!(dry_run["sections"]["transactionTemplates"]["created"], 1);
    assert_eq!(dry_run["sections"]["scheduledTransactions"]["created"], 1);
    assert_eq!(dry_run["sections"]["accountRecognitionRules"]["created"], 1);
    assert_no_unsupported_template_warning(&dry_run);
    assert_deprecated_scope_warning(&dry_run);

    let template_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::BIGINT FROM transaction_templates WHERE user_id = $1")
            .bind(user_id)
            .fetch_one(&pool)
            .await?;
    assert_eq!(template_count, 0);
    assert_account_rule_scope_columns_absent(&pool).await?;

    let imported = import_postgres_settings_bundle(&pool, &bundle, user_id, false).await?;
    assert_eq!(imported["sections"]["transactionTemplates"]["created"], 1);
    assert_eq!(imported["sections"]["scheduledTransactions"]["created"], 1);
    assert_eq!(
        imported["sections"]["accountRecognitionRules"]["created"],
        1
    );
    assert_no_unsupported_template_warning(&imported);
    assert_deprecated_scope_warning(&imported);

    assert_template_row(&pool, user_id, 1, "午餐模板", 1234, 0, false).await?;
    assert_template_row(&pool, user_id, 2, "房租计划", 250000, 250000, false).await?;
    assert_account_balance_cents(&pool, user_id, &cash_name, 1234).await?;
    assert_account_balance_cents(&pool, user_id, &bank_name, 0).await?;
    assert_account_rule_row(
        &pool,
        user_id,
        "工资卡识别",
        &bank_name,
        false,
        "OR={工资卡-",
        3,
    )
    .await?;

    let ambiguous_amount_bundle = json!({
        "schemaVersion": 1,
        "sections": {
            "accounts": [{
                "externalRef": format!("account:ambiguous-cash:{unique}"),
                "name": format!("泛型现金-{unique}"),
                "type": 1,
                "currency": "CNY",
                "balanceCents": 0
            }],
            "transactionCategories": [{
                "externalRef": format!("category:ambiguous-lunch:{unique}"),
                "type": 3,
                "mainCategory": format!("泛型餐饮-{unique}"),
                "subCategory": "午餐"
            }],
            "transactionTags": [{
                "externalRef": format!("tag:ambiguous:{unique}"),
                "name": format!("泛型标签-{unique}")
            }],
            "transactionTemplates": [{
                "name": "泛型金额模板",
                "type": 3,
                "categoryRef": format!("category:ambiguous-lunch:{unique}"),
                "sourceAccountRef": format!("account:ambiguous-cash:{unique}"),
                "amount_cents": 9999,
                "tagRefs": [format!("tag:ambiguous:{unique}")]
            }],
            "scheduledTransactions": [{
                "name": "非法金额计划",
                "type": 4,
                "categoryRef": format!("category:ambiguous-lunch:{unique}"),
                "sourceAccountRef": format!("account:ambiguous-cash:{unique}"),
                "sourceAmountCents": true
            }]
        }
    });
    let ambiguous_import =
        import_postgres_settings_bundle(&pool, &ambiguous_amount_bundle, user_id, false).await?;
    assert_eq!(
        ambiguous_import["sections"]["transactionTemplates"]["created"],
        1
    );
    assert_eq!(
        ambiguous_import["sections"]["scheduledTransactions"]["skipped"],
        1
    );
    assert_template_row(&pool, user_id, 1, "泛型金额模板", 0, 0, false).await?;
    let warnings = ambiguous_import["warnings"]
        .as_array()
        .expect("settings warnings");
    assert!(warnings.iter().any(|warning| warning
        .as_str()
        .unwrap_or_default()
        .contains("invalid sourceAmountCents")));

    let invalid_account_name = format!("坏金额账户-{unique}");
    let invalid_account_bundle = json!({
        "schemaVersion": 1,
        "sections": {
            "accounts": [{
                "externalRef": format!("account:invalid-cents:{unique}"),
                "name": invalid_account_name,
                "type": 1,
                "currency": "CNY",
                "balanceCents": "12.34",
                "initialBalanceCents": true
            }]
        }
    });
    let invalid_account_import =
        import_postgres_settings_bundle(&pool, &invalid_account_bundle, user_id, false).await?;
    assert_eq!(invalid_account_import["sections"]["accounts"]["skipped"], 1);
    let invalid_account_warnings = invalid_account_import["warnings"]
        .as_array()
        .expect("invalid account warnings");
    assert!(invalid_account_warnings.iter().any(|warning| warning
        .as_str()
        .unwrap_or_default()
        .contains("invalid balanceCents")));
    assert!(invalid_account_warnings.iter().any(|warning| warning
        .as_str()
        .unwrap_or_default()
        .contains("invalid initialBalanceCents")));
    let invalid_account_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM accounts WHERE user_id = $1 AND name = $2",
    )
    .bind(user_id)
    .bind(&invalid_account_name)
    .fetch_one(&pool)
    .await?;
    assert_eq!(invalid_account_count, 0);

    let name_only_rule = json!({
        "schemaVersion": 1,
        "sections": {
            "accountRecognitionRules": [{
                "name": "工资卡名称回退识别",
                "accountName": bank_name.clone(),
                "ruleExpression": format!("OR={{名称回退-{unique}}}"),
                "priority": 4,
                "regexEnabled": true,
                "enabled": true
            }]
        }
    });
    let name_only_import =
        import_postgres_settings_bundle(&pool, &name_only_rule, user_id, false).await?;
    assert_eq!(
        name_only_import["sections"]["accountRecognitionRules"]["created"],
        1
    );
    assert_account_rule_row(
        &pool,
        user_id,
        "工资卡名称回退识别",
        &bank_name,
        true,
        "OR={名称回退-",
        4,
    )
    .await?;

    // Reimport against the same account rule key stored as historical top-level JSON text.
    let account_rule_rows = sqlx::query(
        "UPDATE account_rules SET rule_expression = $1 WHERE user_id = $2 AND name = $3",
    )
    .bind(bundle["sections"]["accountRecognitionRules"][0]["ruleExpression"].clone())
    .bind(user_id)
    .bind("工资卡识别")
    .execute(&pool)
    .await?
    .rows_affected();
    assert_eq!(account_rule_rows, 1);

    let updated_bundle = settings_bundle_payload(unique, 1999, 300000, true);
    let updated = import_postgres_settings_bundle(&pool, &updated_bundle, user_id, false).await?;
    assert_eq!(updated["sections"]["transactionTemplates"]["updated"], 1);
    assert_eq!(updated["sections"]["scheduledTransactions"]["updated"], 1);
    assert_eq!(
        updated["sections"]["accountRecognitionRules"],
        json!({"created": 0, "updated": 1, "skipped": 0})
    );
    assert_no_unsupported_template_warning(&updated);
    assert_deprecated_scope_warning(&updated);

    assert_template_row(&pool, user_id, 1, "午餐模板", 1999, 0, true).await?;
    assert_template_row(&pool, user_id, 2, "房租计划", 300000, 300000, true).await?;
    assert_account_balance_cents(&pool, user_id, &cash_name, 1234).await?;
    assert_account_rule_row(
        &pool,
        user_id,
        "工资卡识别",
        &bank_name,
        false,
        "OR={工资卡-",
        3,
    )
    .await?;

    // Restore historical pure OR chains using the independently stored regex flag.
    let historical_chain = "(OR={fixture-alpha})|(OR={fixture-beta})";
    let canonical_chain = "OR={fixture-alpha,fixture-beta}";
    for (name, stored_regex, regex_enabled, imported_expression, expected_expression) in [
        (
            "fixture literal chain",
            false,
            false,
            canonical_chain,
            canonical_chain,
        ),
        (
            "fixture regex chain",
            true,
            true,
            historical_chain,
            historical_chain,
        ),
        (
            "fixture cross-flag chain",
            false,
            true,
            historical_chain,
            historical_chain,
        ),
    ] {
        let (rule_id, account_id): (i64, i64) = sqlx::query_as(
            r#"
            INSERT INTO account_rules (user_id, account_id, name, rule_expression, regex_enabled)
            SELECT user_id, id, $1, $2, $3 FROM accounts WHERE user_id = $4 AND name = $5
            RETURNING id, account_id
            "#,
        )
        .bind(name)
        .bind(json!({"expression": historical_chain, "regex_enabled": !stored_regex}))
        .bind(stored_regex)
        .bind(user_id)
        .bind(&bank_name)
        .fetch_one(&pool)
        .await?;
        let count_before: i64 =
            sqlx::query_scalar("SELECT COUNT(*)::BIGINT FROM account_rules WHERE user_id = $1")
                .bind(user_id)
                .fetch_one(&pool)
                .await?;
        let chain_bundle = json!({
            "schemaVersion": 1,
            "sections": {"accountRecognitionRules": [{
                "name": name,
                "accountName": bank_name,
                "ruleExpression": imported_expression,
                "regexEnabled": regex_enabled
            }]}
        });
        let restored =
            import_postgres_settings_bundle(&pool, &chain_bundle, user_id, false).await?;
        assert_eq!(
            restored["sections"]["accountRecognitionRules"],
            json!({"created": 0, "updated": 1, "skipped": 0}),
            "{name}"
        );
        let count_after: i64 =
            sqlx::query_scalar("SELECT COUNT(*)::BIGINT FROM account_rules WHERE user_id = $1")
                .bind(user_id)
                .fetch_one(&pool)
                .await?;
        assert_eq!(count_after, count_before);
        let stored: (i64, i64, Value, bool) = sqlx::query_as(
            r#"
            SELECT id, account_id, rule_expression, regex_enabled
            FROM account_rules WHERE user_id = $1 AND name = $2
            "#,
        )
        .bind(user_id)
        .bind(name)
        .fetch_one(&pool)
        .await?;
        assert_eq!(
            stored,
            (
                rule_id,
                account_id,
                json!({"expression": expected_expression, "regex_enabled": regex_enabled}),
                regex_enabled,
            )
        );
    }

    // Exact canonical keys win over aliases; a normalized alias must not remain
    // an exact raw key for a subsequent item in the same import.
    for (name, seed_rows, incoming, created) in [
        (
            "fixture exact collision",
            vec![(canonical_chain, true), (historical_chain, false)],
            vec![(canonical_chain, false)],
            0,
        ),
        (
            "fixture ordered chain",
            vec![(historical_chain, false)],
            vec![(canonical_chain, false), (historical_chain, true)],
            1,
        ),
    ] {
        let mut ids = Vec::new();
        for (expression, regex_enabled) in seed_rows {
            let id: i64 = sqlx::query_scalar(
                r#"
                INSERT INTO account_rules (user_id, account_id, name, rule_expression, regex_enabled)
                SELECT user_id, id, $1, $2, $3 FROM accounts WHERE user_id = $4 AND name = $5
                RETURNING id
                "#,
            )
            .bind(name)
            .bind(json!({"expression": expression, "regex_enabled": regex_enabled}))
            .bind(regex_enabled)
            .bind(user_id)
            .bind(&bank_name)
            .fetch_one(&pool)
            .await?;
            ids.push(id);
        }
        let count_before: i64 =
            sqlx::query_scalar("SELECT COUNT(*)::BIGINT FROM account_rules WHERE user_id = $1")
                .bind(user_id)
                .fetch_one(&pool)
                .await?;
        let items: Vec<Value> = incoming
            .into_iter()
            .map(|(expression, regex_enabled)| {
                json!({
                    "name": name,
                    "accountName": bank_name,
                    "ruleExpression": expression,
                    "regexEnabled": regex_enabled
                })
            })
            .collect();
        let chain_bundle = json!({
            "schemaVersion": 1,
            "sections": {"accountRecognitionRules": items}
        });
        let restored =
            import_postgres_settings_bundle(&pool, &chain_bundle, user_id, false).await?;
        assert_eq!(
            restored["sections"]["accountRecognitionRules"],
            json!({"created": created, "updated": 1, "skipped": 0}),
            "{name}"
        );
        let count_after: i64 =
            sqlx::query_scalar("SELECT COUNT(*)::BIGINT FROM account_rules WHERE user_id = $1")
                .bind(user_id)
                .fetch_one(&pool)
                .await?;
        assert_eq!(count_after, count_before + created);
        let stored: Vec<(i64, Value, bool)> = sqlx::query_as(
            r#"
            SELECT id, rule_expression, regex_enabled
            FROM account_rules WHERE user_id = $1 AND name = $2 ORDER BY id
            "#,
        )
        .bind(user_id)
        .bind(name)
        .fetch_all(&pool)
        .await?;
        assert_eq!(stored.len(), 2);
        assert_eq!(
            stored[0],
            (
                ids[0],
                json!({"expression": canonical_chain, "regex_enabled": false}),
                false,
            )
        );
        if created == 0 {
            assert_eq!(stored[1].0, ids[1]);
        } else {
            assert_ne!(stored[1].0, ids[0]);
        }
        let regex_enabled = created == 1;
        assert_eq!(
            stored[1].1,
            json!({"expression": historical_chain, "regex_enabled": regex_enabled})
        );
        assert_eq!(stored[1].2, regex_enabled);
    }

    // Seed one category rule, then exercise two historical storage shapes.
    let name = "午餐识别";
    let expression = "OR={午餐}";
    let (rule_id, category_id): (i64, i64) = sqlx::query_as(
        r#"
        INSERT INTO category_rules (user_id, category_id, name)
        SELECT user_id, id, $1 FROM categories WHERE user_id = $2 AND path = $3
        RETURNING id, category_id
        "#,
    )
    .bind(name)
    .bind(user_id)
    .bind(format!("餐饮-{unique}/午餐"))
    .fetch_one(&pool)
    .await?;
    let category_rule_bundle = json!({
        "schemaVersion": 1,
        "sections": {"categoryRecognitionRules": [{
            "name": name,
            "categoryId": category_id,
            "ruleExpression": expression
        }]}
    });

    for (stored_expression, created, updated) in [
        (json!({"rule_expression": expression}), 0, 1),
        // Null primary masks the alias, and settings does not expand contains_any.
        (
            json!({
                "expression": null,
                "rule_expression": expression,
                "operator": "contains_any",
                "values": ["午餐"]
            }),
            1,
            0,
        ),
    ] {
        sqlx::query(
            "UPDATE category_rules SET rule_expression = $1 WHERE user_id = $2 AND id = $3",
        )
        .bind(&stored_expression)
        .bind(user_id)
        .bind(rule_id)
        .execute(&pool)
        .await?;
        let imported =
            import_postgres_settings_bundle(&pool, &category_rule_bundle, user_id, false).await?;
        assert_eq!(
            imported["sections"]["categoryRecognitionRules"],
            json!({"created": created, "updated": updated, "skipped": 0}),
            "stored rule expression: {stored_expression}"
        );
    }

    pool.close().await;
    admin_pool
        .execute(format!(r#"DROP DATABASE IF EXISTS "{}" WITH (FORCE)"#, test_db).as_str())
        .await?;

    Ok(())
}

async fn assert_account_balance_cents(
    pool: &bill_analyser_db::PostgresPool,
    user_id: i64,
    name: &str,
    expected_balance_cents: i64,
) -> Result<(), Box<dyn Error>> {
    let balance_cents: i64 = sqlx::query_scalar(
        r#"
        SELECT balance_cents::BIGINT
        FROM accounts
        WHERE user_id = $1 AND name = $2
        "#,
    )
    .bind(user_id)
    .bind(name)
    .fetch_one(pool)
    .await?;
    assert_eq!(balance_cents, expected_balance_cents);
    Ok(())
}

fn settings_bundle_payload(
    unique: i64,
    template_amount: i64,
    scheduled_amount: i64,
    hidden: bool,
) -> Value {
    json!({
        "schemaVersion": 1,
        "sections": {
            "accounts": [
                {
                    "externalRef": format!("account:cash:{unique}"),
                    "name": format!("现金-{unique}"),
                    "type": 1,
                    "currency": "CNY",
                    "balanceCents": 1234
                },
                {
                    "externalRef": format!("account:bank:{unique}"),
                    "name": format!("工资卡-{unique}"),
                    "type": 1,
                    "currency": "CNY",
                    "balanceCents": 0
                }
            ],
            "transactionCategories": [{
                "externalRef": format!("category:lunch:{unique}"),
                "type": 3,
                "mainCategory": format!("餐饮-{unique}"),
                "subCategory": "午餐"
            }],
            "transactionTags": [{
                "externalRef": format!("tag:project:{unique}"),
                "name": format!("项目-{unique}")
            }],
            "transactionTemplates": [{
                "name": "午餐模板",
                "type": 3,
                "categoryRef": format!("category:lunch:{unique}"),
                "sourceAccountRef": format!("account:cash:{unique}"),
                "sourceAmountCents": template_amount,
                "destinationAmountCents": 0,
                "hideAmount": false,
                "tagRefs": [format!("tag:project:{unique}")],
                "comment": "工作日午餐",
                "displayOrder": 4,
                "hidden": hidden
            }],
            "scheduledTransactions": [{
                "name": "房租计划",
                "type": 4,
                "categoryRef": format!("category:lunch:{unique}"),
                "sourceAccountRef": format!("account:cash:{unique}"),
                "destinationAccountRef": format!("account:bank:{unique}"),
                "sourceAmountCents": scheduled_amount,
                "destinationAmountCents": scheduled_amount,
                "hideAmount": false,
                "tagRefs": [format!("tag:project:{unique}")],
                "scheduledFrequencyType": 3,
                "scheduledFrequency": "1",
                "scheduledStartDate": "2026-06-01",
                "enabled": true,
                "autoCreate": true,
                "displayOrder": 5,
                "hidden": hidden
            }],
            "accountRecognitionRules": [{
                "name": "工资卡识别",
                "accountRef": format!("account:bank:{unique}"),
                "ruleExpression": format!("OR={{工资卡-{unique}}}"),
                "priority": 3,
                "regexEnabled": false,
                "enabled": true,
                "accountRoleScope": "source",
                "transactionTypeScope": "expense",
                "fieldScope": ["payment_method"]
            }]
        }
    })
}

fn assert_no_unsupported_template_warning(result: &Value) {
    let warnings = result
        .get("warnings")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(warnings.iter().all(|warning| {
        !warning
            .as_str()
            .unwrap_or_default()
            .contains("not supported")
    }));
}

fn assert_deprecated_scope_warning(result: &Value) {
    let warnings = result
        .get("warnings")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(warnings.iter().any(|warning| {
        warning
            .as_str()
            .unwrap_or_default()
            .contains("Ignored deprecated account rule scope fields")
    }));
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

async fn assert_account_rule_row(
    pool: &bill_analyser_db::PostgresPool,
    user_id: i64,
    name: &str,
    expected_account_name: &str,
    regex_enabled: bool,
    expected_expression_prefix: &str,
    expected_priority: i32,
) -> Result<(), Box<dyn Error>> {
    let row = sqlx::query(
        r#"
        SELECT ar.name, ar.rule_expression, ar.regex_enabled, ar.enabled, ar.priority,
            accounts.name AS account_name
        FROM account_rules ar
        JOIN accounts ON accounts.id = ar.account_id AND accounts.user_id = ar.user_id
        WHERE ar.user_id = $1 AND ar.name = $2
        "#,
    )
    .bind(user_id)
    .bind(name)
    .fetch_one(pool)
    .await?;

    assert_eq!(row.try_get::<String, _>("name")?, name);
    assert_eq!(
        row.try_get::<String, _>("account_name")?,
        expected_account_name
    );
    assert!(row
        .try_get::<Value, _>("rule_expression")?
        .get("expression")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .starts_with(expected_expression_prefix));
    assert_eq!(row.try_get::<bool, _>("regex_enabled")?, regex_enabled);
    assert!(row.try_get::<bool, _>("enabled")?);
    assert_eq!(row.try_get::<i32, _>("priority")?, expected_priority);
    Ok(())
}

async fn assert_template_row(
    pool: &bill_analyser_db::PostgresPool,
    user_id: i64,
    template_type: i32,
    name: &str,
    source_amount_minor_units: i64,
    destination_amount_minor_units: i64,
    hidden: bool,
) -> Result<(), Box<dyn Error>> {
    let row = sqlx::query(
        r#"
        SELECT template_type, name, category_id, source_account_id, destination_account_id,
            source_amount_minor_units::BIGINT AS source_amount_minor_units,
            destination_amount_minor_units::BIGINT AS destination_amount_minor_units,
            tag_ids, scheduled_frequency_type, scheduled_frequency, scheduled_start_date,
            scheduled_next_date, enabled, auto_create, display_order, hidden
        FROM transaction_templates
        WHERE user_id = $1 AND template_type = $2 AND name = $3
        "#,
    )
    .bind(user_id)
    .bind(template_type)
    .bind(name)
    .fetch_one(pool)
    .await?;

    assert_eq!(row.try_get::<i32, _>("template_type")?, template_type);
    assert_eq!(
        row.try_get::<i64, _>("source_amount_minor_units")?,
        source_amount_minor_units
    );
    assert_eq!(
        row.try_get::<i64, _>("destination_amount_minor_units")?,
        destination_amount_minor_units
    );
    assert!(!row
        .try_get::<Option<String>, _>("category_id")?
        .unwrap_or_default()
        .is_empty());
    assert_ne!(
        row.try_get::<Option<String>, _>("source_account_id")?
            .unwrap_or_default(),
        "0"
    );
    assert!(row
        .try_get::<Value, _>("tag_ids")?
        .as_array()
        .is_some_and(|items| items.len() == 1));
    assert_eq!(row.try_get::<bool, _>("hidden")?, hidden);

    if template_type == 2 {
        assert_eq!(
            row.try_get::<Option<i32>, _>("scheduled_frequency_type")?,
            Some(3)
        );
        assert_eq!(
            row.try_get::<Option<String>, _>("scheduled_start_date")?
                .as_deref(),
            Some("2026-06-01")
        );
        assert_eq!(
            row.try_get::<Option<String>, _>("scheduled_next_date")?
                .as_deref(),
            Some("2026-06-01")
        );
        assert!(row.try_get::<bool, _>("enabled")?);
        assert!(row.try_get::<bool, _>("auto_create")?);
        assert_ne!(
            row.try_get::<Option<String>, _>("destination_account_id")?
                .unwrap_or_default(),
            "0"
        );
    } else {
        assert!(row
            .try_get::<Option<i32>, _>("scheduled_frequency_type")?
            .is_none());
    }

    Ok(())
}

#[path = "postgres_test_support.rs"]
mod postgres_test_support;

#[tokio::test]
async fn ordinary_category_and_settings_share_user_scoped_identity_and_version(
) -> Result<(), Box<dyn Error>> {
    use bill_analyser_db::taxonomy::postgres_reads::{
        create_postgres_category, repair_postgres_legacy_preset, update_postgres_category,
    };
    let db = postgres_test_support::isolated_postgres_database("category_writer_parity")
        .await?
        .ok_or("isolated PostgreSQL required for category writer parity")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('writer-ordinary') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let another_user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('writer-other') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let draft = json!({"main_category":"shared category","type":"3","priority":1});
    let id = create_postgres_category(&db.pool, &draft, user)
        .await?
        .expect("ordinary category should be created");
    let other = create_postgres_category(&db.pool, &draft, another_user)
        .await?
        .expect("other user's category should be created");
    let bundle = json!({"schemaVersion":1,"sections":{"transactionCategories":[{"mainCategory":"shared category","type":3,"priority":5,"hidden":false}]}});
    let imported = import_postgres_settings_bundle(&db.pool, &bundle, user, false).await?;
    assert_eq!(imported["sections"]["transactionCategories"]["updated"], 1);
    let rows: Vec<(i64, i32, i64)> = sqlx::query_as(
        "SELECT id,display_order,version FROM categories WHERE name='shared category' ORDER BY id",
    )
    .fetch_all(&db.pool)
    .await?;
    assert_eq!(rows, vec![(id, 5, 2), (other, 1, 1)]);
    assert!(!update_postgres_category(&db.pool, other, &json!({"priority":7}), user).await?);
    assert!(update_postgres_category(&db.pool, id, &json!({"priority":7}), user).await?);
    let edited: (i32, i64) =
        sqlx::query_as("SELECT display_order,version FROM categories WHERE id=$1 AND user_id=$2")
            .bind(id)
            .bind(user)
            .fetch_one(&db.pool)
            .await?;
    assert_eq!(edited, (7, 3));

    sqlx::query(r#"UPDATE categories SET metadata=metadata||'{"source":"register_preset"}'::jsonb WHERE id=$1 AND user_id=$2"#)
        .bind(id).bind(user).execute(&db.pool).await?;
    assert!(repair_postgres_legacy_preset(&db.pool, user, id, 3, true).await?);
    let hidden: (bool, String, i64) = sqlx::query_as(
        "SELECT is_active,metadata->>'preset_review_hidden',version FROM categories WHERE user_id=$1 AND id=$2",
    )
    .bind(user)
    .bind(id)
    .fetch_one(&db.pool)
    .await?;
    assert_eq!(hidden, (false, "true".into(), 4));
    assert!(repair_postgres_legacy_preset(&db.pool, user, id, 4, false).await?);
    let retry = import_postgres_settings_bundle(&db.pool, &bundle, user, false).await?;
    assert_eq!(retry["sections"]["transactionCategories"]["updated"], 1);
    let state: (bool, i32, i64) = sqlx::query_as(
        "SELECT is_active,display_order,version FROM categories WHERE user_id=$1 AND id=$2",
    )
    .bind(user)
    .bind(id)
    .fetch_one(&db.pool)
    .await?;
    assert_eq!(state, (true, 5, 6));
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn ordinary_and_settings_template_writes_preserve_distinct_enable_intents(
) -> Result<(), Box<dyn Error>> {
    use bill_analyser_db::taxonomy::postgres_reads::{
        create_postgres_template, update_postgres_template,
    };
    let db = postgres_test_support::isolated_postgres_database("template_writer_parity")
        .await?
        .ok_or("isolated PostgreSQL required for template writer parity")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('template-writer') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let another: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('template-other') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let original = json!({"templateType":2,"name":"commuting","type":3,"sourceAmountCents":1234,
        "scheduledFrequencyType":3,"scheduledFrequency":"1","scheduledStartDate":"2026-06-01","enabled":true});
    let id = create_postgres_template(&db.pool, &original, user).await?;
    let other = create_postgres_template(&db.pool, &original, another).await?;
    assert!(
        update_postgres_template(
            &db.pool,
            id,
            &json!({"enabled":false,"templateType":2}),
            user,
            Some(2)
        )
        .await?
    );
    assert!(
        !update_postgres_template(
            &db.pool,
            other,
            &json!({"comment":"wrong user"}),
            user,
            Some(2)
        )
        .await?
    );
    assert!(
        update_postgres_template(
            &db.pool,
            id,
            &json!({"comment":"single update"}),
            user,
            Some(2)
        )
        .await?
    );
    let before: (bool,i64,i64) = sqlx::query_as("SELECT enabled,source_amount_minor_units,version FROM transaction_templates WHERE user_id=$1 AND id=$2")
        .bind(user).bind(id).fetch_one(&db.pool).await?;
    assert_eq!(before, (false, 1234, 3));
    let bundle = json!({"schemaVersion":1,"sections":{"scheduledTransactions":[{"name":"commuting","type":3,
        "sourceAmountCents":5678,"scheduledFrequencyType":3,"scheduledFrequency":"1",
        "scheduledStartDate":"2026-06-01","enabled":true,"hidden":true}]}});
    let imported = import_postgres_settings_bundle(&db.pool, &bundle, user, false).await?;
    assert_eq!(imported["sections"]["scheduledTransactions"]["updated"], 1);
    let after: Vec<(i64,bool,i64,i64,bool)> = sqlx::query_as("SELECT id,enabled,source_amount_minor_units,version,hidden FROM transaction_templates ORDER BY id")
        .fetch_all(&db.pool).await?;
    assert_eq!(
        after,
        vec![(id, true, 5678, 4, true), (other, true, 1234, 1, false)]
    );
    db.cleanup().await?;
    Ok(())
}
