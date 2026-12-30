use std::{error::Error, process::Command, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::{Method, Request, StatusCode},
};
use bill_analyser_db::PostgresPool;
use bill_analyser_http::{build_router, taxonomy_runtime_router, HttpAppState, HttpShellConfig};
use serde_json::{json, Value};
use sqlx::Row;
use tower::ServiceExt;

#[path = "../db/postgres_test_support.rs"]
mod postgres_test_support;

const TRUST_SECRET: &str = "account-sensitive-operation-contract-secret";
const OPERATION_PASSWORD_ENV: &str = "BILL_ANALYSER_OPERATION_PASSWORD";
const OPERATION_PASSWORD_CHILD_MARKER: &str = "BILL_ANALYSER_OPERATION_PASSWORD_CONTRACT_CHILD";

#[tokio::test]
async fn wrong_current_password_without_operation_password_fails_closed(
) -> Result<(), Box<dyn Error>> {
    if rerun_without_operation_password_env_if_configured(
        "wrong_current_password_without_operation_password_fails_closed",
    )? {
        return Ok(());
    }
    let test_db = required_isolated_postgres("account_sensitive_fail_closed").await?;
    let user_id = insert_user_with_password(
        &test_db.pool,
        "account-sensitive-fail-closed",
        "correct-current-password",
    )
    .await?;
    let source_account_id = insert_account(&test_db.pool, user_id, "来源账户").await?;
    let target_account_id = insert_account(&test_db.pool, user_id, "目标账户").await?;
    let bill_id = insert_bill(&test_db.pool, user_id, source_account_id).await?;
    let state = state_for_database(&test_db.db_name)?;
    let app = taxonomy_runtime_router().with_state(state.clone());
    let auth_app = build_router(state);

    let (step_up_status, step_up_body) = request_json(
        auth_app,
        "/api/security/step-up/verify".to_string(),
        user_id,
        json!({"password": "wrong-current-password"}),
    )
    .await?;
    assert_eq!(step_up_status, StatusCode::UNAUTHORIZED);
    assert_eq!(step_up_body["message"], "Current password is incorrect");

    for action in ["clear", "move"] {
        let path = format!("/api/accounts/{source_account_id}/transactions/{action}");
        let body = json!({"password": "wrong-current-password", "toAccountId": target_account_id});
        let missing = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(&path)
                    .body(Body::from(body.to_string()))?,
            )
            .await?;
        assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);
        let (missing_user, response) =
            request_json(app.clone(), path, user_id + 10000, body).await?;
        assert_eq!(missing_user, StatusCode::UNAUTHORIZED);
        assert!(response.get("code").is_none());
    }

    let (clear_status, clear_body) = request_json(
        app.clone(),
        format!("/api/accounts/{source_account_id}/transactions/clear"),
        user_id,
        json!({"password": "wrong-current-password"}),
    )
    .await?;
    assert_eq!(clear_status, StatusCode::FORBIDDEN);
    assert_eq!(clear_body["code"], "OPERATION_PASSWORD_INVALID");
    assert_eq!(clear_body["error"], "Invalid password");

    let (move_status, move_body) = request_json(
        app,
        format!("/api/accounts/{source_account_id}/transactions/move"),
        user_id,
        json!({
            "password": "wrong-current-password",
            "toAccountId": target_account_id
        }),
    )
    .await?;
    assert_eq!(move_status, StatusCode::FORBIDDEN);
    assert_eq!(move_body["code"], "OPERATION_PASSWORD_INVALID");
    assert_eq!(move_body["error"], "Invalid password");

    let bill = sqlx::query("SELECT account_id, is_deleted FROM bills WHERE id = $1")
        .bind(bill_id)
        .fetch_one(&test_db.pool)
        .await?;
    assert_eq!(bill.try_get::<i64, _>("account_id")?, source_account_id);
    assert!(!bill.try_get::<bool, _>("is_deleted")?);

    let failed_audits: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)::BIGINT
        FROM business_audit_events
        WHERE user_id = $1
          AND entity_type = 'account'
          AND action IN ('delete_transactions', 'move_transactions')
          AND metadata->>'status' = 'failed'
          AND metadata->>'error_message' = 'Invalid password'
        "#,
    )
    .bind(user_id)
    .fetch_one(&test_db.pool)
    .await?;
    assert_eq!(failed_audits, 2);

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn legacy_object_operation_password_still_authorizes_the_account_operation(
) -> Result<(), Box<dyn Error>> {
    if rerun_without_operation_password_env_if_configured(
        "legacy_object_operation_password_still_authorizes_the_account_operation",
    )? {
        return Ok(());
    }
    let test_db = required_isolated_postgres("account_sensitive_legacy_password").await?;
    let user_id = insert_user_with_password(
        &test_db.pool,
        "account-sensitive-legacy-password",
        "correct-current-password",
    )
    .await?;
    let account_id = insert_account(&test_db.pool, user_id, "旧操作密码账户").await?;
    sqlx::query("INSERT INTO settings (user_id, key, value) VALUES ($1, $2, $3)")
        .bind(user_id)
        .bind("operation_password")
        .bind(json!({"value": "legacy-operation-password"}))
        .execute(&test_db.pool)
        .await?;
    let state = state_for_database(&test_db.db_name)?;
    let app = taxonomy_runtime_router().with_state(state.clone());
    let auth_app = build_router(state);

    let (status, body) = request_json(
        app,
        format!("/api/accounts/{account_id}/transactions/clear"),
        user_id,
        json!({"password": "legacy-operation-password"}),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["success"], true);
    assert_eq!(body["result"], true);

    let (step_up_status, step_up_body) = request_json(
        auth_app,
        "/api/security/step-up/verify".to_string(),
        user_id,
        json!({"password": "legacy-operation-password"}),
    )
    .await?;
    assert_eq!(step_up_status, StatusCode::OK);
    assert_eq!(step_up_body["success"], true);
    assert_eq!(step_up_body["result"]["verifiedVia"], "password");
    assert!(step_up_body["result"]["stepUpToken"]
        .as_str()
        .is_some_and(|value| !value.is_empty()));

    let successful_audit: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)::BIGINT
        FROM business_audit_events
        WHERE user_id = $1
          AND entity_type = 'account'
          AND action = 'delete_transactions'
          AND metadata->>'status' = 'success'
        "#,
    )
    .bind(user_id)
    .fetch_one(&test_db.pool)
    .await?;
    assert_eq!(successful_audit, 1);

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn configured_environment_password_is_authoritative_after_current_password(
) -> Result<(), Box<dyn Error>> {
    if rerun_with_operation_password_env(
        "configured_environment_password_is_authoritative_after_current_password",
        "environment-operation-password",
    )? {
        return Ok(());
    }

    let test_db = required_isolated_postgres("account_sensitive_environment_password").await?;
    let user_id = insert_user_with_password(
        &test_db.pool,
        "account-sensitive-environment-password",
        "correct-current-password",
    )
    .await?;
    let account_id = insert_account(&test_db.pool, user_id, "环境操作密码账户").await?;
    sqlx::query("INSERT INTO settings (user_id, key, value) VALUES ($1, $2, $3)")
        .bind(user_id)
        .bind("operation_password")
        .bind(json!("stored-operation-password"))
        .execute(&test_db.pool)
        .await?;
    let state = state_for_database(&test_db.db_name)?;
    let account_app = taxonomy_runtime_router().with_state(state.clone());
    let auth_app = build_router(state);

    let (stored_status, stored_body) = request_json(
        account_app.clone(),
        format!("/api/accounts/{account_id}/transactions/clear"),
        user_id,
        json!({"password": "stored-operation-password"}),
    )
    .await?;
    assert_eq!(stored_status, StatusCode::FORBIDDEN);
    assert_eq!(stored_body["code"], "OPERATION_PASSWORD_INVALID");

    let (environment_status, environment_body) = request_json(
        account_app,
        format!("/api/accounts/{account_id}/transactions/clear"),
        user_id,
        json!({"password": "environment-operation-password"}),
    )
    .await?;
    assert_eq!(environment_status, StatusCode::OK);
    assert_eq!(environment_body["success"], true);

    let (current_status, current_body) = request_json(
        auth_app,
        "/api/security/step-up/verify".to_string(),
        user_id,
        json!({"password": "correct-current-password"}),
    )
    .await?;
    assert_eq!(current_status, StatusCode::OK);
    assert_eq!(current_body["result"]["verifiedVia"], "password");

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn balance_rebuild_reports_unknown_opening_without_writing() -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres("balance_opening_http").await?;
    let user =
        insert_user_with_password(&db.pool, "balance-opening-http", "current-password").await?;
    let account = insert_account(&db.pool, user, "Account with no opening proof").await?;
    sqlx::query("UPDATE accounts SET balance_cents = 1500, metadata = '{}' WHERE id = $1")
        .bind(account)
        .execute(&db.pool)
        .await?;
    insert_bill(&db.pool, user, account).await?;
    let app = taxonomy_runtime_router().with_state(state_for_database(&db.db_name)?);
    let (status, body) =
        request_json(app, "/api/accounts/sync-balances".into(), user, json!({})).await?;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body["error"]
        .as_str()
        .unwrap()
        .contains("no verified opening balance"));
    let balance: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id=$1")
        .bind(account)
        .fetch_one(&db.pool)
        .await?;
    assert_eq!(balance, 1500);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn concurrent_balance_rebuild_reports_retry_without_overwriting_writer(
) -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres("balance_concurrent_http").await?;
    let user =
        insert_user_with_password(&db.pool, "balance-concurrent-http", "current-password").await?;
    let account = insert_account(&db.pool, user, "Concurrent balance account").await?;
    let mut writer = db.pool.begin().await?;
    sqlx::query("UPDATE accounts SET balance_cents = 4200, version = version + 1 WHERE id = $1")
        .bind(account)
        .execute(&mut *writer)
        .await?;
    let app = taxonomy_runtime_router().with_state(state_for_database(&db.db_name)?);
    let request = tokio::spawn(async move {
        request_json(app, "/api/accounts/sync-balances".into(), user, json!({}))
            .await
            .unwrap()
    });
    let mut waiting = false;
    for _ in 0..100 {
        waiting = sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND wait_event_type = 'Lock' AND query LIKE '%FOR NO KEY UPDATE%')")
            .fetch_one(&db.pool).await?;
        if waiting {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    writer.commit().await?;
    assert!(waiting, "rebuild did not wait on the account lock");
    let (status, body) = request.await?;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "ACCOUNT_BALANCE_SNAPSHOT_CONFLICT");
    let balance: i64 = sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id=$1")
        .bind(account)
        .fetch_one(&db.pool)
        .await?;
    assert_eq!(balance, 4200);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn user_transaction_clear_reports_rollback_for_concurrency_and_unknown_opening(
) -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres("user_clear_rebuild_failures").await?;
    let password = "clear-transactions-current-password";
    let user = insert_user_with_password(&db.pool, "user-clear-rebuild-errors", password).await?;
    let account = insert_account(&db.pool, user, "Verified start").await?;
    let bill = insert_bill(&db.pool, user, account).await?;
    let mut writer = db.pool.begin().await?;
    sqlx::query(
        "UPDATE accounts SET balance_cents=4200, metadata='{}',version=version+1 WHERE id=$1",
    )
    .bind(account)
    .execute(&mut *writer)
    .await?;
    let app = build_router(state_for_database(&db.db_name)?);
    let child_app = app.clone();
    let clear = tokio::spawn(async move {
        request_json(
            child_app,
            "/api/data/clear/transactions".into(),
            user,
            json!({"password": password}),
        )
        .await
        .expect("clear HTTP response")
    });
    let mut waiting = false;
    for _ in 0..120 {
        waiting = sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND wait_event_type='Lock' AND query LIKE '%FOR NO KEY UPDATE%')")
            .fetch_one(&db.pool).await?;
        if waiting {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    writer.commit().await?;
    let (status, body) = clear.await?;
    assert!(waiting, "clear did not wait on the balance lock: {body}");
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "ACCOUNT_BALANCE_SNAPSHOT_CONFLICT");
    let (status, body) = request_json(
        app,
        "/api/data/clear/transactions".into(),
        user,
        json!({"password": password}),
    )
    .await?;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body["message"]
        .as_str()
        .unwrap()
        .contains("no verified opening balance"));
    let still_exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM bills WHERE id=$1 AND NOT is_deleted)")
            .bind(bill)
            .fetch_one(&db.pool)
            .await?;
    assert!(still_exists);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn account_profile_update_preserves_ledger_fields() -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres("account_profile_patch").await?;
    let user_id =
        insert_user_with_password(&db.pool, "account-profile-patch", "test-password").await?;
    let account_id = insert_account(&db.pool, user_id, "USD wallet").await?;
    sqlx::query(
        r#"UPDATE accounts SET account_type = '1', currency = 'USD', balance_cents = 12895,
           display_order = 7, metadata = '{"initial_balance_cents":12345,"color":"blue"}'
           WHERE id = $1"#,
    )
    .bind(account_id)
    .execute(&db.pool)
    .await?;
    let app = taxonomy_runtime_router().with_state(state_for_database(&db.db_name)?);
    let path = format!("/api/accounts/{account_id}");

    for (body, name, active) in [
        (json!({"name": "Travel wallet"}), "Travel wallet", true),
        (json!({"hidden": true}), "Travel wallet", false),
        (json!({"hidden": false}), "Travel wallet", true),
    ] {
        let (status, response) =
            request_with_method(app.clone(), Method::PUT, path.clone(), user_id, body).await?;
        assert_eq!(status, StatusCode::OK, "{response}");
        let row = sqlx::query("SELECT * FROM accounts WHERE id = $1")
            .bind(account_id)
            .fetch_one(&db.pool)
            .await?;
        assert_eq!(row.try_get::<String, _>("name")?, name);
        assert_eq!(row.try_get::<String, _>("account_type")?, "1");
        assert_eq!(row.try_get::<String, _>("currency")?, "USD");
        assert_eq!(row.try_get::<i64, _>("balance_cents")?, 12895);
        assert_eq!(row.try_get::<i32, _>("display_order")?, 7);
        assert_eq!(row.try_get::<bool, _>("is_active")?, active);
        assert_eq!(
            row.try_get::<Value, _>("metadata")?,
            json!({"initial_balance_cents":12345,"color":"blue"})
        );
    }
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn account_parent_and_child_edits_are_atomic_and_scoped() -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres("account_child_patch").await?;
    let user_id =
        insert_user_with_password(&db.pool, "account-child-owner", "test-password").await?;
    let other_id =
        insert_user_with_password(&db.pool, "account-child-other", "test-password").await?;
    let foreign = insert_account(&db.pool, other_id, "Foreign wallet").await?;
    let unrelated = insert_account(&db.pool, user_id, "Another wallet").await?;
    let app = taxonomy_runtime_router().with_state(state_for_database(&db.db_name)?);
    let (status, body) = request_json(app.clone(), "/api/accounts".into(), user_id, json!({
        "name":"Parent", "type":2, "category":1,
        "subAccounts":[{"name":"USD child", "type":1, "category":1, "currency":"USD", "balanceCents":12345}]
    })).await?;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let parent = body["result"]["id"].as_str().expect("parent id");
    let child = body["result"]["subAccounts"][0]["id"]
        .as_str()
        .expect("child id");
    let path = format!("/api/accounts/{parent}");

    // This rename executes before a duplicate name causes the second SQL write to fail.
    let rejected = [
        json!([{"id":child,"name":"Should roll back"},{"id":"0","name":"Another wallet","currency":"USD","balanceCents":0}]),
        json!([{"id":child,"name":"Should roll back"},{"id":foreign,"name":"Outside user"}]),
        json!([{"id":child,"name":"Should roll back"},{"id":unrelated,"name":"Outside parent"}]),
        json!([{"id":child,"name":"Should roll back"},{"id":child,"name":"Duplicate id"}]),
    ];
    for sub_accounts in rejected {
        let (status, response) = request_with_method(
            app.clone(),
            Method::PUT,
            path.clone(),
            user_id,
            json!({"name":"Should roll back", "subAccounts":sub_accounts}),
        )
        .await?;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
        let (status, response) =
            request_with_method(app.clone(), Method::GET, path.clone(), user_id, Value::Null)
                .await?;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(response["result"]["name"], "Parent");
        assert_eq!(response["result"]["subAccounts"][0]["name"], "USD child");
        assert_eq!(
            response["result"]["subAccounts"].as_array().unwrap().len(),
            1
        );
    }
    let (status, response) = request_with_method(
        app.clone(),
        Method::PUT,
        path.clone(),
        other_id,
        json!({"name":"Outside user"}),
    )
    .await?;
    assert_eq!(status, StatusCode::NOT_FOUND, "{response}");
    let (status, response) = request_with_method(app.clone(), Method::PUT, path, user_id,
        json!({"name":"Renamed parent", "subAccounts":[{"id":child,"name":"Renamed child", "type":1, "color":"blue"},
            {"id":"0","name":"Added child", "currency":"EUR", "balanceCents":0}]})).await?;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(response["result"]["name"], "Renamed parent");
    let children = response["result"]["subAccounts"].as_array().unwrap();
    assert_eq!(children.len(), 2);
    for (name, currency, cents) in [("Renamed child", "USD", 12345), ("Added child", "EUR", 0)] {
        let saved = children
            .iter()
            .find(|a| a["name"] == name)
            .expect("saved child");
        assert_eq!(saved["parentId"], parent);
        assert_eq!(saved["currency"], currency);
        assert_eq!(saved["balanceCents"], cents);
        let opening: i64 = sqlx::query_scalar(
            "SELECT (metadata->>'initial_balance_cents')::BIGINT FROM accounts WHERE id = $1",
        )
        .bind(saved["id"].as_str().unwrap().parse::<i64>()?)
        .fetch_one(&db.pool)
        .await?;
        assert_eq!(opening, cents);
    }
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn account_profile_accepts_explicit_metadata_and_rejects_bad_updates(
) -> Result<(), Box<dyn Error>> {
    let db = required_isolated_postgres("account_profile_validation").await?;
    let user =
        insert_user_with_password(&db.pool, "account-profile-validation", "test-password").await?;
    let account = insert_account(&db.pool, user, "Original").await?;
    insert_account(&db.pool, user, "Duplicate").await?;
    let app = taxonomy_runtime_router().with_state(state_for_database(&db.db_name)?);
    let path = format!("/api/accounts/{account}");
    for invalid in [
        json!([]),
        json!({}),
        json!({"name":"  "}),
        json!({"name":"Duplicate"}),
        json!({"hidden":null}),
        json!({"visible":"yes"}),
        json!({"hidden":true,"visible":true}),
        json!({"displayOrder":0,"display_order":1}),
        json!({"displayOrder":2147483648_i64}),
        json!({"type":8}),
        json!({"color":25}),
        json!({"creditCardStatementDate":32}),
        json!({"balanceCents":0}),
        json!({"balanceCents":18.49}),
        json!({"initial_balance_cents":0}),
        json!({"currency":"USD"}),
        json!({"parentId":"5"}),
        json!({"subAccounts":null}),
        json!({"subAccounts":[null]}),
        json!({"subAccounts":[{"id":-1}]}),
        json!({"subAccounts":[{"id":0,"subAccounts":[]}]}),
        json!({"subAccounts":[{"id":0,"type":2}]}),
    ] {
        let (status, response) = request_with_method(
            app.clone(),
            Method::PUT,
            path.clone(),
            user,
            invalid.clone(),
        )
        .await?;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid} -> {response}");
    }
    let version: i64 = sqlx::query_scalar("SELECT version FROM accounts WHERE id=$1")
        .bind(account)
        .fetch_one(&db.pool)
        .await?;
    assert_eq!(version, 1);
    let (status, response) = request_with_method(
        app.clone(),
        Method::PUT,
        path.clone(),
        user,
        json!({"subAccounts":[]}),
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "{response}");
    let (status, response) = request_with_method(
        app.clone(),
        Method::PUT,
        path.clone(),
        user,
        json!({"creditCardStatementDate":null}),
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert!(response["result"]["creditCardStatementDate"].is_null());
    let (status, response) = request_with_method(app.clone(), Method::PUT, path, user, json!({
        "name":"  Original  ", "hidden":false,"visible":true,"type":1,"displayOrder":0,"display_order":"0",
        "comment":"", "icon":"", "color":"green", "category":2,"credit_card_statement_date":12
    })).await?;
    assert_eq!(status, StatusCode::OK, "{response}");
    let r = &response["result"];
    assert_eq!(r["name"], "Original");
    assert_eq!(r["displayOrder"], 0);
    assert_eq!(r["hidden"], false);
    assert_eq!(r["comment"], "");
    assert_eq!(r["color"], "green");
    assert_eq!(r["creditCardStatementDate"], 12);
    let version: i64 = sqlx::query_scalar("SELECT version FROM accounts WHERE id=$1")
        .bind(account)
        .fetch_one(&db.pool)
        .await?;
    assert_eq!(version, 3);
    db.cleanup().await?;
    Ok(())
}

async fn request_json(
    app: axum::Router,
    path: String,
    user_id: i64,
    payload: Value,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    request_with_method(app, Method::POST, path, user_id, payload).await
}

async fn request_with_method(
    app: axum::Router,
    method: Method,
    path: String,
    user_id: i64,
    payload: Value,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header("x-user-id", user_id.to_string())
        .header("x-bill-analyser-trusted-user-secret", TRUST_SECRET)
        .header("user-agent", "account-sensitive-operation-contract")
        .body(Body::from(serde_json::to_vec(&payload)?))?;
    let response = app.oneshot(request).await?;
    let status = response.status();
    let body = serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)?;
    Ok((status, body))
}

async fn required_isolated_postgres(
    prefix: &str,
) -> Result<postgres_test_support::IsolatedPostgres, Box<dyn Error>> {
    postgres_test_support::isolated_postgres_database(prefix)
        .await?
        .ok_or_else(|| {
            "BILL_ANALYSER_TEST_POSTGRES_URL is required for account sensitive operation tests"
                .into()
        })
}

fn rerun_without_operation_password_env_if_configured(
    test_name: &str,
) -> Result<bool, Box<dyn Error>> {
    if std::env::var(OPERATION_PASSWORD_ENV)
        .ok()
        .is_none_or(|value| value.is_empty())
    {
        return Ok(false);
    }

    let status = Command::new(std::env::current_exe()?)
        .arg("--exact")
        .arg(test_name)
        .arg("--nocapture")
        .env_remove(OPERATION_PASSWORD_ENV)
        .status()?;
    if !status.success() {
        return Err(format!(
            "account operation contract child process failed for {test_name}: {status}"
        )
        .into());
    }
    Ok(true)
}

fn rerun_with_operation_password_env(
    test_name: &str,
    operation_password: &str,
) -> Result<bool, Box<dyn Error>> {
    if std::env::var(OPERATION_PASSWORD_CHILD_MARKER).as_deref() == Ok("1") {
        return Ok(false);
    }

    let status = Command::new(std::env::current_exe()?)
        .arg("--exact")
        .arg(test_name)
        .arg("--nocapture")
        .env(OPERATION_PASSWORD_ENV, operation_password)
        .env(OPERATION_PASSWORD_CHILD_MARKER, "1")
        .status()?;
    if !status.success() {
        return Err(format!(
            "account operation contract child process failed for {test_name}: {status}"
        )
        .into());
    }
    Ok(true)
}

fn state_for_database(database: &str) -> Result<HttpAppState, Box<dyn Error>> {
    let base_url = std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?;
    let mut url = url::Url::parse(&base_url)?;
    url.set_path(&format!("/{database}"));
    let config = HttpShellConfig::new("", Duration::from_secs(2), 1024 * 1024)?
        .with_postgres_url(url.to_string())?
        .with_auth_jwt_secret("account-sensitive-operation-contract-jwt-secret")
        .with_trusted_user_header_secret(TRUST_SECRET);
    Ok(HttpAppState::new(config)?)
}

async fn insert_user_with_password(
    pool: &PostgresPool,
    username: &str,
    password: &str,
) -> Result<i64, Box<dyn Error>> {
    let password_hash = bcrypt::hash(password, bcrypt::DEFAULT_COST)?;
    Ok(sqlx::query(
        "INSERT INTO users (username, email, password_hash) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(username)
    .bind(format!("{username}@example.test"))
    .bind(password_hash)
    .fetch_one(pool)
    .await?
    .try_get("id")?)
}

async fn insert_account(
    pool: &PostgresPool,
    user_id: i64,
    name: &str,
) -> Result<i64, Box<dyn Error>> {
    Ok(sqlx::query(
        "INSERT INTO accounts (user_id, name, account_type, currency, metadata) VALUES ($1, $2, 'cash', 'CNY', jsonb_build_object('initial_balance_cents',0)) RETURNING id",
    )
    .bind(user_id)
    .bind(name)
    .fetch_one(pool)
    .await?
    .try_get("id")?)
}

async fn insert_bill(
    pool: &PostgresPool,
    user_id: i64,
    account_id: i64,
) -> Result<i64, Box<dyn Error>> {
    Ok(sqlx::query(
        r#"
        INSERT INTO bills (
            user_id, occurred_at, direction, transaction_type, amount_cents,
            account_id, source_account_id, description, source_hash, standard_payload
        )
        VALUES ($1, now(), 'expense', 'expense', 100, $2, $2, $3, $4, '{}'::jsonb)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(account_id)
    .bind("account-sensitive-operation-contract")
    .bind(format!("account-sensitive-{user_id}-{account_id}"))
    .fetch_one(pool)
    .await?
    .try_get("id")?)
}
