use std::{error::Error, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use bill_analyser_http::{statistics_runtime_router, HttpAppState, HttpShellConfig};
use serde_json::{json, Value};
use tower::ServiceExt;

#[path = "../db/postgres_test_support.rs"]
mod postgres_test_support;

const SECRET: &str = "investment-http-test-secret";
const ROOT: &str = "/api/statistics/investment-scopes";

async fn request(
    app: &Router,
    user: Option<i64>,
    method: &str,
    path: &str,
    value: Value,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(user) = user {
        builder = builder
            .header("x-user-id", user.to_string())
            .header("x-bill-analyser-trusted-user-secret", SECRET);
    }
    let response = app
        .clone()
        .oneshot(builder.body(Body::from(value.to_string()))?)
        .await?;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
    Ok((
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    ))
}

#[tokio::test]
async fn investment_rest_preserves_minor_units_auth_scope_and_snapshot_conflicts(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("investment_http")
        .await?
        .ok_or("isolated PostgreSQL test database is required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users (username) VALUES ('investment-http') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let other: i64 = sqlx::query_scalar(
        "INSERT INTO users (username) VALUES ('investment-http-other') RETURNING id",
    )
    .fetch_one(&db.pool)
    .await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (user_id,name,currency) VALUES ($1,'投资','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let mut url = url::Url::parse(&std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?)?;
    url.set_path(&format!("/{}", db.db_name));
    let config = HttpShellConfig::new("", Duration::from_secs(2), 1024 * 1024)?
        .with_postgres_url(url.to_string())?
        .with_trusted_user_header_secret(SECRET);
    let app = statistics_runtime_router().with_state(HttpAppState::new(config)?);
    assert_eq!(
        request(&app, None, "GET", ROOT, Value::Null).await?.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, created) = request(
        &app,
        Some(user),
        "POST",
        ROOT,
        json!({
            "name":"组合", "accountIds":[account], "currency":"CNY", "startTime":1735689600_i64
        }),
    )
    .await?;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["result"]["id"].as_i64().ok_or("scope id")?;
    let report_path = format!("{ROOT}/{id}/report?endTime=1735862400");
    assert_eq!(
        request(&app, Some(other), "GET", &report_path, Value::Null)
            .await?
            .0,
        StatusCode::NOT_FOUND
    );
    let (status, report) = request(&app, Some(user), "GET", &report_path, Value::Null).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(report["result"]["summary"]["profitMinorUnits"], Value::Null);
    for (time, amount) in [(1735689600_i64, 0), (1735862400_i64, 12345)] {
        let path = format!("{ROOT}/{id}/snapshots");
        let payload =
            json!({"asOfTime":time,"totalAssetsMinorUnits":amount,"expectedVersion":null});
        assert_eq!(
            request(&app, Some(user), "PUT", &path, payload.clone())
                .await?
                .0,
            StatusCode::OK
        );
        assert_eq!(
            request(&app, Some(user), "PUT", &path, payload).await?.0,
            StatusCode::CONFLICT
        );
    }
    let (_, report) = request(&app, Some(user), "GET", &report_path, Value::Null).await?;
    assert_eq!(
        report["result"]["summary"]["profitMinorUnits"], 12345,
        "HTTP retains integer minor units"
    );
    let invalid = request(
        &app,
        Some(user),
        "GET",
        &format!("{ROOT}/{id}/report?endTime=1"),
        Value::Null,
    )
    .await?;
    assert_eq!(invalid.0, StatusCode::BAD_REQUEST);
    let (_, list) = request(&app, Some(user), "GET", ROOT, Value::Null).await?;
    assert_eq!(list["result"].as_array().unwrap().len(), 1);
    let outside: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (user_id,name,currency) VALUES ($1,'银行','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let fee: i64 = sqlx::query_scalar("INSERT INTO bills (user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id) VALUES ($1,to_timestamp(1735776000),2000,'expense','expense',$2) RETURNING id")
        .bind(user).bind(outside).fetch_one(&db.pool).await?;
    let routes = [
        (
            "POST",
            ROOT.to_owned(),
            json!({"name":"new","accountIds":[account],"currency":"CNY","startTime":1735689600_i64}),
        ),
        ("GET", report_path.clone(), Value::Null),
        (
            "PUT",
            format!("{ROOT}/{id}/snapshots"),
            json!({"asOfTime":1735862400_i64,"totalAssetsMinorUnits":0,"expectedVersion":1}),
        ),
        (
            "DELETE",
            format!("{ROOT}/{id}/snapshots/1735862400?expectedVersion=1"),
            Value::Null,
        ),
        (
            "PUT",
            format!("{ROOT}/{id}/fees/{fee}"),
            json!({"alreadyIncluded":true,"expectedVersion":3}),
        ),
        (
            "DELETE",
            format!("{ROOT}/{id}/fees/{fee}?expectedVersion=3"),
            Value::Null,
        ),
        (
            "POST",
            format!("{ROOT}/{id}/close"),
            json!({"expectedVersion":3,"endTime":1735862400_i64,"basisToken":"stale","confirmCompleteCashFlows":true,"confirmZeroOpeningAssets":true,"confirmNoRemainingAssets":true}),
        ),
        (
            "POST",
            format!("{ROOT}/{id}/reopen"),
            json!({"expectedVersion":3}),
        ),
        (
            "DELETE",
            format!("{ROOT}/{id}?expectedVersion=3"),
            Value::Null,
        ),
    ];
    for (method, path, payload) in &routes {
        assert_eq!(
            request(&app, None, method, path, payload.clone()).await?.0,
            StatusCode::UNAUTHORIZED
        );
        if path != ROOT {
            assert_eq!(
                request(&app, Some(other), method, path, payload.clone())
                    .await?
                    .0,
                StatusCode::NOT_FOUND,
                "cross-user {method} {path}"
            );
        }
    }
    assert_eq!(
        request(
            &app,
            Some(user),
            "POST",
            ROOT,
            json!({"name":"bad","accountIds":[],"currency":"CNY","startTime":1735689600_i64})
        )
        .await?
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        request(
            &app,
            Some(user),
            "PUT",
            &format!("{ROOT}/{id}/snapshots"),
            json!({"asOfTime":1735862400_i64,"totalAssetsMinorUnits":0,"expectedVersion":1})
        )
        .await?
        .0,
        StatusCode::OK
    );
    let (_, report) = request(&app, Some(user), "GET", &report_path, Value::Null).await?;
    let version = report["result"]["scope"]["version"].as_i64().unwrap();
    assert_eq!(
        request(
            &app,
            Some(user),
            "PUT",
            &format!("{ROOT}/{id}/fees/{fee}"),
            json!({"alreadyIncluded":false,"expectedVersion":version})
        )
        .await?
        .0,
        StatusCode::OK
    );
    let (_, report) = request(&app, Some(user), "GET", &report_path, Value::Null).await?;
    assert_eq!(report["result"]["summary"]["profitMinorUnits"], -2000);
    let close = json!({"expectedVersion":report["result"]["scope"]["version"],"endTime":1735862400_i64,"basisToken":report["result"]["basisToken"],"confirmCompleteCashFlows":true,"confirmZeroOpeningAssets":true,"confirmNoRemainingAssets":true});
    let (status, closed) = request(
        &app,
        Some(user),
        "POST",
        &format!("{ROOT}/{id}/close"),
        close,
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "{closed}");
    let (status, opened) = request(
        &app,
        Some(user),
        "POST",
        &format!("{ROOT}/{id}/reopen"),
        json!({"expectedVersion":closed["result"]["version"]}),
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    let version = opened["result"]["version"].as_i64().unwrap();
    assert_eq!(
        request(
            &app,
            Some(user),
            "DELETE",
            &format!("{ROOT}/{id}/fees/{fee}?expectedVersion={version}"),
            Value::Null
        )
        .await?
        .0,
        StatusCode::OK
    );
    assert_eq!(
        request(
            &app,
            Some(user),
            "DELETE",
            &format!("{ROOT}/{id}/snapshots/1735862400?expectedVersion=2"),
            Value::Null
        )
        .await?
        .0,
        StatusCode::OK
    );
    let (_, report) = request(&app, Some(user), "GET", &report_path, Value::Null).await?;
    let version = report["result"]["scope"]["version"].as_i64().unwrap();
    assert_eq!(
        request(
            &app,
            Some(user),
            "DELETE",
            &format!("{ROOT}/{id}?expectedVersion={version}"),
            Value::Null
        )
        .await?
        .0,
        StatusCode::OK
    );
    // An isolated missing table verifies the generic database error without exposing SQL details.
    sqlx::query("ALTER TABLE investment_scopes RENAME TO investment_scopes_unavailable")
        .execute(&db.pool)
        .await?;
    let (status, error) = request(&app, Some(user), "GET", ROOT, Value::Null).await?;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!error.to_string().contains("relation"));
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn investment_http_honors_timezone_offset_and_distinguishes_invalid_close_from_conflict(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("investment_http_tz")
        .await?
        .ok_or("isolated PostgreSQL test database is required")?;
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users (username) VALUES ('investment-http-tz') RETURNING id",
    )
    .fetch_one(&db.pool)
    .await?;
    let inside: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (user_id,name,currency) VALUES ($1,'券商','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let outside: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (user_id,name,currency) VALUES ($1,'银行','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let mut url = url::Url::parse(&std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?)?;
    url.set_path(&format!("/{}", db.db_name));
    let config = HttpShellConfig::new("", Duration::from_secs(2), 1024 * 1024)?
        .with_postgres_url(url.to_string())?
        .with_trusted_user_header_secret(SECRET);
    let app = statistics_runtime_router().with_state(HttpAppState::new(config)?);
    let start = 1_735_689_600_i64;
    let end = start + 86_400;
    let (_, created) = request(
        &app,
        Some(user),
        "POST",
        ROOT,
        json!({"name":"时区组合","accountIds":[inside],"currency":"CNY","startTime":start}),
    )
    .await?;
    let id = created["result"]["id"].as_i64().unwrap();
    // Bill occurred 30 minutes before end in UTC+8 -> stored in PG as end - 1800 + 28800.
    let true_utc = end - 1800;
    sqlx::query("INSERT INTO bills (user_id,occurred_at,amount_cents,direction,transaction_type,source_account_id,target_account_id,standard_payload) VALUES ($1,to_timestamp($2),5000,'expense','investment',$3,$4,'{\"destination_amount_cents\":0}')")
        .bind(user).bind((true_utc + 28_800) as f64).bind(outside).bind(inside).execute(&db.pool).await?;

    let req_with_tz = |method: &'static str, path: String, body: Value| {
        let app = app.clone();
        async move {
            let response = app
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(path)
                        .header("content-type", "application/json")
                        .header("x-user-id", user.to_string())
                        .header("x-bill-analyser-trusted-user-secret", SECRET)
                        .header("x-timezone-offset", "480")
                        .body(Body::from(body.to_string()))?,
                )
                .await?;
            let status = response.status();
            let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
            Ok::<_, Box<dyn Error>>((
                status,
                serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null),
            ))
        }
    };
    let (status, rep) = req_with_tz(
        "GET",
        format!("{ROOT}/{id}/report?endTime={end}"),
        Value::Null,
    )
    .await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rep["result"]["billCount"], 1);
    assert_eq!(rep["result"]["movements"][0]["occurredAt"], true_utc);

    // Non-zero end snapshot causes 400 BAD_REQUEST (not 409 CONFLICT) on close.
    let _ = request(
        &app,
        Some(user),
        "PUT",
        &format!("{ROOT}/{id}/snapshots"),
        json!({"asOfTime":end,"totalAssetsMinorUnits":100,"expectedVersion":null}),
    )
    .await?;
    let (_, rep_snap) = req_with_tz(
        "GET",
        format!("{ROOT}/{id}/report?endTime={end}"),
        Value::Null,
    )
    .await?;
    let (status, _) = req_with_tz(
        "POST",
        format!("{ROOT}/{id}/close"),
        json!({
            "expectedVersion": rep_snap["result"]["scope"]["version"],
            "endTime": end,
            "basisToken": rep_snap["result"]["basisToken"],
            "confirmCompleteCashFlows": true,
            "confirmZeroOpeningAssets": true,
            "confirmNoRemainingAssets": true
        }),
    )
    .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let _ = request(
        &app,
        Some(user),
        "DELETE",
        &format!("{ROOT}/{id}/snapshots/{end}?expectedVersion=1"),
        Value::Null,
    )
    .await?;
    let (_, rep_ready) = req_with_tz(
        "GET",
        format!("{ROOT}/{id}/report?endTime={end}"),
        Value::Null,
    )
    .await?;
    let (status, closed) = req_with_tz(
        "POST",
        format!("{ROOT}/{id}/close"),
        json!({
            "expectedVersion": rep_ready["result"]["scope"]["version"],
            "endTime": end,
            "basisToken": rep_ready["result"]["basisToken"],
            "confirmCompleteCashFlows": true,
            "confirmZeroOpeningAssets": true,
            "confirmNoRemainingAssets": true
        }),
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "{closed}");
    for bad_tz in ["not-a-number", "999", "-900"] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("{ROOT}/{id}/report?endTime={end}"))
                    .header("x-user-id", user.to_string())
                    .header("x-bill-analyser-trusted-user-secret", SECRET)
                    .header("x-timezone-offset", bad_tz)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "bad_tz={bad_tz}");
    }
    db.cleanup().await?;
    Ok(())
}
