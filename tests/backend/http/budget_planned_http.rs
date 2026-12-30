use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use bill_analyser_http::{budget_routes::budget_runtime_router, HttpAppState, HttpShellConfig};
use serde_json::{json, Value};
use std::{error::Error, time::Duration};
use tower::ServiceExt;
#[path = "../db/postgres_test_support.rs"]
mod postgres_test_support;
async fn get(
    app: &Router,
    user: Option<i64>,
    path: &str,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    request_json(app, user, "GET", path, Value::Null).await
}

async fn request_json(
    app: &Router,
    user: Option<i64>,
    method: &str,
    path: &str,
    body: Value,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(user) = user {
        request = request
            .header("x-user-id", user.to_string())
            .header("x-bill-analyser-trusted-user-secret", "budget-planned-test");
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_string()))?)
        .await?;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
    Ok((status, serde_json::from_slice(&bytes)?))
}
#[tokio::test]
async fn budget_execution_exposes_read_only_scoped_plan_breakdown_without_changing_actual_or_forecast(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("budget_planned_http")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('budget-http') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let cat:i64=sqlx::query_scalar("INSERT INTO categories(user_id,name,path,category_type) VALUES($1,'living','living','3') RETURNING id").bind(user).fetch_one(&db.pool).await?;
    sqlx::query("INSERT INTO budgets(user_id,name,category,period_type,amount_cents,start_date,end_date,currency) VALUES($1,'living','living','monthly',10000,'2026-10-01','2026-10-31','CNY')").bind(user).execute(&db.pool).await?;
    sqlx::query("INSERT INTO schedule_occurrences(user_id,plan_identity,occurrence_date,expected_date,amount_cents,template_snapshot) VALUES($1,1,'2026-10-01','2026-10-01',4000,$2)")
        .bind(user).bind(json!({"name":"rent","type":"3","categoryId":cat.to_string(),"sourceAccountId":"7","sourceCurrency":"CNY","tagIds":["9"]})).execute(&db.pool).await?;
    let app = budget_app(&db)?;
    let legacy_query =
        "/api/budgets/execution?budget_type=3&period_type=monthly&year=2026&month=10";
    assert_eq!(
        get(&app, None, legacy_query).await?.0,
        StatusCode::UNAUTHORIZED
    );
    let (legacy_status, legacy) = get(&app, Some(user), legacy_query).await?;
    assert_eq!(legacy_status, StatusCode::CONFLICT);
    assert_eq!(legacy["code"], "BUDGET_CURRENCY_CONTRACT_REQUIRED");
    let query = &format!("{legacy_query}&currency_contract=1");
    let (status, body) = get(&app, Some(user), query).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["result"]["items"][0]["spent_amount_cents"], 0);
    assert_eq!(
        body["result"]["items"][0]["planned_breakdown"]["currencies"][0]["remaining_amount_cents"],
        4000
    );
    assert_eq!(body["result"]["summary"]["total_spent_cents"], 0);
    let (_, filtered) = get(
        &app,
        Some(user),
        &format!("{query}&account_ids=8&tag_ids=9"),
    )
    .await?;
    assert_eq!(
        filtered["result"]["items"][0]["planned_breakdown"]["source_count"],
        0
    );
    let history = "/api/budgets/history?budget_type=3&period_type=monthly&year=2026&month=10";
    assert_eq!(
        get(&app, Some(user), history).await?.0,
        StatusCode::CONFLICT
    );
    let (history_status, opted_in) =
        get(&app, Some(user), &format!("{history}&currency_contract=1")).await?;
    assert_eq!(history_status, StatusCode::OK);
    assert_eq!(opted_in["result"]["items"][0]["currency"], "CNY");
    let (_, foreign) = get(&app, Some(user + 1), query).await?;
    assert_eq!(foreign["result"]["items"], json!([]));
    let (_, forecast) = get(
        &app,
        Some(user),
        "/api/budgets/forecast?budget_type=3&period_type=monthly&year=2026&month=10",
    )
    .await?;
    assert_eq!(
        forecast["result"]["items"],
        json!([]),
        "remaining plans must not be injected into statistical samples"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM bills")
            .fetch_one(&db.pool)
            .await?,
        0
    );
    drop(app);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn forecast_separates_verified_units_and_suppresses_unverified_totals(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("budget_forecast_units")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('budget-fx') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let cat: i64 = sqlx::query_scalar("INSERT INTO categories(user_id,name,path,category_type) VALUES($1,'living','living','3') RETURNING id").bind(user).fetch_one(&db.pool).await?;
    sqlx::query("INSERT INTO categories(user_id,name,path,category_type) VALUES($1,'rent','living/rent','3')").bind(user).execute(&db.pool).await?;
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts(user_id,name,currency) VALUES($1,'wallet','CNY') RETURNING id",
    )
    .bind(user)
    .fetch_one(&db.pool)
    .await?;
    let app = budget_app(&db)?;
    let path = "/api/budgets/forecast?budget_type=3&period_type=monthly&year=2026&month=10";
    let fetch = || get(&app, Some(user), path);
    let (_, empty) = fetch().await?;
    assert_eq!(empty["result"]["summary"]["complete"], true);
    assert_eq!(empty["result"]["summary"]["total_forecast_cents"], 0);
    assert_eq!(empty["result"]["summary"]["currency"], Value::Null);
    sqlx::query("INSERT INTO budgets(user_id,name,category,sub_category,period_type,amount_cents,start_date,currency) VALUES ($1,'cash','living','','monthly',1000,'2026-10-01','CNY'),($1,'other','living','rent','monthly',9000,'2026-10-01','USD')").bind(user).execute(&db.pool).await?;
    let insert = "INSERT INTO bills(user_id,occurred_at,amount_cents,direction,transaction_type,category_id,source_account_id,standard_payload) VALUES($1,'2026-10-02T12:00Z',$2,'expense','expense',$3,$4,$5)";
    for (cents, acct, payload) in [
        (1234_i64, Some(account), json!({})),
        (50, Some(account), json!({"currency":" cny "})),
    ] {
        sqlx::query(insert)
            .bind(user)
            .bind(cents)
            .bind(cat)
            .bind(acct)
            .bind(payload)
            .execute(&db.pool)
            .await?;
    }
    let (_, single) = fetch().await?;
    let summary = &single["result"]["summary"];
    assert_eq!(summary["currency"], "CNY");
    assert_eq!(summary["complete"], true);
    assert_eq!(summary["total_forecast_cents"], 1284);
    sqlx::query(insert)
        .bind(user)
        .bind(4567_i64)
        .bind(cat)
        .bind(None::<i64>)
        .bind(json!({"currency":"usd"}))
        .execute(&db.pool)
        .await?;
    let (_, mixed) = fetch().await?;
    let summary = &mixed["result"]["summary"];
    assert_eq!(summary["complete"], false);
    assert_eq!(summary["currency"], Value::Null);
    assert_eq!(summary["total_forecast_cents"], Value::Null);
    for payload in [json!({"currency":"USD"}), json!({"currency":42})] {
        sqlx::query(insert)
            .bind(user)
            .bind(9999_i64)
            .bind(cat)
            .bind(account)
            .bind(payload)
            .execute(&db.pool)
            .await?;
    }
    let (_, unknown) = fetch().await?;
    let items = unknown["result"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    for (item, unit, amount, budget) in [
        (&items[0], "USD", 4567, 9000),
        (&items[1], "CNY", 1284, 1000),
    ] {
        assert_eq!(item["currency"], unit);
        assert_eq!(item["complete"], true);
        assert_eq!(item["unknown_count"], 0);
        assert_eq!(item["forecast_amount_cents"], amount);
        assert_eq!(item["budget_amount_cents"], budget);
        assert_eq!(item["projected_over_budget"], amount > budget);
    }
    assert_eq!(items[2]["complete"], false);
    assert_eq!(items[2]["unknown_count"], 2);
    for key in [
        "currency",
        "total_amount_cents",
        "average_amount_cents",
        "current_spent_cents",
        "forecast_amount_cents",
        "projected_over_budget",
    ] {
        assert_eq!(items[2].get(key), Some(&Value::Null));
    }
    assert_eq!(items[2]["periods"][0]["amount_cents"], Value::Null);
    assert_eq!(
        unknown["result"]["summary"]["total_forecast_cents"],
        Value::Null
    );
    drop(app);
    db.cleanup().await?;
    Ok(())
}

fn budget_app(db: &postgres_test_support::IsolatedPostgres) -> Result<Router, Box<dyn Error>> {
    let mut url = url::Url::parse(&std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?)?;
    url.set_path(&format!("/{}", db.db_name));
    let config = HttpShellConfig::new("", Duration::from_secs(2), 1024 * 1024)?
        .with_postgres_url(url.to_string())?
        .with_trusted_user_header_secret("budget-planned-test");
    let app = budget_runtime_router().with_state(HttpAppState::new(config)?);
    Ok(app)
}

#[tokio::test]
async fn budget_import_accepts_name_only_and_isolates_null_amounts() -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("budget_legacy")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('budget-legacy') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let app = budget_app(&db)?;
    let owner = Some(user);
    let import = "/api/budgets/import";
    let mut legacy = json!({
        "category": null, "name": "legacy", "period_type": "monthly",
        "start_date": "2026-09-01", "currency": "USD", "amount_cents": 12345
    });
    let (status, created) = request_json(&app, owner, "POST", import, json!([legacy])).await?;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert_eq!(created["result"]["created"], 1);
    legacy["amount_cents"] = json!(23456);
    for (overwrite, action) in [(false, "skipped"), (true, "updated")] {
        let body = json!({"budgets": [legacy], "overwrite_existing": overwrite});
        let (status, response) = request_json(&app, owner, "POST", import, body).await?;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(response["result"][action], 1);
    }

    let unnamed = json!({"period_type": "monthly", "start_date": "2026-09-01", "amount_cents": 1});
    let (status, rejected) = request_json(&app, owner, "POST", import, json!([unnamed])).await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        rejected["error"],
        "Missing required field at index 0: category or name"
    );

    legacy["amount_cents"] = Value::Null;
    let sibling = json!({
        "category": "food", "name": "sibling", "period_type": "monthly",
        "start_date": "2026-09-01", "currency": "USD", "amount_cents": 6789
    });
    let body = json!({"budgets": [legacy, sibling], "overwrite_existing": true});
    let (status, mixed) = request_json(&app, owner, "POST", import, body).await?;
    assert_eq!(status, StatusCode::OK, "{mixed}");
    let result = &mixed["result"];
    assert_eq!(result["errors"], 1);
    assert_eq!(result["updated"], 0);
    assert_eq!(result["created"], 1);
    let details = result["error_details"].as_array().unwrap();
    assert_eq!(details.len(), 1);
    let error = details[0].as_str().unwrap();
    assert!(error.contains("第1条") && error.contains("amount_cents"));

    let (_, exported) = get(&app, owner, "/api/budgets/export").await?;
    let rows = exported["result"].as_array().unwrap();
    for (name, amount) in [("legacy", 23456), ("sibling", 6789)] {
        let row = rows
            .iter()
            .find(|row| row["period_type"] == "monthly" && row["name"] == name)
            .unwrap();
        assert_eq!(row["amount_cents"], amount);
    }
    drop(app);
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn budget_import_roundtrip_and_delete_report_real_affected_ids() -> Result<(), Box<dyn Error>>
{
    let db = postgres_test_support::isolated_postgres_database("budget_io")
        .await?
        .ok_or("database required")?;
    let user: i64 =
        sqlx::query_scalar("INSERT INTO users(username) VALUES('budget-io') RETURNING id")
            .fetch_one(&db.pool)
            .await?;
    let app = budget_app(&db)?;
    let owner = Some(user);
    let import = "/api/budgets/import";
    let mut row = json!({
        "category":"food", "sub_category":"lunch", "name":"same", "period_type":"monthly",
        "currency":" usd ", "amount_cents":12345, "start_date":"2026-09-01", "end_date":"2026-09-30",
        "metadata":{"auto_derived":true}, "auto_derived":true
    });
    let (status, created) = request_json(&app, owner, "POST", "/api/budgets", row.clone()).await?;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["result"]["auto_derived"], false);
    let id = created["result"]["id"].as_i64().unwrap();
    let detail = format!("/api/budgets/{id}");
    let (_, exported) = get(&app, owner, "/api/budgets/export").await?;
    let rows = exported["result"].as_array().unwrap();
    assert_eq!(rows.len(), 6);
    assert!(rows.iter().all(|r| r["currency"] == "USD"
        && r["amount_cents"] == 12345
        && r.get("metadata").is_none()));
    let (_, skipped) = request_json(&app, owner, "POST", import, json!({"budgets":rows})).await?;
    assert_eq!(
        skipped["result"],
        json!({"created":0,"updated":0,"skipped":6,"errors":0,"error_details":[]})
    );
    let (_, list) = get(&app, owner, "/api/budgets").await?;
    let items = list["result"].as_array().unwrap();
    assert_eq!(
        items.iter().filter(|r| r["auto_derived"] == true).count(),
        5
    );
    let primary = items
        .iter()
        .find(|r| r["period_type"] == "monthly" && r["sub_category"] == "")
        .unwrap();
    let parent_path = format!("/api/budgets/{}", primary["id"]);
    row["currency"] = json!("CNY");
    let (_, new_unit) = request_json(
        &app,
        owner,
        "POST",
        import,
        json!({"budgets":[row],"overwrite_existing":false}),
    )
    .await?;
    assert_eq!(new_unit["result"]["created"], 1);
    row["currency"] = json!("USD");
    row["amount_cents"] = json!(23456);
    row["name"] = json!("renamed");
    row["enabled"] = json!(false);
    row["alert_threshold"] = json!(95);
    let (_, updated) = request_json(
        &app,
        owner,
        "POST",
        import,
        json!({"budgets":[row],"overwriteExisting":true}),
    )
    .await?;
    assert_eq!(updated["result"]["updated"], 1);
    let (_, readback) = get(&app, owner, &detail).await?;
    for key in ["name", "amount_cents", "alert_threshold", "currency"] {
        assert_eq!(readback["result"][key], row[key]);
    }
    assert_eq!(readback["result"]["enabled"], 0);
    assert_eq!(readback["result"]["auto_derived"], false);
    let (_, overwritten) = request_json(&app, owner, "POST", import, json!(rows)).await?;
    assert_eq!(overwritten["result"]["updated"], 6);
    assert_eq!(
        get(&app, owner, &parent_path).await?.1["result"]["auto_derived"],
        false
    );
    assert_eq!(
        get(&app, owner, &detail).await?.1["result"]["amount_cents"],
        12345
    );
    for value in [json!(""), json!("2026-09-27"), Value::Null] {
        let (status, _) = request_json(
            &app,
            owner,
            "PUT",
            &detail,
            json!({"end_date":value, "metadata":{"auto_derived":true}}),
        )
        .await?;
        assert_eq!(status, StatusCode::OK);
        let (_, current) = get(&app, owner, &detail).await?;
        assert_eq!(
            current["result"]["end_date"],
            if value == "" { Value::Null } else { value }
        );
    }
    let (_, deleted) = request_json(&app, owner, "DELETE", &parent_path, Value::Null).await?;
    assert_eq!(deleted["success"], true);
    assert!(deleted["message"].is_string());
    assert_eq!(deleted["deleted_ids"], json!([id, primary["id"]]));
    assert_eq!(
        request_json(&app, owner, "DELETE", &detail, Value::Null)
            .await?
            .0,
        StatusCode::NOT_FOUND
    );
    let (_, survivors) = get(&app, owner, "/api/budgets").await?;
    let units: Vec<_> = survivors["result"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["currency"] == "CNY")
        .collect();
    assert_eq!(units.len(), 6);
    let other_primary = units
        .iter()
        .find(|r| r["period_type"] == "monthly" && r["sub_category"] == "")
        .unwrap();
    let mut removed_ids: Vec<_> = units.iter().map(|r| r["id"].as_i64().unwrap()).collect();
    removed_ids.sort_unstable();
    let (_, deleted) = request_json(
        &app,
        owner,
        "DELETE",
        &format!("/api/budgets/{}", other_primary["id"]),
        Value::Null,
    )
    .await?;
    assert_eq!(deleted["deleted_ids"], json!(removed_ids));
    drop(app);
    db.cleanup().await?;
    Ok(())
}
