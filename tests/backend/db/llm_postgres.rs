use std::{env, error::Error, str::FromStr};

use bill_analyser_db::{
    accept_postgres_llm_candidate, activate_postgres_llm_config, count_postgres_llm_candidates,
    create_postgres_llm_candidate, create_postgres_llm_config,
    effective_postgres_llm_config_from_saved, get_postgres_llm_candidate_by_id,
    get_postgres_llm_config, has_postgres_llm_account_rule_candidate_duplicate,
    has_postgres_llm_rule_candidate_duplicate, list_postgres_llm_candidates,
    list_postgres_llm_configs, list_postgres_llm_rule_synthesis_bills,
    reject_postgres_llm_candidate, run_postgres_migrations, update_postgres_llm_config,
    LlmCandidateDraft, LlmConfigDraft, LlmConfigUpdate, PostgresPool, PostgresRepositoryRuntime,
};
use serde_json::json;
use sqlx::{postgres::PgConnectOptions, postgres::PgPoolOptions, Executor, Row};

#[tokio::test]
async fn postgres_readiness_probes_the_runtime_pool() -> Result<(), Box<dyn Error>> {
    let Ok(url) = env::var("BILL_ANALYSER_TEST_POSTGRES_URL") else {
        return Ok(());
    };
    let runtime = PostgresRepositoryRuntime::lazy(&url, 1)?;
    runtime.probe_readiness().await?;
    runtime.pool().close().await;
    assert!(matches!(
        runtime.probe_readiness().await,
        Err(bill_analyser_db::DbError::Postgres(sqlx::Error::PoolClosed))
    ));
    Ok(())
}

#[tokio::test]
async fn llm_runtime_tables_round_trip_after_postgres_migrations() -> Result<(), Box<dyn Error>> {
    let Ok(postgres_url) = env::var("BILL_ANALYSER_TEST_POSTGRES_URL") else {
        eprintln!(
            "skipping PostgreSQL LLM runtime smoke: BILL_ANALYSER_TEST_POSTGRES_URL is not set"
        );
        return Ok(());
    };
    let unique = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let test_db = format!("llm_runtime_test_{unique}");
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
    assert_llm_runtime_table_exists(&pool, "llm_configs").await?;
    assert_llm_runtime_table_exists(&pool, "llm_candidates").await?;
    assert_llm_runtime_table_exists(&pool, "llm_memory_events").await?;
    assert_llm_runtime_table_exists(&pool, "import_annotation_samples").await?;

    let user_id: i64 =
        sqlx::query("INSERT INTO users (username, email) VALUES ($1, $2) RETURNING id")
            .bind(format!("llm-runtime-{unique}"))
            .bind(format!("llm-runtime-{unique}@example.test"))
            .fetch_one(&pool)
            .await?
            .try_get("id")?;

    let inactive_default = effective_postgres_llm_config_from_saved(&pool, user_id).await?;
    assert_eq!(inactive_default["enabled"], false);

    let config_draft = LlmConfigDraft {
        name: format!("primary-{unique}"),
        provider: "openai".to_string(),
        model: "gpt-test".to_string(),
        api_key: "secret-token".to_string(),
        base_url: "https://example.test/v1".to_string(),
        credential_config: json!({}),
        advanced_settings: json!({"temperature": 0.1}),
        is_active: true,
    };
    let config = create_postgres_llm_config(&pool, user_id, &config_draft).await?;
    assert_eq!(config["is_active"], true);
    assert_eq!(list_postgres_llm_configs(&pool, user_id).await?.len(), 1);
    let config_id = config["id"].as_i64().expect("saved config id");
    assert!(get_postgres_llm_config(&pool, config_id, user_id)
        .await?
        .is_some());
    assert!(get_postgres_llm_config(&pool, config_id, user_id + 1)
        .await?
        .is_none());

    let effective = effective_postgres_llm_config_from_saved(&pool, user_id).await?;
    assert_eq!(effective["enabled"], true);
    assert_eq!(effective["provider_config"]["model"], "gpt-test");
    assert_eq!(effective["provider_config"]["api_key"], "secret-token");

    let edited = update_postgres_llm_config(
        &pool,
        config_id,
        user_id,
        &LlmConfigUpdate {
            model: Some("gpt-edited".to_string()),
            advanced_settings: Some(json!({"api_protocol": "responses"})),
            ..LlmConfigUpdate::default()
        },
    )
    .await?
    .expect("edited config");
    assert_eq!(edited["model"], "gpt-edited");
    assert_eq!(edited["advanced_settings"]["api_protocol"], "responses");
    let edited_effective = effective_postgres_llm_config_from_saved(&pool, user_id).await?;
    assert_eq!(
        edited_effective["provider_config"]["api_key"],
        "secret-token"
    );
    assert_eq!(
        edited_effective["advanced_settings"]["api_protocol"],
        "responses"
    );

    let other_user_id: i64 =
        sqlx::query_scalar("INSERT INTO users (username, email) VALUES ($1, $2) RETURNING id")
            .bind(format!("llm-runtime-other-{unique}"))
            .bind(format!("llm-runtime-other-{unique}@example.test"))
            .fetch_one(&pool)
            .await?;
    let other_config = create_postgres_llm_config(&pool, other_user_id, &config_draft).await?;
    let other_config_id = other_config["id"].as_i64().expect("other user's config id");
    assert_eq!(other_config["is_active"], true);
    let standby = create_postgres_llm_config(
        &pool,
        user_id,
        &LlmConfigDraft {
            name: format!("standby-{unique}"),
            is_active: false,
            ..config_draft
        },
    )
    .await?;
    let standby_id = standby["id"].as_i64().expect("standby config id");
    assert_eq!(standby["is_active"], false);
    assert_eq!(
        get_postgres_llm_config(&pool, config_id, user_id)
            .await?
            .expect("primary config")["is_active"],
        true
    );

    assert!(activate_postgres_llm_config(&pool, standby_id, user_id).await?);
    for (id, owner_id, expected_active) in [
        (config_id, user_id, false),
        (standby_id, user_id, true),
        (other_config_id, other_user_id, true),
    ] {
        let saved = get_postgres_llm_config(&pool, id, owner_id)
            .await?
            .expect("configuration should still exist after activation");
        assert_eq!(saved["is_active"], expected_active, "config {id}");
    }

    let candidate = create_postgres_llm_candidate(
        &pool,
        &LlmCandidateDraft {
            user_id,
            candidate_type: "classification".to_string(),
            source_bill_ids: vec![1, 2],
            suggested_main_category: "餐饮".to_string(),
            suggested_sub_category: "咖啡".to_string(),
            suggested_account_id: None,
            suggested_account_name: String::new(),
            suggested_rule_expression: String::new(),
            confidence: 0.82,
            llm_provider: "openai".to_string(),
            llm_model: "gpt-test".to_string(),
            llm_response_raw: "{\"ok\":true}".to_string(),
        },
    )
    .await?;
    assert_eq!(candidate["status"], "pending");

    let candidates = list_postgres_llm_candidates(
        &pool,
        user_id,
        Some("pending"),
        Some("classification"),
        20,
        0,
    )
    .await?;
    assert_eq!(candidates.len(), 1);
    assert_eq!(
        count_postgres_llm_candidates(&pool, user_id, Some("pending"), Some("classification"))
            .await?,
        1
    );

    let category_id: i64 = sqlx::query(
        "INSERT INTO categories (user_id, name, category_type, path) VALUES ($1, $2, '3', $3) RETURNING id",
    )
    .bind(user_id)
    .bind("咖啡")
    .bind("餐饮/咖啡")
    .fetch_one(&pool)
    .await?
    .try_get("id")?;
    assert_rule_synthesis_bills(&pool, user_id, other_user_id, category_id).await?;
    let category_expression = "OR={咖啡,拿铁}";
    assert!(
        !has_postgres_llm_rule_candidate_duplicate(
            &pool,
            user_id,
            " 餐饮 ",
            " 咖啡 ",
            &format!(" {category_expression} "),
        )
        .await?
    );
    sqlx::query(
        "INSERT INTO category_rules (user_id, category_id, name, rule_expression, priority, enabled) VALUES ($1, $2, '咖啡规则', $3, 1, true)",
    )
    .bind(user_id)
    .bind(category_id)
    .bind(json!({"rule_expression": category_expression, "regex_enabled": false}))
    .execute(&pool)
    .await?;
    assert!(
        has_postgres_llm_rule_candidate_duplicate(
            &pool,
            user_id,
            " 餐饮 ",
            " 咖啡 ",
            &format!(" {category_expression} "),
        )
        .await?
    );
    assert!(
        !has_postgres_llm_rule_candidate_duplicate(
            &pool,
            user_id + 1,
            "餐饮",
            "咖啡",
            category_expression,
        )
        .await?
    );

    let pending_category_expression = "OR={下午茶}";
    let category_candidate = create_postgres_llm_candidate(
        &pool,
        &LlmCandidateDraft {
            user_id,
            candidate_type: "rule_induction".to_string(),
            source_bill_ids: vec![3],
            suggested_main_category: "餐饮".to_string(),
            suggested_sub_category: "咖啡".to_string(),
            suggested_account_id: None,
            suggested_account_name: String::new(),
            suggested_rule_expression: format!(" {pending_category_expression} "),
            confidence: 0.8,
            llm_provider: "openai".to_string(),
            llm_model: "gpt-test".to_string(),
            llm_response_raw: "{\"pending_rule\":true}".to_string(),
        },
    )
    .await?;
    assert!(
        has_postgres_llm_rule_candidate_duplicate(
            &pool,
            user_id,
            "餐饮",
            "咖啡",
            pending_category_expression,
        )
        .await?
    );
    let accepted = accept_postgres_llm_candidate(
        &pool,
        category_candidate["id"]
            .as_i64()
            .expect("category candidate id"),
        user_id,
    )
    .await?
    .expect("accepted category candidate");
    assert_eq!(accepted["status"], "accepted");
    let category_rule_id = accepted["created_rule_id"]
        .as_i64()
        .expect("category rule id");
    let stored_expression: serde_json::Value = sqlx::query_scalar(
        "SELECT rule_expression FROM category_rules WHERE id = $1 AND user_id = $2 AND category_id = $3",
    )
    .bind(category_rule_id)
    .bind(user_id)
    .bind(category_id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(
        stored_expression,
        json!({"expression": pending_category_expression, "regex_enabled": false})
    );

    let account_id: i64 = sqlx::query(
        "INSERT INTO accounts (user_id, name, account_type) VALUES ($1, $2, 'bank') RETURNING id",
    )
    .bind(user_id)
    .bind("工资卡")
    .fetch_one(&pool)
    .await?
    .try_get("id")?;
    assert!(
        !has_postgres_llm_account_rule_candidate_duplicate(
            &pool,
            user_id,
            account_id,
            "OR={工资,薪资}",
        )
        .await?
    );
    let account_candidate = create_postgres_llm_candidate(
        &pool,
        &LlmCandidateDraft {
            user_id,
            candidate_type: "account_rule_induction".to_string(),
            source_bill_ids: vec![9, 10],
            suggested_main_category: String::new(),
            suggested_sub_category: String::new(),
            suggested_account_id: Some(account_id),
            suggested_account_name: "工资卡".to_string(),
            suggested_rule_expression: "OR={工资,薪资}".to_string(),
            confidence: 0.9,
            llm_provider: "openai".to_string(),
            llm_model: "gpt-test".to_string(),
            llm_response_raw: "{\"target_account_id\":1}".to_string(),
        },
    )
    .await?;
    assert_eq!(account_candidate["suggested_account_id"], account_id);
    assert_eq!(account_candidate["suggested_account_name"], "工资卡");
    let accepted = accept_postgres_llm_candidate(
        &pool,
        account_candidate["id"]
            .as_i64()
            .expect("account candidate id"),
        user_id,
    )
    .await?
    .expect("accepted account candidate");
    assert!(accepted["created_account_rule_id"].as_i64().is_some());
    let account_rule_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM account_rules WHERE user_id = $1 AND account_id = $2",
    )
    .bind(user_id)
    .bind(account_id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(account_rule_count, 1);
    assert!(
        has_postgres_llm_account_rule_candidate_duplicate(
            &pool,
            user_id,
            account_id,
            " OR={工资,薪资} ",
        )
        .await?
    );
    assert!(
        !has_postgres_llm_account_rule_candidate_duplicate(
            &pool,
            user_id + 1,
            account_id,
            "OR={工资,薪资}",
        )
        .await?
    );

    let pending_account_expression = "OR={银行卡入账}";
    let pending_account_candidate = create_postgres_llm_candidate(
        &pool,
        &LlmCandidateDraft {
            user_id,
            candidate_type: "account_rule_induction".to_string(),
            source_bill_ids: vec![11],
            suggested_main_category: String::new(),
            suggested_sub_category: String::new(),
            suggested_account_id: Some(account_id),
            suggested_account_name: "工资卡".to_string(),
            suggested_rule_expression: pending_account_expression.to_string(),
            confidence: 0.75,
            llm_provider: "openai".to_string(),
            llm_model: "gpt-test".to_string(),
            llm_response_raw: "{\"pending_account_rule\":true}".to_string(),
        },
    )
    .await?;
    assert!(
        has_postgres_llm_account_rule_candidate_duplicate(
            &pool,
            user_id,
            account_id,
            pending_account_expression,
        )
        .await?
    );

    let pending_account_candidate_id = pending_account_candidate["id"]
        .as_i64()
        .expect("pending account rule candidate id");
    assert_eq!(
        reject_postgres_llm_candidate(&pool, pending_account_candidate_id, other_user_id).await?,
        None
    );
    let still_pending =
        get_postgres_llm_candidate_by_id(&pool, pending_account_candidate_id, user_id)
            .await?
            .expect("account rule candidate after non-owner rejection attempt");
    assert_eq!(still_pending["status"], "pending");

    assert_eq!(
        reject_postgres_llm_candidate(&pool, pending_account_candidate_id, user_id).await?,
        Some(true)
    );
    let rejected = get_postgres_llm_candidate_by_id(&pool, pending_account_candidate_id, user_id)
        .await?
        .expect("rejected account rule candidate");
    assert_eq!(rejected["status"], "rejected");
    let account_rule_count_after_rejection: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::BIGINT FROM account_rules WHERE user_id = $1 AND account_id = $2",
    )
    .bind(user_id)
    .bind(account_id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(account_rule_count_after_rejection, account_rule_count);

    // S05: comma-separated multi-type filter returns rule candidates and excludes classification.
    let multi_type = list_postgres_llm_candidates(
        &pool,
        user_id,
        None,
        Some("rule_synthesis,rule_induction,account_rule_induction"),
        50,
        0,
    )
    .await?;
    assert_eq!(multi_type.len(), 3);
    assert!(multi_type.iter().all(|c| c["type"] != "classification"));
    assert_eq!(
        count_postgres_llm_candidates(
            &pool,
            user_id,
            None,
            Some("rule_synthesis,rule_induction,account_rule_induction"),
        )
        .await?,
        3
    );

    // S05: Transactional pending-CAS rejects re-accepting/re-rejecting reviewed candidates.
    let accepted_cat_id = category_candidate["id"].as_i64().unwrap();
    assert!(matches!(
        accept_postgres_llm_candidate(&pool, accepted_cat_id, user_id).await,
        Err(bill_analyser_db::DbError::LlmCandidateStateConflict { ref status, .. }) if status == "accepted"
    ));
    assert!(matches!(
        reject_postgres_llm_candidate(&pool, accepted_cat_id, user_id).await,
        Err(bill_analyser_db::DbError::LlmCandidateStateConflict { ref status, .. }) if status == "accepted"
    ));
    assert!(matches!(
        accept_postgres_llm_candidate(&pool, pending_account_candidate_id, user_id).await,
        Err(bill_analyser_db::DbError::LlmCandidateStateConflict { ref status, .. }) if status == "rejected"
    ));
    assert!(matches!(
        reject_postgres_llm_candidate(&pool, pending_account_candidate_id, user_id).await,
        Err(bill_analyser_db::DbError::LlmCandidateStateConflict { ref status, .. }) if status == "rejected"
    ));

    // S05: Concurrent double-accept over multi-connection pool succeeds once and conflicts once.
    let race_pool = PgPoolOptions::new()
        .max_connections(4)
        .connect_with(PgConnectOptions::from_str(&postgres_url)?.database(&test_db))
        .await?;
    let race_cand = create_postgres_llm_candidate(
        &race_pool,
        &LlmCandidateDraft {
            user_id,
            candidate_type: "rule_synthesis".to_string(),
            source_bill_ids: vec![99],
            suggested_main_category: "餐饮".to_string(),
            suggested_sub_category: "咖啡".to_string(),
            suggested_account_id: None,
            suggested_account_name: String::new(),
            suggested_rule_expression: "OR={摩卡}".to_string(),
            confidence: 0.9,
            llm_provider: "openai".to_string(),
            llm_model: "gpt-test".to_string(),
            llm_response_raw: "{}".to_string(),
        },
    )
    .await?;
    let race_id = race_cand["id"].as_i64().unwrap();
    let (r1, r2) = tokio::join!(
        accept_postgres_llm_candidate(&race_pool, race_id, user_id),
        accept_postgres_llm_candidate(&race_pool, race_id, user_id),
    );
    let ok_count = usize::from(matches!(r1, Ok(Some(_)))) + usize::from(matches!(r2, Ok(Some(_))));
    let conflict_count = usize::from(matches!(
        r1,
        Err(bill_analyser_db::DbError::LlmCandidateStateConflict { .. })
    )) + usize::from(matches!(
        r2,
        Err(bill_analyser_db::DbError::LlmCandidateStateConflict { .. })
    ));
    assert_eq!(ok_count, 1);
    assert_eq!(conflict_count, 1);
    race_pool.close().await;

    pool.close().await;
    admin_pool
        .execute(format!(r#"DROP DATABASE IF EXISTS "{}" WITH (FORCE)"#, test_db).as_str())
        .await?;

    Ok(())
}

async fn assert_rule_synthesis_bills(
    pool: &PostgresPool,
    user_id: i64,
    other_user_id: i64,
    category_id: i64,
) -> Result<(), Box<dyn Error>> {
    let unclassified: i64 = sqlx::query_scalar(
        "INSERT INTO categories (user_id, name, path) VALUES ($1, '默认', '未分类') RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    let blank: i64 = sqlx::query_scalar(
        "INSERT INTO categories (user_id, name, path) VALUES ($1, '', '') RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    sqlx::query(
        "INSERT INTO bills (id, user_id, occurred_at, amount_cents, direction, category_id,
                            is_deleted, merchant, description, payment_method) VALUES
         (10, $1, '2026-01-03 12:00+00', 12345, 'expense', $3, false, '咖啡店', '拿铁', '银行卡'),
         (20, $1, '2026-01-02 12:00+00', 20, 'expense', NULL, false, NULL, NULL, NULL),
         (30, $1, '2026-01-02 12:00+00', 30, 'expense', $4, false, NULL, NULL, NULL),
         (40, $1, '2026-01-01 12:00+00', 40, 'expense', $5, false, NULL, NULL, NULL),
         (50, $1, '2026-01-04 12:00+00', 50, 'expense', NULL, true, NULL, NULL, NULL),
         (60, $2, '2026-01-04 12:00+00', 60, 'expense', NULL, false, NULL, NULL, NULL)",
    )
    .bind(user_id)
    .bind(other_user_id)
    .bind(category_id)
    .bind(unclassified)
    .bind(blank)
    .execute(pool)
    .await?;

    let list = |ids, limit| list_postgres_llm_rule_synthesis_bills(pool, user_id, ids, limit);
    assert!(list(Some(&[]), 10).await?.is_empty());
    assert!(list(Some(&[0, -1]), 10).await?.is_empty());
    assert!(list(Some(&[10]), 0).await?.is_empty());
    assert!(list(Some(&[60, 50, 10]), 2).await?.is_empty());
    // Limit the first distinct positive IDs before sorting, not the newest matching bills.
    let selected = list(Some(&[-1, 0, 40, 40, 20, 10]), 2).await?;
    assert_eq!(selected.iter().map(|b| b.id).collect::<Vec<_>>(), [20, 40]);
    assert_eq!(selected[0].merchant, "");
    let bills = list(Some(&[60, 50, 30, 20, 10]), 10).await?;
    assert_eq!(bills.iter().map(|b| b.id).collect::<Vec<_>>(), [10, 30, 20]);
    assert_eq!(bills[0].amount_cents, 12345);
    assert_eq!(bills[0].merchant, "咖啡店");
    assert_eq!(bills[0].description, "拿铁");
    assert_eq!(bills[0].payment_method, "银行卡");
    assert_eq!(
        bills[0].occurred_at.to_rfc3339(),
        "2026-01-03T12:00:00+00:00"
    );
    let uncategorized = list(None, 10).await?;
    assert_eq!(
        uncategorized.iter().map(|b| b.id).collect::<Vec<_>>(),
        [30, 20, 40]
    );
    assert_eq!(list(None, 1).await?, uncategorized[..1]);
    Ok(())
}

async fn assert_llm_runtime_table_exists(
    pool: &PostgresPool,
    table_name: &str,
) -> Result<(), Box<dyn Error>> {
    let exists: bool = sqlx::query_scalar(
        r#"
        SELECT EXISTS (
            SELECT 1
            FROM information_schema.tables
            WHERE table_schema = 'public'
              AND table_name = $1
        )
        "#,
    )
    .bind(table_name)
    .fetch_one(pool)
    .await?;
    assert!(exists, "missing LLM runtime table {table_name}");
    Ok(())
}
