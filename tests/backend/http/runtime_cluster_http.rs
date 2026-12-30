use axum::{
    body::{to_bytes, Body},
    extract::State,
    http::Request,
    middleware,
    routing::post,
    Extension, Json, Router,
};
use bill_analyser_core::UserId;
use bill_analyser_db::runtime_cluster::{activate_cluster_node, fence_cluster_node};
use bill_analyser_http::{
    build_router,
    runtime_cluster::{guarded_json_write_path, runtime_cluster_router, write_guard_middleware},
    AuthenticatedUser, HttpAppState, HttpShellConfig,
};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tower::ServiceExt;
#[path = "../db/postgres_test_support.rs"]
mod postgres_test_support;

#[test]
fn guarded_json_write_paths_preserve_receipt_boundaries() {
    for (path, guarded) in [
        ("/api/bills", true),
        ("/api/bills/42", true),
        ("/api/accounts", true),
        ("/api/categories", true),
        ("/api/tags", true),
        ("/api/budgets", true),
        ("/api/templates", true),
        ("/api/investments", true),
        ("/api/category-rules", true),
        ("/api/account-rules", true),
        ("/api/bill", false),
        ("/api/bill/42", false),
        ("/api/bills-extra", false),
        ("/api/category-ruleset", false),
        ("/api/bills/import", false),
        ("/api/bills/import/v2/confirm", false),
        ("/api/bills/imported", false),
        ("/api/profile", false),
    ] {
        assert_eq!(guarded_json_write_path(path), guarded, "{path}");
    }
}

async fn call(
    app: &Router,
    method: &str,
    path: &str,
    key: Option<&str>,
    body: Value,
) -> Result<(u16, Value), Box<dyn std::error::Error>> {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(key) = key {
        req = req.header("idempotency-key", key);
    }
    let response = app
        .clone()
        .oneshot(req.body(Body::from(body.to_string()))?)
        .await?;
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
    let payload = serde_json::from_slice(&bytes).map_err(|error| {
        format!(
            "{method} {path} HTTP {status} invalid fixture JSON: {error}; body={}",
            String::from_utf8_lossy(&bytes)
        )
    })?;
    Ok((status, payload))
}
#[tokio::test]
async fn same_ledger_write_fence_and_idempotency_middleware_protect_real_postgres(
) -> Result<(), Box<dyn std::error::Error>> {
    let db = postgres_test_support::isolated_postgres_database("cluster_http")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('cluster-http') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let mut url = url::Url::parse(&std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?)?;
    url.set_path(&db.db_name);
    let state = HttpAppState::new(
        HttpShellConfig::default()
            .with_postgres_url(url.to_string())?
            .with_auth_jwt_secret("test-cluster-jwt"),
    )?;
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let app = Router::new()
        .merge(runtime_cluster_router())
        .route(
            "/api/bills",
            post(move |State(_): State<HttpAppState>| {
                let counter = counter.clone();
                async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    Json(json!({"success":true,"result":{"id":"one"}}))
                }
            }),
        )
        .layer(middleware::from_fn_with_state(
            state.clone(),
            write_guard_middleware,
        ))
        .layer(Extension(AuthenticatedUser {
            user_id: UserId::new(user as u64)?,
            session_id: None,
        }))
        .with_state(state.clone());
    let key = "fixture-operation-00001";
    assert_eq!(
        call(&app, "POST", "/api/bills", Some("short"), json!({}))
            .await?
            .0,
        400
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/bills",
            Some("oversized-key-00001"),
            json!({"data":"x".repeat(128*1024)})
        )
        .await?
        .0,
        413
    );
    assert_eq!(
        call(&app, "POST", "/api/bills", Some(key), json!({"amount":100}))
            .await?
            .0,
        200
    );
    assert_eq!(
        call(&app, "POST", "/api/bills", Some(key), json!({"amount":100}))
            .await?
            .0,
        200
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        call(&app, "POST", "/api/bills", Some(key), json!({"amount":200}))
            .await?
            .0,
        409
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let (_, receipt) = call(
        &app,
        "GET",
        &format!("/api/system/write-operations/{key}"),
        None,
        Value::Null,
    )
    .await?;
    assert_eq!(receipt["result"]["state"], "completed");
    assert_eq!(receipt["result"]["reviewed"], false);
    assert!(receipt["result"]["receipt"].get("response").is_none());
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/system/write-operations/short",
            None,
            Value::Null
        )
        .await?
        .0,
        400
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/system/write-operations/short/review",
            None,
            json!({})
        )
        .await?
        .0,
        400
    );
    let pending = "fixture-pending-00001";
    bill_analyser_db::runtime_cluster::begin_write_operation(
        &db.pool,
        &bill_analyser_db::runtime_cluster::WriteOperationDraft {
            user_id: user,
            key: pending,
            fingerprint: "synthetic",
            method: "POST",
            path: "/api/bills",
        },
    )
    .await?;
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/system/write-operations",
            None,
            Value::Null
        )
        .await?
        .1["result"],
        json!([pending])
    );
    let (_, pending_before) = call(
        &app,
        "GET",
        &format!("/api/system/write-operations/{pending}"),
        None,
        Value::Null,
    )
    .await?;
    assert_eq!(pending_before["result"]["state"], "pending");
    assert_eq!(pending_before["result"]["reviewed"], false);
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("/api/system/write-operations/{pending}/review"),
            None,
            json!({})
        )
        .await?
        .0,
        200
    );
    let (_, pending_after) = call(
        &app,
        "GET",
        &format!("/api/system/write-operations/{pending}"),
        None,
        Value::Null,
    )
    .await?;
    assert_eq!(pending_after["result"]["state"], "pending");
    assert_eq!(pending_after["result"]["reviewed"], true);
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/system/write-operations",
            None,
            Value::Null
        )
        .await?
        .1["result"],
        json!([])
    );
    let (_, not_found) = call(
        &app,
        "GET",
        "/api/system/write-operations/fixture-not-found-0001",
        None,
        Value::Null,
    )
    .await?;
    assert_eq!(not_found["result"]["state"], "not-found");
    assert_eq!(not_found["result"]["reviewed"], false);
    let (missing_review_status, missing_review_body) = call(
        &app,
        "POST",
        "/api/system/write-operations/fixture-not-found-0001/review",
        None,
        json!({}),
    )
    .await?;
    assert_eq!(missing_review_status, 404);
    assert_eq!(missing_review_body["success"], false);
    assert_eq!(missing_review_body["outcome"], "not-found");
    let root = build_router(state);
    let (_, cluster) = call(&root, "GET", "/api/system/cluster", None, Value::Null).await?;
    assert_eq!(cluster["result"]["writable"], true);
    activate_cluster_node(&db.pool, "primary", 1, true).await?;
    assert_eq!(
        call(&app, "POST", "/api/bills", None, json!({})).await?.0,
        503
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let active_state = HttpAppState::new(
        HttpShellConfig::default()
            .with_postgres_url(url.to_string())?
            .with_auth_jwt_secret("test-cluster-jwt")
            .with_node_id("primary"),
    )?;
    let active = build_router(active_state);
    let (_, cluster) = call(&active, "GET", "/api/system/cluster", None, Value::Null).await?;
    assert_eq!(cluster["result"]["writable"], true);
    fence_cluster_node(&db.pool, 2).await?;
    assert_eq!(
        call(&active, "POST", "/api/auth/login", None, json!({}))
            .await?
            .0,
        503
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn receipts_fail_closed_for_missing_storage_invalid_identity_and_uncached_results(
) -> Result<(), Box<dyn std::error::Error>> {
    use bill_analyser_db::runtime_cluster::{begin_write_operation, WriteOperationDraft};
    let db = postgres_test_support::isolated_postgres_database("cluster_errors")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('cluster-errors') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let mut url = url::Url::parse(&std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?)?;
    url.set_path(&db.db_name);
    let state = HttpAppState::new(HttpShellConfig::default().with_postgres_url(url.to_string())?)?;
    let pool = db.pool.clone();
    let app = Router::new()
        .merge(runtime_cluster_router())
        .route(
            "/api/accounts",
            post(|| async { Json(json!({"blob":"x".repeat(270000)})) }),
        )
        .route(
            "/api/tags",
            post(move || {
                let pool = pool.clone();
                async move {
                    sqlx::query("DELETE FROM http_write_operations")
                        .execute(&pool)
                        .await
                        .unwrap();
                    Json(json!({"success":true}))
                }
            }),
        )
        .layer(middleware::from_fn_with_state(
            state.clone(),
            write_guard_middleware,
        ))
        .layer(Extension(AuthenticatedUser {
            user_id: UserId::new(user as u64)?,
            session_id: None,
        }))
        .with_state(state.clone());
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/accounts",
            Some("uncached-operation-01"),
            json!({})
        )
        .await?
        .0,
        200
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/accounts",
            Some("uncached-operation-01"),
            json!({})
        )
        .await?
        .0,
        409
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/tags",
            Some("missing-receipt-0001"),
            json!({})
        )
        .await?
        .1["outcome"],
        "pending"
    );
    begin_write_operation(
        &db.pool,
        &WriteOperationDraft {
            user_id: user,
            key: "pending-fixture-0001",
            fingerprint: "other",
            method: "POST",
            path: "/api/accounts",
        },
    )
    .await?;
    let invalid = runtime_cluster_router()
        .layer(Extension(AuthenticatedUser {
            user_id: UserId::new(u64::MAX)?,
            session_id: None,
        }))
        .with_state(state.clone());
    for (method, path) in [
        ("GET", "/api/system/write-operations"),
        ("GET", "/api/system/write-operations/pending-fixture-0001"),
        (
            "POST",
            "/api/system/write-operations/pending-fixture-0001/review",
        ),
    ] {
        assert_eq!(call(&invalid, method, path, None, json!({})).await?.0, 401);
    }
    let no_auth = Router::new()
        .route("/api/accounts", post(|| async { Json(json!({})) }))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            write_guard_middleware,
        ))
        .with_state(state.clone());
    assert_eq!(
        call(
            &no_auth,
            "POST",
            "/api/accounts",
            Some("unauthorized-key-01"),
            json!({})
        )
        .await?
        .0,
        401
    );
    sqlx::query("ALTER TABLE http_write_operations RENAME TO unavailable_receipts")
        .execute(&db.pool)
        .await?;
    for (method, path) in [
        ("GET", "/api/system/write-operations"),
        ("GET", "/api/system/write-operations/pending-fixture-0001"),
        (
            "POST",
            "/api/system/write-operations/pending-fixture-0001/review",
        ),
        ("POST", "/api/accounts"),
    ] {
        assert_eq!(
            call(&app, method, path, Some("unavailable-key-0001"), json!({}))
                .await?
                .0,
            503
        );
    }
    sqlx::query("ALTER TABLE runtime_cluster_control RENAME TO unavailable_cluster")
        .execute(&db.pool)
        .await?;
    assert_eq!(
        call(&app, "GET", "/api/system/cluster", None, Value::Null)
            .await?
            .0,
        503
    );
    assert_eq!(
        call(&app, "POST", "/api/accounts", None, json!({}))
            .await?
            .0,
        503
    );
    let unavailable = HttpAppState::new(HttpShellConfig {
        postgres_url: None,
        ..HttpShellConfig::default()
    })?;
    let missing = runtime_cluster_router()
        .layer(middleware::from_fn_with_state(
            unavailable.clone(),
            write_guard_middleware,
        ))
        .layer(Extension(AuthenticatedUser {
            user_id: UserId::new(user as u64)?,
            session_id: None,
        }))
        .with_state(unavailable.clone());
    for (method, path) in [
        ("GET", "/api/system/cluster"),
        ("GET", "/api/system/write-operations"),
        ("GET", "/api/system/write-operations/pending-fixture-0001"),
        (
            "POST",
            "/api/system/write-operations/pending-fixture-0001/review",
        ),
    ] {
        assert_eq!(call(&missing, method, path, None, json!({})).await?.0, 503);
    }
    let missing_read = runtime_cluster_router()
        .layer(Extension(AuthenticatedUser {
            user_id: UserId::new(user as u64)?,
            session_id: None,
        }))
        .with_state(unavailable);
    assert_eq!(
        call(
            &missing_read,
            "POST",
            "/api/system/write-operations/pending-fixture-0001/review",
            None,
            json!({})
        )
        .await?
        .0,
        503
    );
    db.cleanup().await?;
    Ok(())
}
