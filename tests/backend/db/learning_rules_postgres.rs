#[path = "postgres_test_support.rs"]
mod postgres_test_support;

use std::{env, error::Error};

use bill_analyser_db::{
    apply_preview_learning_decision, create_import_session, get_preview_bill_by_id,
    get_trusted_llm_memory_events, insert_preview_bill, load_import_stage2_context,
    load_import_stage2_learning_lifecycle_views, promote_import_preview_rows_to_learning,
    record_formal_bill_learning_feedback, replace_preview_selection_with_patches,
    review_preview_llm_recommendation,
    taxonomy::postgres_reads::{
        accept_postgres_learning_suggestion, count_postgres_learning_suggestions,
        list_postgres_learning_rules, list_postgres_learning_suggestions,
        mine_postgres_learning_suggestions, reject_postgres_learning_suggestion,
        update_postgres_learning_rule, PostgresLearningRuleUpdate,
    },
    DbError, FormalBillLearningInput, ImportPreviewDecision, ImportPreviewDraft,
    ImportPreviewLlmReviewRequest, ImportPreviewPatch, ImportPreviewPatchField,
    ImportPreviewPatchValue, ImportSessionDraft, PostgresPool,
};
use postgres_test_support::{isolated_postgres_database, IsolatedPostgres};
use serde_json::{json, Value};
use sqlx::Row;

async fn strict_isolated_postgres_database(
    prefix: &str,
) -> Result<IsolatedPostgres, Box<dyn Error>> {
    if env::var_os("BILL_ANALYSER_TEST_POSTGRES_URL").is_none() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "BILL_ANALYSER_TEST_POSTGRES_URL is required for PostgreSQL learning-rule tests",
        )
        .into());
    }
    isolated_postgres_database(prefix).await?.ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "BILL_ANALYSER_TEST_POSTGRES_URL is required for PostgreSQL learning-rule tests",
        )
        .into()
    })
}

async fn insert_user(pool: &PostgresPool, username: &str) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("INSERT INTO users (username) VALUES ($1) RETURNING id")
        .bind(username)
        .fetch_one(pool)
        .await
}

async fn insert_category(
    pool: &PostgresPool,
    user_id: i64,
    name: &str,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO categories (user_id, name, category_type) VALUES ($1, $2, 'expense') RETURNING id",
    )
    .bind(user_id)
    .bind(name)
    .fetch_one(pool)
    .await
}

#[allow(clippy::too_many_arguments)]
async fn insert_learning_rule(
    pool: &PostgresPool,
    user_id: i64,
    key: &str,
    recommendation_type: &str,
    status: &str,
    accepted_count: i32,
    auto_applied_count: i32,
    auto_apply_enabled: bool,
    metadata: Value,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        r#"
        INSERT INTO import_learning_lifecycle (
            user_id, recommendation_key, recommendation_type, status,
            accepted_count, auto_applied_count, auto_apply_enabled, metadata
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(key)
    .bind(recommendation_type)
    .bind(status)
    .bind(accepted_count)
    .bind(auto_applied_count)
    .bind(auto_apply_enabled)
    .bind(metadata)
    .fetch_one(pool)
    .await
}

#[tokio::test]
async fn learning_rule_owner_can_update_fields_disable_restore_and_clear_category(
) -> Result<(), Box<dyn Error>> {
    let database = strict_isolated_postgres_database("learning_rule_owner_update").await?;
    let pool = &database.pool;
    let user_id = insert_user(pool, "learning-rule-owner").await?;
    let category_id = insert_category(pool, user_id, "Learning category").await?;
    let rule_id = insert_learning_rule(
        pool,
        user_id,
        "merchant:old",
        "expense",
        "green",
        4,
        3,
        true,
        json!({
            "match_type": "composite",
            "match_value": "old-value",
            "match_features": {"merchant": "old"},
            "learned_type": "expense"
        }),
    )
    .await?;

    let disabled = update_postgres_learning_rule(
        pool,
        user_id,
        rule_id,
        &PostgresLearningRuleUpdate {
            match_value: Some("merchant:new".to_string()),
            match_features: Some(json!({"merchant": "new", "source": "wechat"})),
            learned_type: Some("transfer".to_string()),
            learned_category_id: Some(Some(category_id)),
            enabled: Some(false),
        },
    )
    .await?
    .expect("owner update should return the current projection");

    assert_eq!(disabled["id"], rule_id);
    assert_eq!(disabled["match_type"], "composite");
    assert_eq!(disabled["match_value"], "merchant:new");
    assert_eq!(disabled["learned_type"], "transfer");
    assert_eq!(disabled["learned_category_id"], category_id);
    assert_eq!(disabled["enabled"], false);
    assert_eq!(disabled["applied_count"], 0);
    assert_eq!(disabled["version"], 2);
    assert!(disabled["created_at"].as_str().is_some());
    assert!(disabled["updated_at"].as_str().is_some());

    let persisted = sqlx::query(
        r#"
        SELECT recommendation_type, status, auto_apply_enabled, metadata, version
        FROM import_learning_lifecycle
        WHERE id = $1
        "#,
    )
    .bind(rule_id)
    .fetch_one(pool)
    .await?;
    let persisted_metadata: Value = persisted.try_get("metadata")?;
    assert_eq!(
        persisted.try_get::<String, _>("recommendation_type")?,
        "transfer"
    );
    assert_eq!(persisted.try_get::<String, _>("status")?, "disabled");
    assert!(!persisted.try_get::<bool, _>("auto_apply_enabled")?);
    assert_eq!(persisted.try_get::<i64, _>("version")?, 2);
    assert_eq!(persisted_metadata["match_value"], "merchant:new");
    assert_eq!(persisted_metadata["match_features"]["source"], "wechat");
    assert_eq!(persisted_metadata["learned_category_id"], category_id);
    assert!(persisted_metadata.get("disabled_from_status").is_none());
    assert!(persisted_metadata
        .get("disabled_from_auto_apply_enabled")
        .is_none());

    let restored = update_postgres_learning_rule(
        pool,
        user_id,
        rule_id,
        &PostgresLearningRuleUpdate {
            learned_category_id: Some(None),
            enabled: Some(true),
            ..PostgresLearningRuleUpdate::default()
        },
    )
    .await?
    .expect("restoring a disabled rule should return its projection");
    assert_eq!(restored["learned_category_id"], Value::Null);
    assert_eq!(restored["enabled"], true);
    assert_eq!(restored["version"], 3);

    let restored_row = sqlx::query(
        "SELECT status, auto_apply_enabled, metadata FROM import_learning_lifecycle WHERE id = $1",
    )
    .bind(rule_id)
    .fetch_one(pool)
    .await?;
    let restored_metadata: Value = restored_row.try_get("metadata")?;
    assert_eq!(restored_row.try_get::<String, _>("status")?, "yellow");
    assert!(!restored_row.try_get::<bool, _>("auto_apply_enabled")?);
    assert_eq!(restored_metadata["learned_category_id"], Value::Null);
    assert!(restored_metadata.get("disabled_from_status").is_none());
    assert!(restored_metadata
        .get("disabled_from_auto_apply_enabled")
        .is_none());

    database.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn learning_edits_only_reset_evidence_when_conditions_or_targets_change(
) -> Result<(), Box<dyn Error>> {
    let database = strict_isolated_postgres_database("learning_edit_evidence").await?;
    let pool = &database.pool;
    let user = insert_user(pool, "learning-edit-owner").await?;
    let category = insert_category(pool, user, "Existing").await?;
    for key in ["condition", "category", "type", "disabled"] {
        let id = insert_learning_rule(
            pool,
            user,
            key,
            "expense",
            "green",
            3,
            2,
            true,
            json!({
                "match_type": "composite", "match_value":"p=abc|c=shop",
                "match_features":{"parser_id":"abc","counterparty":"shop"},
                "learned_type":"支出", "learned_category_id":category,
                "user_promoted":true, "existing_auto_apply_policy":true
            }),
        )
        .await?;
        sqlx::query(r#"INSERT INTO import_learning_samples(user_id,sample_key,source_payload)
            SELECT $1,$2::text || n,jsonb_build_object('recommendation_key',$2::text,
                'actor','user','action','accept','evidence_state','active') FROM generate_series(1,3) n"#)
            .bind(user).bind(key).execute(pool).await?;
        let active = || {
            sqlx::query_scalar::<_,i64>("SELECT COUNT(*) FROM import_learning_samples WHERE user_id=$1 AND source_payload->>'recommendation_key'=$2 AND source_payload->>'evidence_state'='active'").bind(user).bind(key).fetch_one(pool)
        };
        let row = || {
            sqlx::query_as::<_,(String,bool,Value)>("SELECT status,auto_apply_enabled,metadata FROM import_learning_lifecycle WHERE id=$1 AND recommendation_key=$2").bind(id).bind(key).fetch_one(pool)
        };
        let same = PostgresLearningRuleUpdate {
            match_value: Some("counterparty=SHOP|p=abc".into()),
            match_features: Some(json!({"counterparty":"shop", "parser_id":"abc"})),
            learned_type: Some("expense".into()),
            learned_category_id: Some(Some(category)),
            enabled: Some(true),
        };
        let unchanged = update_postgres_learning_rule(pool, user, id, &same)
            .await?
            .unwrap();
        assert_eq!(unchanged["applied_count"], 5);
        assert_eq!(active().await?, 3);
        assert!(row().await?.1);
        let toggle = |enabled| PostgresLearningRuleUpdate {
            enabled: Some(enabled),
            ..Default::default()
        };
        if key == "disabled" {
            update_postgres_learning_rule(pool, user, id, &toggle(false)).await?;
        }
        let mut change = PostgresLearningRuleUpdate::default();
        match key {
            "condition" => {
                change.match_value = Some("c=shop|m=card".into());
                change.match_features =
                    Some(json!({"counterparty":"shop", "payment_method":"card"}));
            }
            "type" => change.learned_type = Some("income".into()),
            _ => change.learned_category_id = Some(None),
        }
        let edited = update_postgres_learning_rule(pool, user, id, &change)
            .await?
            .unwrap();
        assert_eq!(edited["applied_count"], 0);
        assert_eq!(active().await?, 0);
        let (status, auto, meta) = row().await?;
        assert_eq!(
            status,
            if key == "disabled" {
                "disabled"
            } else {
                "yellow"
            }
        );
        assert!(!auto);
        for flag in [
            "user_promoted",
            "existing_auto_apply_policy",
            "disabled_from_auto_apply_enabled",
            "disabled_from_status",
        ] {
            assert!(meta.get(flag).is_none(), "{meta}");
        }
        if key == "condition" {
            assert!(meta.get("parser_id").is_none());
            assert_eq!(meta["composite_hash"], "c=shop|m=card");
        }
        update_postgres_learning_rule(pool, user, id, &toggle(false)).await?;
        update_postgres_learning_rule(pool, user, id, &toggle(true)).await?;
        let (status, auto, _) = row().await?;
        assert_eq!(status, "yellow");
        assert!(!auto);
    }
    database.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn s04_review_regressions_accept_persistence_promote_isolation_and_cross_user_scope(
) -> Result<(), Box<dyn Error>> {
    let database = strict_isolated_postgres_database("s04_review_regressions").await?;
    let pool = &database.pool;
    let user_id = insert_user(pool, "s04-rev-owner").await?;
    let other_user_id = insert_user(pool, "s04-rev-other").await?;
    let canonical_user = bill_analyser_core::UserId::new(user_id as u64).expect("positive user");
    let cat_coffee = insert_category(pool, user_id, "Coffee").await?;
    let cat_meal = insert_category(pool, user_id, "Meal").await?;
    let cat_snack = insert_category(pool, user_id, "Snack").await?;
    let src_acct: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (user_id, name, account_type) VALUES ($1, 'Card', 'asset') RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    let bill_id: i64 = sqlx::query_scalar(
        "INSERT INTO bills (user_id, occurred_at, direction, transaction_type, amount_cents, merchant, description, payment_method, category_id, account_id, source_account_id) VALUES ($1, now(), 'expense', 'expense', 3200, '星巴克', '美式', '支付宝', $2, $3, $3) RETURNING id",
    )
    .bind(user_id)
    .bind(cat_coffee)
    .bind(src_acct)
    .fetch_one(pool)
    .await?;

    // P2-1: English 'expense' formal bill feedback normalizes to '支出'.
    assert!(
        record_formal_bill_learning_feedback(
            pool,
            &FormalBillLearningInput {
                user_id,
                bill_id,
                transaction_date: "2026-04-01 09:00:00".to_string(),
                amount_cents: 3200,
                transaction_type: "expense".to_string(),
                parser_id: "alipay".to_string(),
                counterparty: "星巴克".to_string(),
                description: "美式".to_string(),
                payment_method: "支付宝".to_string(),
                category_id: Some(cat_coffee),
                source_account_id: Some(src_acct),
                destination_account_id: None,
            },
        )
        .await?
    );
    let mined = mine_postgres_learning_suggestions(pool, user_id).await?;
    assert_eq!(mined["created"], 1);
    assert_eq!(mined["skipped_existing"], 0);
    let pending = list_postgres_learning_suggestions(pool, user_id, Some("pending"), 20, 0).await?;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0]["suggested_type"], "支出");
    let sugg_id = pending[0]["id"].as_i64().unwrap();

    // P2-13: Cross-user isolation on suggestions list/accept/reject.
    assert!(
        list_postgres_learning_suggestions(pool, other_user_id, None, 20, 0)
            .await?
            .is_empty()
    );
    assert!(
        accept_postgres_learning_suggestion(pool, other_user_id, sugg_id)
            .await?
            .is_none()
    );
    assert!(!reject_postgres_learning_suggestion(pool, other_user_id, sugg_id).await?);

    // P1-1: Accept suggestion sets user_promoted=true so subsequent feedback does NOT demote rule back to yellow.
    let accepted = accept_postgres_learning_suggestion(pool, user_id, sugg_id)
        .await?
        .expect("accepts pending suggestion");
    let rule_id = accepted["ruleId"].as_i64().unwrap();
    // P2-3: Re-accepting or rejecting an already accepted suggestion is rejected (returns None/false).
    assert!(accept_postgres_learning_suggestion(pool, user_id, sugg_id)
        .await?
        .is_none());
    assert!(!reject_postgres_learning_suggestion(pool, user_id, sugg_id).await?);
    // Trigger another trusted feedback on the same key (only 1-2 active samples total, < 3).
    assert!(
        record_formal_bill_learning_feedback(
            pool,
            &FormalBillLearningInput {
                user_id,
                bill_id,
                transaction_date: "2026-04-02 09:00:00".to_string(),
                amount_cents: 3200,
                transaction_type: "expense".to_string(),
                parser_id: "alipay".to_string(),
                counterparty: "星巴克".to_string(),
                description: "美式".to_string(),
                payment_method: "支付宝".to_string(),
                category_id: Some(cat_coffee),
                source_account_id: Some(src_acct),
                destination_account_id: None,
            },
        )
        .await?
    );
    let rule_after_feedback = sqlx::query(
        "SELECT status, auto_apply_enabled FROM import_learning_lifecycle WHERE id = $1",
    )
    .bind(rule_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(rule_after_feedback.try_get::<String, _>("status")?, "green");
    assert!(rule_after_feedback.try_get::<bool, _>("auto_apply_enabled")?);
    // Disabling clears user_promoted; re-enabling with <3 active samples drops to yellow.
    update_postgres_learning_rule(
        pool,
        user_id,
        rule_id,
        &PostgresLearningRuleUpdate {
            enabled: Some(false),
            ..Default::default()
        },
    )
    .await?;
    update_postgres_learning_rule(
        pool,
        user_id,
        rule_id,
        &PostgresLearningRuleUpdate {
            enabled: Some(true),
            ..Default::default()
        },
    )
    .await?;
    let rule_after_toggle = sqlx::query(
        "SELECT status, auto_apply_enabled FROM import_learning_lifecycle WHERE id = $1",
    )
    .bind(rule_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(rule_after_toggle.try_get::<String, _>("status")?, "yellow");
    assert!(!rule_after_toggle.try_get::<bool, _>("auto_apply_enabled")?);

    // P1-3: Promoting a preview row whose pending learning suggestion targets another category does NOT overwrite that rule.
    let rule_r_id = insert_learning_rule(
        pool,
        user_id,
        "rk-rule-r-protected",
        "支出",
        "yellow",
        1,
        0,
        false,
        json!({
            "evidence_managed": true,
            "match_type": "composite",
            "learned_category_id": cat_meal
        }),
    )
    .await?;
    let sess = "s04-rev-promote-sess";
    create_import_session(
        pool,
        &ImportSessionDraft {
            session_id: sess.to_string(),
            user_id: canonical_user,
            file_count: 1,
        },
    )?;
    let mismatch_preview = insert_preview_bill(
        pool,
        sess,
        canonical_user,
        &ImportPreviewDraft {
            preview_date: "2026-04-05 12:00:00".to_string(),
            preview_type: "支出".to_string(),
            preview_amount_cents: 4500,
            preview_counterparty: "汉堡王".to_string(),
            preview_description: "套餐".to_string(),
            preview_payment_method: "微信支付".to_string(),
            preview_parser_id: "wechat".to_string(),
            category_id: Some(cat_coffee),
            preview_matching_feedback: json!({
                "learning": {
                    "review_status": "pending",
                    "recommendation_key": "rk-rule-r-protected"
                }
            }),
            ..Default::default()
        },
    )?;
    let prom =
        promote_import_preview_rows_to_learning(pool, user_id, sess, &[mismatch_preview]).await?;
    assert_eq!(prom.saved_samples, 1);
    let rule_r_meta: Value =
        sqlx::query_scalar("SELECT metadata FROM import_learning_lifecycle WHERE id = $1")
            .bind(rule_r_id)
            .fetch_one(pool)
            .await?;
    assert_eq!(rule_r_meta["learned_category_id"], cat_meal);

    // P2-10: Rejecting auto_applied preview does NOT clobber a field manually edited after auto-apply.
    let partial_revert_preview = insert_preview_bill(
        pool,
        sess,
        canonical_user,
        &ImportPreviewDraft {
            preview_date: "2026-04-06 12:00:00".to_string(),
            preview_type: "支出".to_string(),
            preview_amount_cents: 1800,
            preview_counterparty: "便利店".to_string(),
            preview_description: "零食".to_string(),
            preview_payment_method: "支付宝".to_string(),
            preview_parser_id: "alipay".to_string(),
            category_id: Some(cat_snack),
            preview_source_account_id: Some(src_acct),
            preview_matching_feedback: json!({
                "learning": {
                    "review_status": "auto_applied",
                    "recommendation_key": "rk-partial-revert",
                    "applied_preview": {
                        "preview_type": "支出",
                        "category_id": cat_coffee,
                        "preview_source_account_id": src_acct
                    },
                    "previous_preview": {
                        "preview_type": "支出",
                        "category_id": cat_meal,
                        "preview_source_account_id": null
                    }
                }
            }),
            ..Default::default()
        },
    )?;
    let dec = apply_preview_learning_decision(
        pool,
        sess,
        partial_revert_preview,
        canonical_user,
        ImportPreviewDecision::Reject,
        None,
        None,
    )?;
    let after_partial = dec.preview.expect("reverted row");
    assert_eq!(after_partial.category_id, Some(cat_snack));
    assert_eq!(after_partial.preview_source_account_id, None);

    database.cleanup().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn s04_learning_closed_loop_suggestions_promote_bill_edit_revert_and_suppression(
) -> Result<(), Box<dyn Error>> {
    let database = strict_isolated_postgres_database("s04_learning_closed_loop").await?;
    let pool = &database.pool;
    let user_id = insert_user(pool, "s04-owner").await?;
    let canonical_user = bill_analyser_core::UserId::new(user_id as u64).expect("positive user");
    let coffee_cat = insert_category(pool, user_id, "Coffee").await?;
    let meal_cat = insert_category(pool, user_id, "Meal").await?;
    let src_acct: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (user_id, name, account_type) VALUES ($1, 'CMB Card', 'asset') RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    let dst_acct: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (user_id, name, account_type) VALUES ($1, 'Savings', 'asset') RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;

    // 1) Rule edit recomputes composite_hash & parser_id, and list resolves category/account names.
    let edit_rule_id = insert_learning_rule(
        pool,
        user_id,
        "rk-edit-hash",
        "expense",
        "green",
        3,
        1,
        true,
        json!({
            "evidence_managed": true,
            "match_type": "composite",
            "match_value": "p=alipay|c=old",
            "composite_hash": "p=alipay|c=old",
            "parser_id": "alipay",
            "match_features": {"parser_id": "alipay", "counterparty": "old"},
            "learned_type": "支出",
            "learned_category_id": coffee_cat,
            "learned_source_account_id": src_acct,
            "learned_destination_account_id": dst_acct
        }),
    )
    .await?;
    let listed = list_postgres_learning_rules(pool, user_id, Some(true), 20, 0).await?;
    assert_eq!(listed[0]["learned_category_name"], "Coffee");
    assert_eq!(listed[0]["learned_source_account_name"], "CMB Card");
    assert_eq!(listed[0]["learned_destination_account_name"], "Savings");

    update_postgres_learning_rule(
        pool,
        user_id,
        edit_rule_id,
        &PostgresLearningRuleUpdate {
            match_value: Some("p=wechat|c=starbucks".to_string()),
            match_features: Some(json!({"parser_id": "wechat", "counterparty": "Starbucks"})),
            enabled: Some(false),
            ..Default::default()
        },
    )
    .await?;
    // Insert an active suppression and verify re-enabling an evidence_managed rule with 0 active samples restores yellow, not green.
    sqlx::query(
        "INSERT INTO import_learning_suppressions (user_id, recommendation_key, suppression_reason) VALUES ($1, 'rk-edit-hash', 'manual')",
    )
    .bind(user_id)
    .execute(pool)
    .await?;
    update_postgres_learning_rule(
        pool,
        user_id,
        edit_rule_id,
        &PostgresLearningRuleUpdate {
            enabled: Some(true),
            ..Default::default()
        },
    )
    .await?;
    let edited_row = sqlx::query(
        "SELECT status, auto_apply_enabled, metadata FROM import_learning_lifecycle WHERE id = $1",
    )
    .bind(edit_rule_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(edited_row.try_get::<String, _>("status")?, "yellow");
    assert!(!edited_row.try_get::<bool, _>("auto_apply_enabled")?);
    let edited_meta: Value = edited_row.try_get("metadata")?;
    assert_eq!(edited_meta["composite_hash"], "c=starbucks|p=wechat");
    assert_eq!(edited_meta["parser_id"], "wechat");

    // 2) Stage 2 context loads yellow rules, filters active suppressions, and lifecycle batch reports deleted-rule suppressions.
    sqlx::query(
        "INSERT INTO import_learning_suppressions (user_id, recommendation_key, suppression_reason) VALUES ($1, 'rk-deleted-suppressed', 'rule_deleted')",
    )
    .bind(user_id)
    .execute(pool)
    .await?;
    let stage2_ctx = load_import_stage2_context(pool, canonical_user).await?;
    assert!(stage2_ctx
        .learning_rules
        .iter()
        .any(|r| r.recommendation_key == "rk-edit-hash"));
    let views = load_import_stage2_learning_lifecycle_views(
        pool,
        canonical_user,
        &[
            "rk-edit-hash".to_string(),
            "rk-deleted-suppressed".to_string(),
        ],
    )
    .await?;
    assert_eq!(views.len(), 2);
    assert!(views
        .iter()
        .any(|v| v.recommendation_key == "rk-deleted-suppressed" && v.suppressed));

    // 3) Formal bill edit & preview promote create active samples, lifecycle rules, and outbox events.
    let bill_id: i64 = sqlx::query_scalar(
        "INSERT INTO bills (user_id, occurred_at, direction, transaction_type, amount_cents, merchant, description, payment_method, category_id, account_id, source_account_id) VALUES ($1, now(), 'expense', 'expense', 3500, '星巴克', '拿铁', '支付宝', $2, $3, $3) RETURNING id",
    )
    .bind(user_id)
    .bind(coffee_cat)
    .bind(src_acct)
    .fetch_one(pool)
    .await?;
    let recorded = record_formal_bill_learning_feedback(
        pool,
        &FormalBillLearningInput {
            user_id,
            bill_id,
            transaction_date: "2026-02-01 09:30:00".to_string(),
            amount_cents: 3500,
            transaction_type: "支出".to_string(),
            parser_id: "alipay".to_string(),
            counterparty: "星巴克".to_string(),
            description: "拿铁".to_string(),
            payment_method: "支付宝".to_string(),
            category_id: Some(coffee_cat),
            source_account_id: Some(src_acct),
            destination_account_id: None,
        },
    )
    .await?;
    assert!(recorded);
    assert!(
        !record_formal_bill_learning_feedback(
            pool,
            &FormalBillLearningInput {
                user_id,
                bill_id,
                transaction_date: "2026-02-01".to_string(),
                amount_cents: 100,
                transaction_type: "支出".to_string(),
                parser_id: String::new(),
                counterparty: String::new(),
                description: "solo".to_string(),
                payment_method: String::new(),
                category_id: Some(coffee_cat),
                source_account_id: None,
                destination_account_id: None,
            },
        )
        .await?
    );

    // 4) Mine -> list -> accept -> reject PostgreSQL learning suggestions.
    let mined = mine_postgres_learning_suggestions(pool, user_id).await?;
    assert!(mined["created"].as_i64().unwrap_or(0) >= 1);
    assert!(count_postgres_learning_suggestions(pool, user_id, Some("pending")).await? >= 1);
    let pending_items =
        list_postgres_learning_suggestions(pool, user_id, Some("pending"), 20, 0).await?;
    let first_sugg_id = pending_items[0]["id"].as_i64().expect("suggestion id");
    // Second mine updates pending suggestion cleanly.
    let remined = mine_postgres_learning_suggestions(pool, user_id).await?;
    assert!(remined["updated"].as_i64().unwrap_or(0) >= 1);
    let accepted = accept_postgres_learning_suggestion(pool, user_id, first_sugg_id)
        .await?
        .expect("suggestion accepts");
    assert_eq!(accepted["status"], "accepted");
    assert!(accepted["ruleId"].as_i64().unwrap_or(0) > 0);
    assert!(accept_postgres_learning_suggestion(pool, user_id, i64::MAX)
        .await?
        .is_none());

    // Create a second sample and mine -> reject it.
    record_formal_bill_learning_feedback(
        pool,
        &FormalBillLearningInput {
            user_id,
            bill_id,
            transaction_date: "2026-02-02 12:00:00".to_string(),
            amount_cents: 4200,
            transaction_type: "支出".to_string(),
            parser_id: "wechat".to_string(),
            counterparty: "瑞幸咖啡".to_string(),
            description: "生椰拿铁".to_string(),
            payment_method: "微信支付".to_string(),
            category_id: Some(meal_cat),
            source_account_id: None,
            destination_account_id: None,
        },
    )
    .await?;
    mine_postgres_learning_suggestions(pool, user_id).await?;
    let pending_after =
        list_postgres_learning_suggestions(pool, user_id, Some("pending"), 20, 0).await?;
    let reject_id = pending_after[0]["id"]
        .as_i64()
        .expect("reject suggestion id");
    assert!(reject_postgres_learning_suggestion(pool, user_id, reject_id).await?);
    assert!(!reject_postgres_learning_suggestion(pool, user_id, i64::MAX).await?);

    // 5) Preview promote + auto_applied learning reject revert + timestamped LLM source_key invalidation.
    let session_key = "s04-session-promote";
    create_import_session(
        pool,
        &ImportSessionDraft {
            session_id: session_key.to_string(),
            user_id: canonical_user,
            file_count: 1,
        },
    )?;
    let preview_id = insert_preview_bill(
        pool,
        session_key,
        canonical_user,
        &ImportPreviewDraft {
            preview_date: "2026/02/03 14:25:00".to_string(),
            preview_type: "支出".to_string(),
            preview_amount_cents: 2800,
            preview_counterparty: "麦当劳".to_string(),
            preview_description: "午餐套餐".to_string(),
            preview_payment_method: "支付宝".to_string(),
            preview_parser_id: "alipay".to_string(),
            category_id: Some(coffee_cat),
            preview_main_category: "餐饮".to_string(),
            preview_sub_category: "Coffee".to_string(),
            preview_source_account_id: Some(src_acct),
            preview_matching_feedback: json!({
                "learning": {
                    "review_status": "auto_applied",
                    "recommendation_key": "rk-auto-revert",
                    "previous_preview": {
                        "preview_type": "支出",
                        "category_id": meal_cat,
                        "preview_main_category": "餐饮",
                        "preview_sub_category": "Meal",
                        "preview_source_account_id": null,
                        "preview_destination_account_id": null
                    }
                },
                "llm": {
                    "review_status": "pending",
                    "suggested_main_category": "餐饮",
                    "suggested_sub_category": "Coffee"
                }
            }),
            ..Default::default()
        },
    )?;
    let promoted =
        promote_import_preview_rows_to_learning(pool, user_id, session_key, &[preview_id]).await?;
    assert_eq!(promoted.saved_samples, 1);
    assert_eq!(promoted.rules_total, 1);

    // Rejecting auto_applied learning rule reverts preview_row to previous_preview.
    let rejected_dec = apply_preview_learning_decision(
        pool,
        session_key,
        preview_id,
        canonical_user,
        ImportPreviewDecision::Reject,
        None,
        None,
    )?;
    let reverted = rejected_dec.preview.expect("reverted preview");
    assert_eq!(reverted.category_id, Some(meal_cat));
    assert_eq!(reverted.preview_source_account_id, None);

    // LLM review with timestamped date normalizes source_key so manual edit invalidates llm_memory_events.
    let llm_rev = review_preview_llm_recommendation(
        pool,
        &ImportPreviewLlmReviewRequest {
            session_id: session_key,
            preview_id,
            user_id: canonical_user,
            decision: ImportPreviewDecision::Accept,
            suggestion: None,
            user_correction_category: None,
            user_correction_account: None,
            expected_state: None,
        },
    )?;
    assert!(llm_rev.event_id.is_some());
    let current_row = get_preview_bill_by_id(pool, preview_id, canonical_user)?.expect("row");
    let edit_patch = ImportPreviewPatch::new(preview_id)
        .with_expected_row_version(current_row.version)
        .with_change(
            ImportPreviewPatchField::CategoryId,
            ImportPreviewPatchValue::Integer(coffee_cat),
        )
        .with_change(
            ImportPreviewPatchField::ManualAnnotation,
            ImportPreviewPatchValue::Bool(true),
        );
    replace_preview_selection_with_patches(pool, session_key, canonical_user, &[edit_patch])?;
    let trusted_after_edit = get_trusted_llm_memory_events(pool, canonical_user, 20)?;
    assert_eq!(trusted_after_edit.len(), 1);
    assert_eq!(
        trusted_after_edit[0].metadata.as_ref().unwrap()["producer"],
        "manual_edit"
    );

    database.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn learning_rule_update_is_user_scoped_and_rejects_invalid_references(
) -> Result<(), Box<dyn Error>> {
    let database = strict_isolated_postgres_database("learning_rule_scope_errors").await?;
    let pool = &database.pool;
    let owner_id = insert_user(pool, "learning-rule-scope-owner").await?;
    let other_user_id = insert_user(pool, "learning-rule-scope-other").await?;
    let other_category_id = insert_category(pool, other_user_id, "Other category").await?;
    let rule_id = insert_learning_rule(
        pool,
        owner_id,
        "merchant:scoped",
        "expense",
        "yellow",
        0,
        0,
        false,
        json!({"match_type": "composite", "match_value": "original"}),
    )
    .await?;

    let cross_user = update_postgres_learning_rule(
        pool,
        other_user_id,
        rule_id,
        &PostgresLearningRuleUpdate {
            learned_type: Some("income".to_string()),
            ..PostgresLearningRuleUpdate::default()
        },
    )
    .await?;
    assert!(cross_user.is_none());

    let missing = update_postgres_learning_rule(
        pool,
        owner_id,
        i64::MAX,
        &PostgresLearningRuleUpdate::default(),
    )
    .await?;
    assert!(missing.is_none());

    let invalid_category = update_postgres_learning_rule(
        pool,
        owner_id,
        rule_id,
        &PostgresLearningRuleUpdate {
            learned_category_id: Some(Some(other_category_id)),
            ..PostgresLearningRuleUpdate::default()
        },
    )
    .await
    .expect_err("another user's category must be rejected");
    assert!(matches!(
        invalid_category,
        DbError::InvalidOperation(message) if message == "invalid_learned_category_id"
    ));

    let invalid_composite = update_postgres_learning_rule(
        pool,
        owner_id,
        rule_id,
        &PostgresLearningRuleUpdate {
            match_value: Some("changed-without-features".to_string()),
            ..PostgresLearningRuleUpdate::default()
        },
    )
    .await
    .expect_err("composite match updates require feature data");
    assert!(matches!(
        invalid_composite,
        DbError::InvalidOperation(message) if message == "invalid_match_value"
    ));

    let unchanged = sqlx::query(
        "SELECT recommendation_type, metadata, version FROM import_learning_lifecycle WHERE id = $1",
    )
    .bind(rule_id)
    .fetch_one(pool)
    .await?;
    let unchanged_metadata: Value = unchanged.try_get("metadata")?;
    assert_eq!(
        unchanged.try_get::<String, _>("recommendation_type")?,
        "expense"
    );
    assert_eq!(unchanged.try_get::<i64, _>("version")?, 1);
    assert_eq!(unchanged_metadata["match_value"], "original");

    database.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn learning_rule_update_handles_status_and_metadata_boundary_states(
) -> Result<(), Box<dyn Error>> {
    let database = strict_isolated_postgres_database("learning_rule_boundaries").await?;
    let pool = &database.pool;
    let user_id = insert_user(pool, "learning-rule-boundaries-owner").await?;

    let suppressed_id = insert_learning_rule(
        pool,
        user_id,
        "merchant:suppressed",
        "expense",
        "suppressed",
        1,
        2,
        true,
        json!({}),
    )
    .await?;
    let unsuppressed = update_postgres_learning_rule(
        pool,
        user_id,
        suppressed_id,
        &PostgresLearningRuleUpdate {
            enabled: Some(true),
            ..PostgresLearningRuleUpdate::default()
        },
    )
    .await?
    .expect("suppressed rule should be restorable");
    assert_eq!(unsuppressed["enabled"], true);
    assert_eq!(unsuppressed["match_type"], "expense");
    assert_eq!(unsuppressed["match_value"], "merchant:suppressed");
    assert_eq!(unsuppressed["learned_type"], "expense");
    assert_eq!(unsuppressed["learned_category_id"], Value::Null);
    assert_eq!(unsuppressed["applied_count"], 3);
    let unsuppressed_row = sqlx::query(
        "SELECT status, auto_apply_enabled FROM import_learning_lifecycle WHERE id = $1",
    )
    .bind(suppressed_id)
    .fetch_one(pool)
    .await?;
    assert_eq!(unsuppressed_row.try_get::<String, _>("status")?, "yellow");
    assert!(!unsuppressed_row.try_get::<bool, _>("auto_apply_enabled")?);

    let invalid_restore_id = insert_learning_rule(
        pool,
        user_id,
        "merchant:invalid-restore",
        "income",
        "disabled",
        0,
        0,
        true,
        json!({
            "disabled_from_status": "suppressed",
            "disabled_from_auto_apply_enabled": "not-a-bool"
        }),
    )
    .await?;
    let default_restored = update_postgres_learning_rule(
        pool,
        user_id,
        invalid_restore_id,
        &PostgresLearningRuleUpdate {
            enabled: Some(true),
            ..PostgresLearningRuleUpdate::default()
        },
    )
    .await?
    .expect("invalid disabled metadata should restore to safe defaults");
    assert_eq!(default_restored["enabled"], true);
    let default_restored_row = sqlx::query(
        "SELECT status, auto_apply_enabled, metadata FROM import_learning_lifecycle WHERE id = $1",
    )
    .bind(invalid_restore_id)
    .fetch_one(pool)
    .await?;
    let default_metadata: Value = default_restored_row.try_get("metadata")?;
    assert_eq!(
        default_restored_row.try_get::<String, _>("status")?,
        "yellow"
    );
    assert!(!default_restored_row.try_get::<bool, _>("auto_apply_enabled")?);
    assert!(default_metadata.get("disabled_from_status").is_none());
    assert!(default_metadata
        .get("disabled_from_auto_apply_enabled")
        .is_none());

    let already_disabled_id = insert_learning_rule(
        pool,
        user_id,
        "merchant:already-disabled",
        "expense",
        "disabled",
        0,
        0,
        false,
        json!({
            "disabled_from_status": "green",
            "disabled_from_auto_apply_enabled": true
        }),
    )
    .await?;
    update_postgres_learning_rule(
        pool,
        user_id,
        already_disabled_id,
        &PostgresLearningRuleUpdate {
            enabled: Some(false),
            ..PostgresLearningRuleUpdate::default()
        },
    )
    .await?
    .expect("re-disabling a rule should be idempotent");
    let already_disabled_metadata: Value =
        sqlx::query_scalar("SELECT metadata FROM import_learning_lifecycle WHERE id = $1")
            .bind(already_disabled_id)
            .fetch_one(pool)
            .await?;
    assert_eq!(already_disabled_metadata["disabled_from_status"], "green");
    assert_eq!(
        already_disabled_metadata["disabled_from_auto_apply_enabled"],
        true
    );

    let scalar_metadata_id = insert_learning_rule(
        pool,
        user_id,
        "merchant:scalar-metadata",
        "expense",
        "yellow",
        0,
        0,
        false,
        json!(["legacy", "metadata"]),
    )
    .await?;
    let scalar_projection = update_postgres_learning_rule(
        pool,
        user_id,
        scalar_metadata_id,
        &PostgresLearningRuleUpdate::default(),
    )
    .await?
    .expect("non-object metadata should project through safe fallbacks");
    assert_eq!(scalar_projection["match_type"], "expense");
    assert_eq!(scalar_projection["match_value"], "merchant:scalar-metadata");
    assert_eq!(scalar_projection["learned_type"], "expense");
    assert_eq!(scalar_projection["learned_category_id"], Value::Null);

    let feature_cleanup_id = insert_learning_rule(
        pool,
        user_id,
        "merchant:feature-cleanup",
        "expense",
        "green",
        0,
        0,
        false,
        json!({
            "match_type": "merchant",
            "match_value": "old",
            "match_features": {"legacy": true}
        }),
    )
    .await?;
    let feature_cleanup = update_postgres_learning_rule(
        pool,
        user_id,
        feature_cleanup_id,
        &PostgresLearningRuleUpdate {
            match_value: Some(String::new()),
            enabled: Some(true),
            ..PostgresLearningRuleUpdate::default()
        },
    )
    .await?
    .expect("non-composite match values may be cleared without features");
    assert_eq!(feature_cleanup["match_value"], "");
    let feature_cleanup_metadata: Value =
        sqlx::query_scalar("SELECT metadata FROM import_learning_lifecycle WHERE id = $1")
            .bind(feature_cleanup_id)
            .fetch_one(pool)
            .await?;
    assert!(feature_cleanup_metadata.get("match_features").is_none());

    database.cleanup().await?;
    Ok(())
}
