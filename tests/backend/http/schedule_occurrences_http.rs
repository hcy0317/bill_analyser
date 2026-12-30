use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use bill_analyser_http::{taxonomy_routes::taxonomy_runtime_router, HttpAppState, HttpShellConfig};
use serde_json::{json, Value};
use std::{error::Error, time::Duration};
use tower::ServiceExt;
#[path = "../db/postgres_test_support.rs"]
mod postgres_test_support;

async fn call(
    app: &Router,
    user: Option<i64>,
    method: &str,
    path: &str,
    body: Value,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(user) = user {
        builder = builder
            .header("x-user-id", user.to_string())
            .header("x-bill-analyser-trusted-user-secret", "schedule-http-test");
    }
    let response = app
        .clone()
        .oneshot(builder.body(Body::from(body.to_string()))?)
        .await?;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
    Ok((
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    ))
}

#[tokio::test]
async fn actual_bill_allocation_routes_are_scoped_versioned_and_do_not_create_transactions(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("schedule_match_http")
        .await?
        .ok_or("database required")?;
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(username) VALUES('schedule-match-http') RETURNING id",
    )
    .fetch_one(&db.pool)
    .await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'cash','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let period:i64=sqlx::query_scalar("INSERT INTO schedule_occurrences(user_id,plan_identity,occurrence_date,expected_date,amount_cents,template_snapshot) VALUES($1,1,'2026-10-01','2026-10-01',10000,$2) RETURNING id").bind(user).bind(json!({"type":"3","sourceCurrency":"CNY","sourceAccountId":account.to_string()})).fetch_one(&db.pool).await?;
    let bill:i64=sqlx::query_scalar("INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id) VALUES($1,'2026-10-02Z',-6000,'expense','expense',$2) RETURNING id").bind(user).bind(account).fetch_one(&db.pool).await?;
    let mut url = url::Url::parse(&std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?)?;
    url.set_path(&format!("/{}", db.db_name));
    let config = HttpShellConfig::new("", Duration::from_secs(2), 1024 * 1024)?
        .with_postgres_url(url.to_string())?
        .with_trusted_user_header_secret("schedule-http-test");
    let app = taxonomy_runtime_router().with_state(HttpAppState::new(config)?);
    let root = format!("/api/templates/occurrences/{period}/matches");
    let candidates = format!("/api/templates/occurrences/{period}/bills");
    for path in [&root, &candidates] {
        assert_eq!(
            call(&app, None, "GET", path, Value::Null).await?.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            call(&app, Some(user + 1), "GET", path, Value::Null)
                .await?
                .0,
            StatusCode::NOT_FOUND
        );
    }
    let list = call(&app, Some(user), "GET", &candidates, Value::Null).await?;
    assert_eq!(list.1["result"]["items"][0]["availableAmountCents"], 6000);
    assert_eq!(list.1["result"]["items"][0]["paymentEligible"], true);
    let payload = json!({"operationKey":"http-actual-link","expectedVersion":1,"billId":bill,"expectedBillVersion":1,"amountCents":6000,"effect":"payment"});
    assert_eq!(
        call(&app, None, "POST", &root, payload.clone()).await?.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&app, Some(user), "POST", &root, json!({"billId":bill}))
            .await?
            .0,
        StatusCode::PRECONDITION_REQUIRED
    );
    let linked = call(&app, Some(user), "POST", &root, payload.clone()).await?;
    assert_eq!(linked.0, StatusCode::OK, "{}", linked.1);
    assert_eq!(linked.1["result"]["amounts"]["remainingAmountCents"], 4000);
    assert_eq!(
        call(&app, Some(user), "POST", &root, payload.clone())
            .await?
            .1["result"]["version"],
        2
    );
    let mut stale = payload.clone();
    stale["operationKey"] = json!("http-stale");
    assert_eq!(
        call(&app, Some(user), "POST", &root, stale).await?.0,
        StatusCode::CONFLICT
    );
    let undo = format!("{root}/{}", linked.1["result"]["matches"][0]["id"]);
    assert_eq!(
        call(&app, None, "DELETE", &undo, json!({"expectedVersion":2}))
            .await?
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&app, Some(user), "DELETE", &undo, json!({})).await?.0,
        StatusCode::PRECONDITION_REQUIRED
    );
    assert_eq!(
        call(
            &app,
            Some(user),
            "DELETE",
            &undo,
            json!({"expectedVersion":2})
        )
        .await?
        .1["result"]["amounts"]["remainingAmountCents"],
        10000
    );
    assert_eq!(
        call(&app, Some(user), "POST", &root, payload).await?.1["result"]["version"],
        3
    );
    for path in [
        format!("{root}?offset=-1"),
        format!("{root}?offset=bad"),
        format!("{candidates}?billId=-1"),
        format!("{candidates}?unknown=true"),
    ] {
        assert_eq!(
            call(&app, Some(user), "GET", &path, Value::Null).await?.0,
            StatusCode::BAD_REQUEST
        );
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bills")
        .fetch_one(&db.pool)
        .await?;
    assert_eq!(count, 1);
    drop(app);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn occurrence_routes_enforce_auth_versions_and_no_formal_writes() -> Result<(), Box<dyn Error>>
{
    let db = postgres_test_support::isolated_postgres_database("schedule_http")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('schedule-http') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    sqlx::query("INSERT INTO transaction_templates(user_id,template_type,name,scheduled_frequency,scheduled_start_date,source_amount_minor_units) VALUES($1,2,'Rent','daily',CURRENT_DATE::text,12345)").bind(user).execute(&db.pool).await?;
    let mut url = url::Url::parse(&std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?)?;
    url.set_path(&format!("/{}", db.db_name));
    let config = HttpShellConfig::new("", Duration::from_secs(2), 1024 * 1024)?
        .with_postgres_url(url.to_string())?
        .with_trusted_user_header_secret("schedule-http-test");
    let app = taxonomy_runtime_router().with_state(HttpAppState::new(config)?);
    let root = "/api/templates/occurrences";
    for (method, path, body) in [
        ("GET", root, json!(null)),
        ("POST", "/api/templates/occurrences/discover", json!({})),
        (
            "PUT",
            "/api/templates/occurrences/1",
            json!({"expectedVersion":1,"status":"skipped"}),
        ),
    ] {
        assert_eq!(
            call(&app, None, method, path, body).await?.0,
            StatusCode::UNAUTHORIZED
        );
    }
    let discovered = call(
        &app,
        Some(user),
        "POST",
        "/api/templates/occurrences/discover",
        json!({}),
    )
    .await?;
    assert_eq!(discovered.0, StatusCode::OK, "{}", discovered.1);
    assert_eq!(discovered.1["result"]["created"], 1);
    assert_eq!(
        call(
            &app,
            Some(user),
            "POST",
            "/api/templates/occurrences/discover",
            json!({})
        )
        .await?
        .1["result"]["created"],
        0
    );
    let items = call(&app, Some(user), "GET", root, Value::Null).await?.1;
    let first = &items["result"][0];
    assert_eq!(first["amountCents"], 12345);
    let path = format!("{root}/{}", first["id"]);
    assert_eq!(
        call(
            &app,
            Some(user + 1),
            "PUT",
            &path,
            json!({"expectedVersion":1,"status":"skipped"})
        )
        .await?
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, Some(user), "PUT", &path, json!({"status":"skipped"}))
            .await?
            .0,
        StatusCode::PRECONDITION_REQUIRED
    );
    assert_eq!(
        call(
            &app,
            Some(user),
            "PUT",
            &path,
            json!({"expectedVersion":1,"amountCents":12000,"status":"to_match"})
        )
        .await?
        .0,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &app,
            Some(user),
            "PUT",
            &path,
            json!({"expectedVersion":1,"status":"skipped"})
        )
        .await?
        .0,
        StatusCode::CONFLICT
    );
    for payload in [
        json!({"expectedVersion":2,"status":"paid"}),
        json!({"expectedVersion":2,"amountCents":-1}),
        json!({"expectedVersion":2,"amountCents":1.2}),
        json!({"expectedVersion":2,"unknown":true}),
    ] {
        assert_eq!(
            call(&app, Some(user), "PUT", &path, payload).await?.0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        call(
            &app,
            Some(user),
            "GET",
            "/api/templates/occurrences?limit=0",
            Value::Null
        )
        .await?
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(
            &app,
            Some(user),
            "POST",
            "/api/templates/occurrences/discover",
            json!({"afterTemplateId":-1})
        )
        .await?
        .0,
        StatusCode::BAD_REQUEST
    );
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bills")
        .fetch_one(&db.pool)
        .await?;
    assert_eq!(count, 0);
    drop(app);
    db.cleanup().await?;
    Ok(())
}
