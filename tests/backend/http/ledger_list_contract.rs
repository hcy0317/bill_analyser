use std::{error::Error, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use bill_analyser_db::PostgresPool;
use bill_analyser_http::{
    bill_runtime_router, taxonomy_runtime_router, HttpAppState, HttpShellConfig,
};
use serde_json::{json, Value};
use sqlx::Row;
use tower::ServiceExt;

#[path = "../db/postgres_test_support.rs"]
mod postgres_test_support;

const TRUST_SECRET: &str = "ledger-list-contract-secret";

#[tokio::test]
async fn get_bills_preserves_legacy_rest_contract_over_typed_ledger_boundary(
) -> Result<(), Box<dyn Error>> {
    let test_db = postgres_test_support::isolated_postgres_database("ledger_list_http")
        .await?
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "BILL_ANALYSER_TEST_POSTGRES_URL is required for Ledger REST contract tests",
            )
        })?;
    let user_id = insert_user(&test_db.pool, "ledger-http-user").await?;
    let other_user_id = insert_user(&test_db.pool, "ledger-http-other").await?;
    let account_id = insert_account(&test_db.pool, user_id, "现金钱包").await?;
    let other_account_id = insert_account(&test_db.pool, other_user_id, "其他钱包").await?;
    let category_id = insert_category(&test_db.pool, user_id, "咖啡", "餐饮/咖啡").await?;
    let other_category_id =
        insert_category(&test_db.pool, other_user_id, "咖啡", "餐饮/咖啡").await?;
    let tag_id = insert_tag(&test_db.pool, user_id, "咖啡标签").await?;
    let bill_id = insert_bill(
        &test_db.pool,
        user_id,
        account_id,
        category_id,
        "Cafe Alpha",
        12_345,
    )
    .await?;
    let other_bill_id = insert_bill(
        &test_db.pool,
        other_user_id,
        other_account_id,
        other_category_id,
        "Cafe Other",
        12_345,
    )
    .await?;
    sqlx::query("INSERT INTO bill_tags (user_id, bill_id, tag_id) VALUES ($1, $2, $3)")
        .bind(user_id)
        .bind(bill_id)
        .bind(tag_id)
        .execute(&test_db.pool)
        .await?;

    let app = bill_runtime_router().with_state(state_for_database(&test_db.db_name)?);
    let request = Request::builder()
        .uri(format!(
            "/api/bills?page=1&pageSize=10&categoryIds={category_id}&tagIds={tag_id}&amountFilterCents=between:12000:13000&keyword=Cafe"
        ))
        .header("x-user-id", user_id.to_string())
        .header("x-bill-analyser-trusted-user-secret", TRUST_SECRET)
        .body(Body::empty())?;
    let response = app.oneshot(request).await?;
    assert_eq!(response.status(), StatusCode::OK);
    let payload: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)?;

    assert_eq!(
        payload.as_object().unwrap().keys().collect::<Vec<_>>(),
        vec!["result", "success"]
    );
    assert_eq!(payload["success"], true);
    let result = &payload["result"];
    assert_eq!(result["totalCount"], 1);
    assert_eq!(result["total"], 1);
    assert_eq!(result["page"], 1);
    assert_eq!(result["pageSize"], 10);
    assert_eq!(result["page_size"], 10);
    assert_eq!(result["total_pages"], 1);
    let item = &result["items"][0];
    assert_eq!(item["id"], bill_id.to_string());
    assert_ne!(item["id"], other_bill_id.to_string());
    assert_eq!(item["type"], 3);
    assert_eq!(item["categoryId"], category_id.to_string());
    assert_eq!(item["categoryName"], "餐饮");
    assert_eq!(item["subCategoryName"], "咖啡");
    assert_eq!(item["amountCents"], 12_345);
    assert_eq!(item["sourceAmountCents"], 12_345);
    assert_eq!(item["destinationAmountCents"], 12_345);
    assert_eq!(item["sourceAccountId"], account_id.to_string());
    assert_eq!(item["tagIds"], json!([tag_id.to_string()]));
    assert_eq!(
        item["tags"],
        json!([{"id": tag_id.to_string(), "name": "咖啡标签"}])
    );
    assert_eq!(item["comment"], "REST typed ledger boundary");

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn get_bills_export_csv_preserves_legacy_contract_and_user_scope(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("ledger_export_http")
        .await?
        .expect("BILL_ANALYSER_TEST_POSTGRES_URL is required for the CSV export contract");
    let pool = &db.pool;
    let user_id = insert_user(pool, "ledger-export-user").await?;
    let other_user_id = insert_user(pool, "ledger-export-other").await?;
    let account_id = insert_account(pool, user_id, "现金钱包").await?;
    let category_id = insert_category(pool, user_id, "咖啡", "餐饮/咖啡").await?;
    let other_account_id = insert_account(pool, other_user_id, "其他钱包").await?;
    let other_category_id = insert_category(pool, other_user_id, "咖啡", "餐饮/咖啡").await?;
    insert_bill(
        pool,
        other_user_id,
        other_account_id,
        other_category_id,
        "Other user",
        22_222,
    )
    .await?;
    let deleted_id = insert_bill(
        pool,
        user_id,
        account_id,
        category_id,
        "Soft deleted",
        33_333,
    )
    .await?;
    sqlx::query("UPDATE bills SET is_deleted = true WHERE user_id = $1 AND id = $2")
        .bind(user_id)
        .bind(deleted_id)
        .execute(pool)
        .await?;

    let app = bill_runtime_router().with_state(state_for_database(&db.db_name)?);
    let response = app.clone().oneshot(export_csv_request(user_id)?).await?;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    insert_bill(
        pool,
        user_id,
        account_id,
        category_id,
        r#"Cafe, "Alpha""#,
        12_345,
    )
    .await?;
    let response = app.oneshot(export_csv_request(user_id)?).await?;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["content-type"].to_str()?,
        "text/csv; charset=utf-8"
    );
    let disposition = response.headers()["content-disposition"].to_str()?;
    assert!(disposition.starts_with("attachment; filename=bills_export_"));
    assert!(disposition.ends_with(".csv"));

    let body = to_bytes(response.into_body(), 1024 * 1024).await?;
    let expected_csv = format!(
        "\u{feff}date,type,amount_cents,counterparty,description,payment_method,main_category,\
         sub_category,source_account_id,destination_account_id,destination_amount_cents\r\n\
         2026-04-02 01:00:00,expense,12345,\"Cafe, \"\"Alpha\"\"\",REST typed ledger boundary,\
         现金,餐饮,咖啡,{account_id},0,0\r\n"
    );
    // Exact equality also excludes the other user's row and the soft-deleted row.
    assert_eq!(std::str::from_utf8(&body)?, expected_csv);

    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT current_database()")
            .fetch_one(pool)
            .await?,
        db.db_name,
        "only the disposable fixture database may be modified"
    );
    // A fresh app pool prepares the read only after the fixture table is unavailable.
    let app = bill_runtime_router().with_state(state_for_database(&db.db_name)?);
    let request = export_csv_request(user_id)?;
    sqlx::query("ALTER TABLE public.bills RENAME TO bills_unavailable_for_export_test")
        .execute(pool)
        .await?;
    let response = app.oneshot(request).await;
    sqlx::query("ALTER TABLE public.bills_unavailable_for_export_test RENAME TO bills")
        .execute(pool)
        .await?;
    db.cleanup().await?;

    assert_export_error(
        response?,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Rust bills route runtime DB error",
    )
    .await
}

#[tokio::test]
async fn get_bills_export_without_postgres_returns_service_unavailable(
) -> Result<(), Box<dyn Error>> {
    let config = HttpShellConfig::new("", Duration::from_secs(2), 1024 * 1024)?
        .with_postgres_url("")?
        .with_trusted_user_header_secret(TRUST_SECRET);
    let app = bill_runtime_router().with_state(HttpAppState::new(config)?);
    let response = app.oneshot(export_csv_request(1)?).await?;
    assert_export_error(
        response,
        StatusCode::SERVICE_UNAVAILABLE,
        "Rust bills PostgreSQL repository runtime open failed: PostgreSQL repository runtime requires BILL_ANALYSER_POSTGRES_URL",
    )
    .await
}

#[tokio::test]
async fn get_bills_by_month_returns_the_complete_bounded_month_with_tags_and_user_scope(
) -> Result<(), Box<dyn Error>> {
    let test_db = postgres_test_support::isolated_postgres_database("ledger_month_http")
        .await?
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "BILL_ANALYSER_TEST_POSTGRES_URL is required for monthly Ledger REST contracts",
            )
        })?;
    let user_id = insert_user(&test_db.pool, "ledger-month-user").await?;
    let other_user_id = insert_user(&test_db.pool, "ledger-month-other").await?;
    let account_id = insert_account(&test_db.pool, user_id, "月度钱包").await?;
    let other_account_id = insert_account(&test_db.pool, other_user_id, "其他月度钱包").await?;
    let category_id = insert_category(&test_db.pool, user_id, "月度分类", "日常/月度").await?;
    let other_category_id =
        insert_category(&test_db.pool, other_user_id, "其他分类", "日常/其他").await?;
    let tag_id = insert_tag(&test_db.pool, user_id, "月度标签").await?;

    insert_month_bills_with_tag(&test_db.pool, user_id, account_id, category_id, tag_id, 501)
        .await?;
    insert_bill(
        &test_db.pool,
        other_user_id,
        other_account_id,
        other_category_id,
        "Other Month Bill",
        99_999,
    )
    .await?;

    let app = bill_runtime_router().with_state(state_for_database(&test_db.db_name)?);
    let request = Request::builder()
        .uri(format!(
            "/api/bills/by-month?year=2026&month=4&type=0&categoryIds={category_id}&accountIds={account_id}&tagIds={tag_id}&tagFilterType=0&amountFilterCents=between:1001:1501&keyword=Month"
        ))
        .header("x-user-id", user_id.to_string())
        .header("x-bill-analyser-trusted-user-secret", TRUST_SECRET)
        .body(Body::empty())?;
    let response = app.oneshot(request).await?;
    assert_eq!(response.status(), StatusCode::OK);
    let payload: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)?;
    let result = &payload["result"];
    let items = result["items"].as_array().expect("monthly ledger items");

    assert_eq!(result["totalCount"], 501);
    assert_eq!(result["total"], 501);
    assert_eq!(result["page"], 1);
    assert_eq!(result["pageSize"], 100_000);
    assert_eq!(result["page_size"], 100_000);
    assert_eq!(result["total_pages"], 1);
    assert_eq!(
        items.len(),
        501,
        "a bounded month must not be silently truncated"
    );
    assert_eq!(items.first().unwrap()["amountCents"], 1_501);
    assert_eq!(items.last().unwrap()["amountCents"], 1_001);
    assert!(items.iter().all(|item| {
        item["tagIds"] == json!([tag_id.to_string()])
            && item["tags"] == json!([{"id": tag_id.to_string(), "name": "月度标签"}])
    }));

    test_db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn post_bills_category_refresh_caps_visible_bills_before_filtering_uncategorized(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("ledger_refresh_http")
        .await?
        .expect("BILL_ANALYSER_TEST_POSTGRES_URL is required for the category refresh contract");
    let pool = &db.pool;
    let state = state_for_database(&db.db_name)?;
    let runtime = state.open_postgres_repository_runtime("bills")?;
    for connection_pool in [pool, runtime.pool()] {
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT current_database()")
                .fetch_one(connection_pool)
                .await?,
            db.db_name,
            "category refresh must only exercise the disposable fixture database"
        );
    }

    let user_id = insert_user(pool, "ledger-refresh-user").await?;
    let other_user_id = insert_user(pool, "ledger-refresh-other").await?;
    let account_id = insert_account(pool, user_id, "Synthetic refresh account").await?;
    let other_account_id = insert_account(pool, other_user_id, "Synthetic other account").await?;
    let category_id = insert_category(pool, user_id, "Synthetic", "Synthetic").await?;

    // The newest 10,000 visible bills include two uncategorized bills; n = 0 is outside the cap.
    sqlx::query(
        r#"
        INSERT INTO bills (user_id, occurred_at, direction, amount_cents, account_id, category_id)
        SELECT $1, TIMESTAMPTZ '2026-04-01T00:00:00Z' + n * INTERVAL '1 second',
               'expense', 100, $2, CASE WHEN n >= 3 THEN $3::BIGINT END
        FROM generate_series(0, 10000) AS series(n)
        "#,
    )
    .bind(user_id)
    .bind(account_id)
    .bind(category_id)
    .execute(pool)
    .await?;
    let oldest_id = sqlx::query_scalar::<_, i64>(
        "SELECT id FROM bills WHERE user_id = $1 AND occurred_at = '2026-04-01T00:00:00Z'",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;

    // Both excluded bills are newer than the visible cohort and would otherwise consume cap slots.
    let mut explicit_ids = sqlx::query_scalar::<_, i64>(
        r#"
        INSERT INTO bills (user_id, occurred_at, direction, amount_cents, account_id,
                           standard_payload, is_deleted)
        VALUES ($1, '2026-04-02T00:00:00Z', 'expense', 100, $2, '{"main_category":"Synthetic"}', true),
               ($3, '2026-04-02T00:00:01Z', 'expense', 100, $4, '{"main_category":"Synthetic"}', false)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(account_id)
    .bind(other_user_id)
    .bind(other_account_id)
    .fetch_all(pool)
    .await?;
    explicit_ids.push(oldest_id);

    // No rules are seeded: neither request should write to the bills it finds.
    let app = bill_runtime_router().with_state(state);
    for (body, total) in [(json!({}), 2), (json!({"bill_ids": explicit_ids}), 1)] {
        let request = Request::builder()
            .method("POST")
            .uri("/api/bills/category/refresh")
            .header("content-type", "application/json")
            .header("x-user-id", user_id.to_string())
            .header("x-bill-analyser-trusted-user-secret", TRUST_SECRET)
            .body(Body::from(body.to_string()))?;
        let response = app.clone().oneshot(request).await?;
        let status = response.status();
        let payload: Value = serde_json::from_slice(&to_bytes(response.into_body(), 1024).await?)?;
        assert_eq!(status, StatusCode::OK, "{body}: {payload}");
        assert_eq!(
            payload,
            json!({
                "success": true,
                "result": {
                    "success": true,
                    "total": total,
                    "categorized": 0,
                    "still_uncategorized": total,
                },
            }),
            "{body}"
        );
    }

    let untouched_bills = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM bills WHERE version = 1 AND updated_at = created_at",
    )
    .fetch_one(pool)
    .await?;
    assert_eq!(
        untouched_bills, 10_003,
        "refresh with no matching rules must not write any bill"
    );
    runtime.pool().close().await;
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn post_category_refresh_and_update_all_preserve_classification_write_and_scope_contract(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("ledger_category_write_http")
        .await?
        .expect("BILL_ANALYSER_TEST_POSTGRES_URL is required for the category write contract");
    let pool = &db.pool;
    let state = state_for_database(&db.db_name)?;
    let runtime = state.open_postgres_repository_runtime("bills")?;
    for connection_pool in [pool, runtime.pool()] {
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT current_database()")
                .fetch_one(connection_pool)
                .await?,
            db.db_name,
            "category writes must only exercise the disposable fixture database"
        );
    }

    let user_id = insert_user(pool, "ledger-category-writer").await?;
    let other_user_id = insert_user(pool, "ledger-category-other").await?;
    let account_id = insert_account(pool, user_id, "Synthetic category account").await?;
    let other_account_id = insert_account(pool, other_user_id, "Synthetic other account").await?;
    let original_id =
        insert_category(pool, user_id, "Synthetic original", "Synthetic original").await?;
    let target_id = sqlx::query_scalar::<_, i64>(
        r#"
        INSERT INTO categories (user_id, name, category_type, path, is_active)
        VALUES ($1, 'Cafe', '3', 'Synthetic food/Cafe', true) RETURNING id
        "#,
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    sqlx::query(
        r#"
        INSERT INTO category_rules (user_id, category_id, name, rule_expression, priority, enabled)
        VALUES ($1, $2, 'Synthetic cafe rule',
                '{"expression":"OR={synthetic cafe}","regex_enabled":false}'::jsonb, 1, true)
        "#,
    )
    .bind(user_id)
    .bind(target_id)
    .execute(pool)
    .await?;

    let owner = (user_id, account_id);
    let other = (other_user_id, other_account_id);
    let mut ids = Vec::new();
    for ((user, account), category, merchant, amount_cents, deleted) in [
        (owner, None, "Synthetic cafe selected", 12_345_i64, false),
        (owner, None, "Synthetic books selected", 6_789, false),
        (
            owner,
            Some(original_id),
            "Synthetic cafe existing",
            321,
            false,
        ),
        (owner, None, "Synthetic cafe deleted", 456, true),
        (other, None, "Synthetic cafe other user", 654, false),
    ] {
        let id = sqlx::query_scalar::<_, i64>(
            r#"
            INSERT INTO bills (user_id, occurred_at, direction, transaction_type, amount_cents,
                               account_id, source_account_id, category_id, merchant, description,
                               payment_method, source_hash, standard_payload, is_deleted)
            VALUES ($1, '2026-04-02T01:00:00Z', 'expense', 'expense', $5, $2, $2, $3, $4,
                    'Synthetic expense memo', 'cash', $4,
                    CASE WHEN $3::bigint IS NULL THEN '{}'::jsonb
                         ELSE '{"main_category":"Synthetic original"}'::jsonb END, $6)
            RETURNING id
            "#,
        )
        .bind(user)
        .bind(account)
        .bind(category)
        .bind(merchant)
        .bind(amount_cents)
        .bind(deleted)
        .fetch_one(pool)
        .await?;
        ids.push(id);
    }
    let [matched_id, unmatched_id, existing_id, deleted_id, other_id]: [i64; 5] =
        ids.try_into().expect("five synthetic bills");

    // The legacy writer persists the category names in the payload, not a new category_id.
    let read_bills = || {
        sqlx::query_scalar::<_, Value>(
            r#"
            SELECT (to_jsonb(b) - 'standard_payload' - 'updated_at') ||
                   jsonb_build_object('main_category', standard_payload->'main_category',
                                      'sub_category', standard_payload->'sub_category')
            FROM bills AS b ORDER BY id
            "#,
        )
        .fetch_all(pool)
    };
    let mut expected_bills = read_bills().await?;
    let app = bill_runtime_router()
        .merge(taxonomy_runtime_router())
        .with_state(state);
    let refresh = |body| {
        category_rule_request(
            &app,
            "POST",
            "/api/bills/category/refresh",
            user_id,
            Some(body),
        )
    };
    for body in [
        json!({"ids": []}),
        json!({"bill_ids": null}),
        json!({"billIds": matched_id}),
        json!({"bill_ids": [matched_id, 0]}),
        json!({"ids": [-1]}),
        json!({"ids":[true]}),
        json!({"bill_ids": ["oops"]}),
        json!({"bill_ids":[1.5]}),
        json!({"ids":[matched_id],"billIds":[]}),
    ] {
        assert_eq!(
            refresh(body.clone()).await?.0,
            StatusCode::BAD_REQUEST,
            "{body}"
        );
    }
    assert_eq!(read_bills().await?, expected_bills);
    // A concurrent edit changes the snapshot version before the guarded write.
    let mut gate = pool.begin().await?;
    sqlx::query("UPDATE bills SET version=version+1 WHERE id=$1")
        .bind(matched_id)
        .execute(&mut *gate)
        .await?;
    let release = async {
        let mut probe = tokio::time::interval(Duration::from_millis(10));
        loop {
            probe.tick().await;
            if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM pg_stat_activity WHERE datname=current_database() AND wait_event_type='Lock' AND query LIKE '%bills%')").fetch_one(pool).await? {
                gate.commit().await?;
                return Ok::<(), Box<dyn Error>>(());
            }
        }
    };
    let ((status, stale), ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::try_join!(
            refresh(json!({"billIds":[matched_id,matched_id,existing_id]})),
            release
        )
    })
    .await??;
    assert_eq!(status, StatusCode::OK, "{stale}");
    assert_eq!(
        stale["result"],
        json!({"success":true,"total":1,"categorized":0,"still_uncategorized":1})
    );
    expected_bills = read_bills().await?;
    assert_eq!(expected_bills[0]["main_category"], Value::Null);
    assert_eq!(expected_bills[2]["main_category"], "Synthetic original");
    for (path, body, result, writes) in [
        (
            "/api/bills/category/refresh",
            json!({"bill_ids": [matched_id, unmatched_id, deleted_id, other_id]}),
            json!({"success": true, "total": 2, "categorized": 1, "still_uncategorized": 1}),
            vec![matched_id],
        ),
        (
            "/api/bills/category/refresh",
            json!({"ids":[matched_id,existing_id,unmatched_id,unmatched_id]}),
            json!({"success":true,"total":1,"categorized":0,"still_uncategorized":1}),
            vec![],
        ),
        (
            "/api/categories/update-all",
            json!({"force": false}),
            json!({"total": 3, "updated": 0}),
            vec![],
        ),
        (
            "/api/categories/update-all",
            json!({"force": true}),
            // Forced runs count both matches, including the one already refreshed to this target.
            json!({"total": 3, "updated": 2}),
            vec![matched_id, existing_id],
        ),
    ] {
        let request = Request::builder()
            .method("POST")
            .uri(path)
            .header("content-type", "application/json")
            .header("x-user-id", user_id.to_string())
            .header("x-bill-analyser-trusted-user-secret", TRUST_SECRET)
            .body(Body::from(body.to_string()))?;
        let response = app.clone().oneshot(request).await?;
        let status = response.status();
        let payload: Value = serde_json::from_slice(&to_bytes(response.into_body(), 1024).await?)?;
        assert_eq!(status, StatusCode::OK, "{path} {body}: {payload}");
        assert_eq!(
            payload,
            json!({"success": true, "result": result}),
            "{path} {body}"
        );

        for id in writes {
            let bill = expected_bills
                .iter_mut()
                .find(|bill| bill["id"] == id)
                .expect("synthetic bill");
            bill["main_category"] = json!("Synthetic food");
            bill["sub_category"] = json!("Cafe");
            bill["version"] = json!(bill["version"].as_i64().expect("bill version") + 1);
        }
        assert_eq!(read_bills().await?, expected_bills, "{path} {body}");
    }

    // The target filter matches the written names, but categoryId still reflects the stored FK.
    let request = Request::builder()
        .uri(format!("/api/bills?categoryIds={target_id}"))
        .header("x-user-id", user_id.to_string())
        .header("x-bill-analyser-trusted-user-secret", TRUST_SECRET)
        .body(Body::empty())?;
    let response = app.oneshot(request).await?;
    assert_eq!(response.status(), StatusCode::OK);
    let payload: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)?;
    let items = payload["result"]["items"].as_array().expect("bill items");
    assert_eq!(items.len(), 2);
    for (id, category_id) in [
        (matched_id, "0".to_string()),
        (existing_id, original_id.to_string()),
    ] {
        let expected_id = id.to_string();
        let bill = items
            .iter()
            .find(|bill| bill["id"].as_str() == Some(expected_id.as_str()))
            .unwrap_or_else(|| panic!("target filter must return synthetic bill {id}"));
        assert_eq!(bill["categoryName"], "Synthetic food");
        assert_eq!(bill["subCategoryName"], "Cafe");
        assert_eq!(bill["categoryId"], category_id);
    }

    runtime.pool().close().await;
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn category_rule_put_version_guard_preserves_stored_rules_and_ledger(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("category_rule_cas_http")
        .await?
        .expect("BILL_ANALYSER_TEST_POSTGRES_URL is required for the category rule CAS contract");
    let pool = &db.pool;
    let state = state_for_database(&db.db_name)?;
    let runtime = state.open_postgres_repository_runtime("taxonomy category rules")?;
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT current_database()")
            .fetch_one(runtime.pool())
            .await?,
        db.db_name,
        "the Router must only write to the disposable fixture database"
    );
    let app = taxonomy_runtime_router().with_state(state);
    let owner = insert_user(pool, "category-rule-cas-owner").await?;
    let outsider = insert_user(pool, "category-rule-cas-outsider").await?;
    let category = insert_category(pool, owner, "Coffee", "Dining/Coffee").await?;
    let foreign_category = insert_category(pool, outsider, "Other", "Other").await?;
    let account = insert_account(pool, owner, "Cash").await?;
    let legacy_expression = json!({
        "expression": "OR={^Synthetic coffee$}",
        "regexEnabled": true,
        "extraKey": {"fixture": ["kept", 42, null]}
    });
    let rule: i64 = sqlx::query_scalar(
        r#"
        INSERT INTO category_rules (
            user_id, category_id, name, transaction_type_scope, field_scope,
            rule_expression, priority, version, created_at, updated_at
        )
        VALUES ($1, $2, 'Synthetic coffee rule', 'expense', '["merchant"]'::jsonb,
                $3, 17, 7, '2026-04-01T00:00:00Z', '2026-04-02T00:00:00Z')
        RETURNING id
        "#,
    )
    .bind(owner)
    .bind(category)
    .bind(&legacy_expression)
    .fetch_one(pool)
    .await?;
    insert_bill(pool, owner, account, category, "Synthetic coffee", 1_234).await?;
    sqlx::query(
        r#"
        WITH fixture_session AS (
            INSERT INTO import_sessions (user_id, session_key, status, row_count, total_preview)
            VALUES ($1, 'category-rule-cas-preview', 'preview', 1, 1)
            RETURNING id
        )
        INSERT INTO import_preview_rows (
            session_id, user_id, page_sort_key, occurred_at, amount_cents, direction,
            category_id, account_id, merchant, preview_payload
        )
        SELECT id, $1, 'coffee-preview', '2026-04-02T01:00:00Z', 1234, 'expense', $2, $3,
               'Synthetic coffee', '{"main_category":"Dining","sub_category":"Coffee"}'::jsonb
        FROM fixture_session
        "#,
    )
    .bind(owner)
    .bind(category)
    .bind(account)
    .execute(pool)
    .await?;

    let read_rule = |id: i64| {
        sqlx::query_scalar::<_, Value>("SELECT to_jsonb(r) FROM category_rules AS r WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
    };
    let read_ledger = || {
        sqlx::query_scalar::<_, Value>(
            r#"
            SELECT jsonb_build_object(
                'bills', (SELECT jsonb_agg(to_jsonb(b) ORDER BY id) FROM bills AS b),
                'preview', (SELECT jsonb_agg(to_jsonb(p) ORDER BY id) FROM import_preview_rows AS p),
                'sessions', (SELECT jsonb_agg(to_jsonb(s) ORDER BY id) FROM import_sessions AS s)
            )
            "#,
        )
        .fetch_one(pool)
    };
    let original_rule = read_rule(rule).await?;
    let original_ledger = read_ledger().await?;
    let list = || category_rule_request(&app, "GET", "/api/category-rules/", owner, None);
    let path = format!("/api/category-rules/{rule}");
    let put = |user, body| category_rule_request(&app, "PUT", &path, user, Some(body));

    let (status, listed) = list().await?;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["success"], true);
    assert_eq!(listed["total"], 1);
    let item = &listed["data"][0];
    assert_eq!(item["id"], rule);
    assert_eq!(item["rule_expression"], legacy_expression["expression"]);
    let version = item["version"]
        .as_i64()
        .filter(|version| *version > 0)
        .expect("GET must expose a positive integer rule version");
    assert_eq!(json!(version), original_rule["version"]);

    // Hold the real row until both HTTP requests reach PostgreSQL. This forces them to
    // compete for the same saved version instead of being two sequential requests.
    let mut gate = pool.begin().await?;
    let locked_version: i64 = sqlx::query_scalar(
        "SELECT version FROM category_rules WHERE id = $1 AND user_id = $2 FOR UPDATE",
    )
    .bind(rule)
    .bind(owner)
    .fetch_one(&mut *gate)
    .await?;
    assert_eq!(locked_version, version);
    let release_gate = async {
        let mut probe = tokio::time::interval(Duration::from_millis(10));
        loop {
            probe.tick().await;
            let waiters: i64 = sqlx::query_scalar(
                r#"
                SELECT count(*) FROM pg_catalog.pg_stat_activity
                WHERE datname = current_database()
                  AND wait_event_type = 'Lock' AND query LIKE '%category_rules%'
                "#,
            )
            .fetch_one(pool)
            .await?;
            if waiters == 2 {
                gate.rollback().await?;
                return Ok::<(), Box<dyn Error>>(());
            }
        }
    };
    let expression_a = "OR={^Synthetic coffee.*$}";
    let expression_b = "OR={^Synthetic.*coffee$}";
    let guarded = |expression| json!({"expected_version": version, "rule_expression": expression});
    let (a, b, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::try_join!(
            put(owner, guarded(expression_a)),
            put(owner, guarded(expression_b)),
            release_gate,
        )
    })
    .await
    .map_err(|_| "both guarded PUTs must contend for the locked category rule and finish")??;
    let (winner, conflict, winning_expression) = match (a.0, b.0) {
        (StatusCode::OK, StatusCode::CONFLICT) => (a.1, b.1, expression_a),
        (StatusCode::CONFLICT, StatusCode::OK) => (b.1, a.1, expression_b),
        _ => panic!("expected exactly one successful guarded PUT, got {a:?} / {b:?}"),
    };
    assert_eq!(
        conflict,
        json!({
            "success": false,
            "code": "CATEGORY_RULE_VERSION_CONFLICT",
            "error": "Category rule version conflict",
            "expected_version": version,
            "current_version": version + 1
        })
    );
    assert_eq!(winner["success"], true);
    assert_eq!(winner["data"]["id"], rule);
    assert_eq!(winner["data"]["version"], version + 1);
    assert_eq!(winner["data"]["rule_expression"], winning_expression);
    assert_eq!(winner["data"]["regex_enabled"], item["regex_enabled"]);
    let committed_rule = read_rule(rule).await?;
    let mut expected_rule = original_rule.clone();
    expected_rule["version"] = json!(version + 1);
    expected_rule["rule_expression"]["expression"] = json!(winning_expression);
    assert_ne!(committed_rule["updated_at"], original_rule["updated_at"]);
    expected_rule["updated_at"] = committed_rule["updated_at"].clone();
    assert_eq!(
        committed_rule, expected_rule,
        "only expression and write metadata may change"
    );
    let (status, listed) = list().await?;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["data"], json!([winner["data"]]));

    let (status, foreign) = put(outsider, guarded("^Foreign write$")).await?;
    assert_eq!(status, StatusCode::NOT_FOUND, "{foreign}");
    let not_found = json!({"success": false, "error": "Rule not found or no change"});
    assert_eq!(foreign, not_found);
    assert_eq!(
        put(
            owner,
            json!({"expected_version": version + 1, "category_id": foreign_category}),
        )
        .await?,
        (StatusCode::NOT_FOUND, not_found.clone()),
        "a valid version does not authorize a foreign target category"
    );
    for invalid in [
        Value::Null,
        json!(0),
        json!(-1),
        json!(1.0),
        json!(1.5),
        json!(i64::MAX as u64 + 1),
        json!("7"),
        json!(true),
        json!({}),
        json!([]),
    ] {
        let (status, payload) = put(
            owner,
            json!({"expected_version": invalid, "rule_expression": "^Invalid guard write$"}),
        )
        .await?;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}: {payload}");
        assert_eq!(
            payload,
            json!({"success": false, "error": "expected_version must be a positive integer"}),
            "{invalid}"
        );
    }
    let (status, payload) = put(
        owner,
        json!({"expected_version": version + 1, "rule_expression": null}),
    )
    .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{payload}");
    assert_eq!(
        payload,
        json!({"success": false, "error": "rule_expression is required"})
    );
    assert_eq!(
        put(owner, json!({"expected_version": version + 1})).await?,
        (StatusCode::NOT_FOUND, not_found.clone()),
        "a version token alone is not an edit"
    );
    assert_eq!(
        read_rule(rule).await?,
        committed_rule,
        "rejected PUTs must write nothing"
    );

    let renamed = "Synthetic coffee rule renamed without a version";
    let (status, legacy) = put(owner, json!({"name": renamed})).await?;
    assert_eq!(status, StatusCode::OK, "{legacy}");
    assert_eq!(legacy["success"], true);
    assert_eq!(legacy["data"]["version"], version + 2);
    assert_eq!(legacy["data"]["name"], renamed);
    assert_eq!(legacy["data"]["rule_expression"], winning_expression);
    let after_legacy = read_rule(rule).await?;
    expected_rule["version"] = json!(version + 2);
    expected_rule["name"] = json!(renamed);
    expected_rule["updated_at"] = after_legacy["updated_at"].clone();
    assert_eq!(after_legacy, expected_rule);

    // Use a disposable category to exercise the other stored shapes and FK invalidation.
    let disposable_category = insert_category(pool, owner, "Temporary", "Temporary").await?;
    let insert_legacy_rule = |name: &'static str, expression: Value| {
        sqlx::query_scalar::<_, i64>(
            r#"
            INSERT INTO category_rules (user_id, category_id, name, rule_expression)
            VALUES ($1, $2, $3, $4) RETURNING id
            "#,
        )
        .bind(owner)
        .bind(disposable_category)
        .bind(name)
        .bind(expression)
        .fetch_one(pool)
    };
    let string_rule =
        insert_legacy_rule("Synthetic string rule", json!("OR={Synthetic old}")).await?;
    let string_path = format!("/api/category-rules/{string_rule}");
    let put_string = |body| category_rule_request(&app, "PUT", &string_path, owner, Some(body));
    let string_version = read_rule(string_rule).await?["version"]
        .as_i64()
        .expect("stored string rule version");
    let next_expression = "OR={Synthetic updated}";
    let (status, string_update) = put_string(json!({
        "expected_version": string_version,
        "rule_expression": next_expression
    }))
    .await?;
    assert_eq!(status, StatusCode::OK, "{string_update}");
    assert_eq!(string_update["data"]["version"], string_version + 1);
    assert_eq!(
        read_rule(string_rule).await?["rule_expression"],
        next_expression
    );
    let (status, with_flag) = put_string(json!({
        "expected_version": string_version + 1,
        "regex_enabled": false
    }))
    .await?;
    assert_eq!(status, StatusCode::OK, "{with_flag}");
    assert_eq!(with_flag["data"]["version"], string_version + 2);
    assert_eq!(
        read_rule(string_rule).await?["rule_expression"],
        json!({"expression": next_expression, "regex_enabled": false})
    );

    let mut operator_expression = json!({
        "operator": "CONTAINS_ANY",
        "values": [" Synthetic coffee "],
        "regexEnabled": true,
        "extraKey": ["keep"]
    });
    let operator_rule =
        insert_legacy_rule("Synthetic operator rule", operator_expression.clone()).await?;
    let operator_version = read_rule(operator_rule).await?["version"]
        .as_i64()
        .expect("stored operator rule version");
    let operator_path = format!("/api/category-rules/{operator_rule}");
    let (status, flag_only) = category_rule_request(
        &app,
        "PUT",
        &operator_path,
        owner,
        Some(json!({"expected_version": operator_version, "regex_enabled": false})),
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "{flag_only}");
    assert_eq!(flag_only["data"]["version"], operator_version + 1);
    operator_expression["regex_enabled"] = json!(false);
    assert_eq!(
        read_rule(operator_rule).await?["rule_expression"],
        operator_expression,
        "a flag-only edit must not turn an opaque legacy operator into an expression"
    );

    // Replaying unchanged legacy text during an ordinary metadata edit preserves
    // the original stored representation; a newly authored clause is rejected.
    let legacy_text = "REGEX={^Synthetic coffee$}";
    let legacy_json =
        json!({"expression": legacy_text, "regexEnabled": false, "extraKey": ["keep"]});
    let regex_rule = insert_legacy_rule("Synthetic legacy regex", legacy_json.clone()).await?;
    let regex_path = format!("/api/category-rules/{regex_rule}");
    let regex_version = read_rule(regex_rule).await?["version"].as_i64().unwrap();
    let (status, replayed) = category_rule_request(
        &app,
        "PUT",
        &regex_path,
        owner,
        Some(json!({
            "expected_version": regex_version,
            "rule_expression": legacy_text,
            "name": "Renamed legacy regex"
        })),
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "{replayed}");
    let after_replay = read_rule(regex_rule).await?;
    assert_eq!(after_replay["rule_expression"], legacy_json);
    assert_eq!(after_replay["version"], regex_version + 1);
    assert_eq!(after_replay["name"], "Renamed legacy regex");
    let (status, rejected) = category_rule_request(
        &app,
        "PUT",
        &regex_path,
        owner,
        Some(json!({
            "expected_version": regex_version + 1,
            "rule_expression": "REGEX={^Other$}"
        })),
    )
    .await?;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{rejected}");
    assert_eq!(read_rule(regex_rule).await?, after_replay);
    let (status, rejected_create) = category_rule_request(&app, "POST", "/api/category-rules/", owner, Some(json!({"category_id": category, "name":"Invalid new regex", "rule_expression":"REGEX={^New$}"}))).await?;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{rejected_create}");

    // ON DELETE SET NULL invalidates the old managed-rule snapshot without bumping version.
    sqlx::query("DELETE FROM categories WHERE id = $1 AND user_id = $2")
        .bind(disposable_category)
        .bind(owner)
        .execute(pool)
        .await?;
    let orphan = read_rule(string_rule).await?;
    assert_eq!(orphan["category_id"], Value::Null);
    assert_eq!(orphan["version"], string_version + 2);
    for expected_version in [string_version + 1, string_version + 2] {
        assert_eq!(
            put_string(json!({
                "expected_version": expected_version,
                "rule_expression": "OR={Synthetic orphan write}"
            }))
            .await?,
            (StatusCode::NOT_FOUND, not_found.clone())
        );
    }
    assert_eq!(
        put_string(json!({"name": "Orphan without a new category"})).await?,
        (StatusCode::NOT_FOUND, not_found)
    );
    assert_eq!(
        read_rule(string_rule).await?,
        orphan,
        "orphaned rules must not be edited"
    );

    let reattached_expression = "OR={Synthetic reattached}";
    let (status, reattached) = put_string(json!({
        "category_id": category,
        "rule_expression": reattached_expression,
        "regex_enabled": false
    }))
    .await?;
    assert_eq!(status, StatusCode::OK, "{reattached}");
    assert_eq!(reattached["data"]["category_id"], category);
    assert_eq!(reattached["data"]["version"], string_version + 3);
    assert_eq!(
        read_rule(string_rule).await?["rule_expression"],
        json!({"expression": reattached_expression, "regex_enabled": false})
    );
    assert_eq!(
        read_ledger().await?,
        original_ledger,
        "rule writes must not reclassify bills or preview rows"
    );

    runtime.pool().close().await;
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn rule_tests_distinguish_target_matches_from_full_arbitration() -> Result<(), Box<dyn Error>>
{
    use bill_analyser_db::taxonomy::postgres_reads::{
        create_postgres_account_rule, create_postgres_category_rule,
    };
    let db = postgres_test_support::isolated_postgres_database("rule_arbitration")
        .await?
        .expect("isolated database");
    let pool = &db.pool;
    let state = state_for_database(&db.db_name)?;
    let runtime = state.open_postgres_repository_runtime("rules")?;
    let app = taxonomy_runtime_router().with_state(state);
    let owner = insert_user(pool, "rules-owner").await?;
    let mut accounts = Vec::new();
    let mut categories = Vec::new();
    for (name, expression, priority) in [
        ("Coffee", "OR={咖啡,共同}", 3),
        ("Tea", "OR={茶,共同,expense,transfer}", 7),
    ] {
        let account = insert_account(pool, owner, name).await?;
        let category = insert_category(pool, owner, name, &format!("Food/{name}")).await?;
        let draft = json!({"account_id":account,"category_id":category,"rule_expression":expression,"priority":priority});
        accounts.push((
            account,
            create_postgres_account_rule(pool, &draft, owner)
                .await?
                .unwrap(),
        ));
        categories.push(
            create_postgres_category_rule(pool, &draft, owner)
                .await?
                .unwrap(),
        );
    }
    let account_path = format!("/api/account-rules/{}/test", accounts[1].1);
    let category_path = format!("/api/category-rules/{}/test", categories[1]);
    let category_test =
        |body| category_rule_request(&app, "POST", &category_path, owner, Some(body));
    let account_test = |body| category_rule_request(&app, "POST", &account_path, owner, Some(body));
    for path in [
        "/api/category-rules/999999/test",
        "/api/account-rules/999999/test",
    ] {
        let (status, _) =
            category_rule_request(&app, "POST", path, owner, Some(json!({"text":"咖啡"}))).await?;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    for empty in [
        json!({}),
        json!({"text":" ","description":"  "}),
        json!({"transaction_type":"expense"}),
    ] {
        let (status, response) = category_test(empty).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(response["error"], "text is required");
    }
    for kind in ["transfer", "expense"] {
        let (status, response) =
            category_test(json!({"counterparty":"星巴克","transaction_type":kind})).await?;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(response["data"]["matched"], false);
        assert_eq!(response["data"]["arbitration"]["matchedRuleCount"], 0);
        let (_, explicit) = category_test(json!({"description":kind})).await?;
        assert_eq!(explicit["data"]["matched"], true);
    }
    for (text, matched, winner, count) in [
        ("茶", true, Some(1), 1),
        ("共同", true, Some(0), 2),
        ("咖啡", false, Some(0), 1),
        ("牛奶", false, None, 0),
    ] {
        let (status, account) =
            account_test(json!({"paymentMethod":text,"role":"source","transactionType":"expense"}))
                .await?;
        assert_eq!(status, StatusCode::OK, "{account}");
        let (status, category) = category_test(json!({"text":" ","payment_method":text,"originalCategory":"原分类","transactionType":"expense"})).await?;
        assert_eq!(status, StatusCode::OK, "{category}");
        assert_eq!(category["data"]["priority"], 7);
        for (response, target) in [(&account, accounts[1].1), (&category, categories[1])] {
            let data = &response["data"];
            let result = &data["arbitration"];
            assert_eq!(data["matched"], matched, "{response}");
            assert_eq!(
                result["status"],
                if winner.is_some() {
                    "matched"
                } else {
                    "unmatched"
                }
            );
            assert_eq!(result["isTargetWinner"], winner == Some(1));
            assert_eq!(result["matchedRuleCount"], count);
            assert_eq!(result["matchedRules"].as_array().unwrap().len(), count);
            assert_eq!(result["conflictReason"], Value::Null);
            if matched {
                assert_eq!(result["matchedRules"][count - 1]["ruleId"], target);
            }
        }
        let a = &account["data"]["arbitration"];
        assert_eq!(a["selectedAccountId"], json!(winner.map(|i| accounts[i].0)));
        assert_eq!(a["selectedRuleId"], json!(winner.map(|i| accounts[i].1)));
        let c = &category["data"]["arbitration"];
        assert_eq!(c["selectedRuleId"], json!(winner.map(|i| categories[i])));
        assert_eq!(c["selectedCategory"], json!(winner.map(|_| "Food")));
        assert_eq!(
            c["selectedSubCategory"],
            json!(winner.map(|i| ["Coffee", "Tea"][i]))
        );
        if matched {
            let hit = &a["matchedRules"][count - 1];
            for key in [
                "accountId",
                "ruleId",
                "matchedFields",
                "priority",
                "fallbackUsed",
                "matchRole",
                "transactionType",
            ] {
                assert_eq!(account["data"][key], hit[key]);
            }
            assert_eq!(hit["matchedFields"], json!(["payment_method"]));
            assert_eq!(hit["matchRole"], "source");
            assert_eq!(hit["transactionType"], "expense");
        }
    }
    let (_, transfer) =
        category_test(json!({"paymentMethod":"茶","transaction_type":"transfer"})).await?;
    assert_eq!(transfer["data"]["matched"], true);
    assert_eq!(transfer["data"]["arbitration"]["status"], "unmatched");
    sqlx::query("UPDATE account_rules SET priority=3 WHERE user_id=$1")
        .bind(owner)
        .execute(pool)
        .await?;
    sqlx::query("UPDATE category_rules SET priority=3 WHERE user_id=$1")
        .bind(owner)
        .execute(pool)
        .await?;
    for path in [&account_path, &category_path] {
        let (status, response) =
            category_rule_request(&app, "POST", path, owner, Some(json!({"text":"共同"}))).await?;
        assert_eq!(status, StatusCode::OK, "{response}");
        let result = &response["data"]["arbitration"];
        assert_eq!(response["data"]["matched"], true);
        assert_eq!(result["status"], "abstained");
        assert_eq!(result["selectedRuleId"], Value::Null);
        assert_eq!(result["isTargetWinner"], false);
        assert_eq!(result["matchedRuleCount"], 2);
        assert!(result["conflictReason"]
            .as_str()
            .is_some_and(|s| !s.is_empty()));
    }
    for ids in [
        json!([categories[0]]),
        json!([categories[0], categories[0]]),
        json!([true]),
        json!([0]),
    ] {
        let (status, _) = category_rule_request(
            &app,
            "POST",
            "/api/category-rules/reorder",
            owner,
            Some(json!({"rule_ids":ids})),
        )
        .await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    sqlx::query("UPDATE account_rules SET enabled=false WHERE id=$1")
        .bind(accounts[1].1)
        .execute(pool)
        .await?;
    let (_, disabled) = account_test(json!({"description":"共同"})).await?;
    assert_eq!(disabled["data"]["matched"], false);
    assert_eq!(
        disabled["data"]["arbitration"]["selectedAccountId"],
        accounts[0].0
    );
    let reorder = |ids| {
        category_rule_request(
            &app,
            "POST",
            "/api/account-rules/reorder",
            owner,
            Some(json!({"rule_ids":ids})),
        )
    };
    let (first, second) = (accounts[0].1, accounts[1].1);
    for ids in [
        json!([true, second]),
        json!([false, second]),
        json!([0, second]),
    ] {
        let (status, response) = reorder(ids).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(response["error"], "rule_ids must contain positive IDs");
    }
    for ids in [
        json!([]),
        json!([first]),
        json!([second, second]),
        json!([first, second + 100]),
    ] {
        let (status, response) = reorder(ids).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            response["error"],
            "rule_ids must contain every current account rule exactly once"
        );
    }
    let (status, response) = reorder(json!([second, first])).await?;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(response["success"], true);
    runtime.pool().close().await;
    db.cleanup().await
}

async fn category_rule_request(
    app: &Router,
    method: &str,
    path: &str,
    user_id: i64,
    body: Option<Value>,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .header("x-user-id", user_id.to_string())
        .header("x-bill-analyser-trusted-user-secret", TRUST_SECRET)
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))?;
    let response = app.clone().oneshot(request).await?;
    let status = response.status();
    let payload = serde_json::from_slice(&to_bytes(response.into_body(), 8 * 1024).await?)?;
    Ok((status, payload))
}

#[tokio::test]
async fn home_statistics_routes_original_buckets_and_excludes_accounts_and_categories(
) -> Result<(), Box<dyn Error>> {
    let db = postgres_test_support::isolated_postgres_database("overview_statistics_http")
        .await?
        .expect("isolated database");
    let user = insert_user(&db.pool, "overview-statistics-user").await?;
    let account = insert_account(&db.pool, user, "Travel account").await?;
    sqlx::query("UPDATE accounts SET currency='USD' WHERE id=$1")
        .bind(account)
        .execute(&db.pool)
        .await?;
    let category = insert_category(&db.pool, user, "Travel", "Travel").await?;
    insert_bill(&db.pool, user, account, category, "Travel", 2400).await?;
    let app = bill_analyser_http::build_router(state_for_database(&db.db_name)?);
    for (filter, status, expected) in [
        (
            String::new(),
            StatusCode::OK,
            json!([{"currency":"USD","incomeAmountCents":0,"expenseAmountCents":2400}]),
        ),
        (
            format!("&exclude_account_ids={account}"),
            StatusCode::OK,
            json!([]),
        ),
        (
            format!("&exclude_category_ids={category}"),
            StatusCode::OK,
            json!([]),
        ),
        (
            "&exclude_account_ids=bad".into(),
            StatusCode::BAD_REQUEST,
            Value::Null,
        ),
        (
            "&exclude_category_ids=-10".into(),
            StatusCode::BAD_REQUEST,
            Value::Null,
        ),
    ] {
        let req = Request::builder()
            .uri(format!(
                "/api/statistics/amounts?query=thisMonth_1775001600_1777593599{filter}"
            ))
            .header("x-user-id", user.to_string())
            .header("x-bill-analyser-trusted-user-secret", TRUST_SECRET)
            .body(Body::empty())?;
        let response = app.clone().oneshot(req).await?;
        let actual_status = response.status();
        let value: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)?;
        assert_eq!(actual_status, status, "{filter}: {value}");
        if status == StatusCode::OK {
            assert_eq!(
                value["result"]["thisMonth"]["amounts"], expected,
                "{filter}: {value}"
            );
            assert_eq!(
                value["result"]["thisMonth"]["unknownCurrencyExpenseCount"],
                0
            );
        }
    }
    db.cleanup().await?;
    Ok(())
}

fn export_csv_request(user_id: i64) -> Result<Request<Body>, axum::http::Error> {
    Request::builder()
        .uri("/api/bills/export?format=csv")
        .header("x-user-id", user_id.to_string())
        .header("x-bill-analyser-trusted-user-secret", TRUST_SECRET)
        .body(Body::empty())
}

async fn assert_export_error(
    response: axum::response::Response,
    status: StatusCode,
    error: &str,
) -> Result<(), Box<dyn Error>> {
    assert_eq!(response.status(), status);
    let payload: Value = serde_json::from_slice(&to_bytes(response.into_body(), 1024).await?)?;
    assert_eq!(payload, json!({"success": false, "error": error}));
    Ok(())
}

fn state_for_database(database: &str) -> Result<HttpAppState, Box<dyn Error>> {
    let base_url = std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?;
    let mut url = url::Url::parse(&base_url)?;
    url.set_path(&format!("/{database}"));
    let config = HttpShellConfig::new("", Duration::from_secs(2), 1024 * 1024)?
        .with_postgres_url(url.to_string())?
        .with_trusted_user_header_secret(TRUST_SECRET);
    Ok(HttpAppState::new(config)?)
}

async fn insert_user(pool: &PostgresPool, name: &str) -> Result<i64, Box<dyn Error>> {
    Ok(
        sqlx::query("INSERT INTO users (username, email) VALUES ($1, $2) RETURNING id")
            .bind(name)
            .bind(format!("{name}@example.test"))
            .fetch_one(pool)
            .await?
            .try_get("id")?,
    )
}

async fn insert_account(
    pool: &PostgresPool,
    user_id: i64,
    name: &str,
) -> Result<i64, Box<dyn Error>> {
    Ok(sqlx::query(
        "INSERT INTO accounts (user_id, name, account_type, currency, balance_cents) VALUES ($1, $2, 'cash', 'CNY', 0) RETURNING id",
    )
    .bind(user_id)
    .bind(name)
    .fetch_one(pool)
    .await?
    .try_get("id")?)
}

async fn insert_category(
    pool: &PostgresPool,
    user_id: i64,
    name: &str,
    path: &str,
) -> Result<i64, Box<dyn Error>> {
    Ok(sqlx::query(
        "INSERT INTO categories (user_id, name, category_type, path) VALUES ($1, $2, 'expense', $3) RETURNING id",
    )
    .bind(user_id)
    .bind(name)
    .bind(path)
    .fetch_one(pool)
    .await?
    .try_get("id")?)
}

async fn insert_tag(pool: &PostgresPool, user_id: i64, name: &str) -> Result<i64, Box<dyn Error>> {
    Ok(sqlx::query(
        "INSERT INTO tags (user_id, name, color, metadata) VALUES ($1, $2, '#663300', '{}'::jsonb) RETURNING id",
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
    category_id: i64,
    merchant: &str,
    amount_cents: i64,
) -> Result<i64, Box<dyn Error>> {
    Ok(sqlx::query(
        r#"
        INSERT INTO bills (
            user_id, occurred_at, direction, transaction_type, amount_cents,
            account_id, source_account_id, category_id, merchant, description,
            payment_method, source_hash, standard_payload
        )
        VALUES ($1, '2026-04-02T01:00:00Z', 'expense', 'expense', $2, $3, $3, $4, $5,
                'REST typed ledger boundary', '现金', $6, '{}'::jsonb)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(amount_cents)
    .bind(account_id)
    .bind(category_id)
    .bind(merchant)
    .bind(format!("ledger-http-{user_id}-{merchant}"))
    .fetch_one(pool)
    .await?
    .try_get("id")?)
}

async fn insert_month_bills_with_tag(
    pool: &PostgresPool,
    user_id: i64,
    account_id: i64,
    category_id: i64,
    tag_id: i64,
    count: i64,
) -> Result<(), Box<dyn Error>> {
    sqlx::query(
        r#"
        INSERT INTO bills (
            user_id, occurred_at, direction, transaction_type, amount_cents,
            account_id, source_account_id, category_id, merchant, description,
            payment_method, source_hash, standard_payload
        )
        SELECT $1,
               '2026-04-01T00:00:00Z'::TIMESTAMPTZ + value * INTERVAL '1 minute',
               'expense', 'expense', 1000 + value,
               $2, $2, $3, 'Month Merchant ' || value,
               'Monthly typed ledger boundary', '现金',
               'ledger-month-' || $1 || '-' || value, '{}'::JSONB
        FROM generate_series(1, $4) AS value
        "#,
    )
    .bind(user_id)
    .bind(account_id)
    .bind(category_id)
    .bind(count)
    .execute(pool)
    .await?;
    sqlx::query(
        r#"
        INSERT INTO bill_tags (user_id, bill_id, tag_id)
        SELECT user_id, id, $2
        FROM bills
        WHERE user_id = $1 AND source_hash LIKE 'ledger-month-%'
        "#,
    )
    .bind(user_id)
    .bind(tag_id)
    .execute(pool)
    .await?;
    Ok(())
}

#[tokio::test]
async fn http_bill_create_and_update_omitting_destination_amount_syncs_transfer_and_investment_balances(
) -> Result<(), Box<dyn Error>> {
    let test_db = postgres_test_support::isolated_postgres_database("bill_http_dest_sync")
        .await?
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "BILL_ANALYSER_TEST_POSTGRES_URL is required",
            )
        })?;
    let pool = &test_db.pool;
    let user_id = insert_user(pool, "bill-http-dest-sync").await?;
    let src = insert_account(pool, user_id, "银行卡").await?;
    let dst = insert_account(pool, user_id, "券商户").await?;
    let app = bill_runtime_router().with_state(state_for_database(&test_db.db_name)?);

    let send = |method: &'static str, uri: String, body: Value| {
        let app = app.clone();
        async move {
            let res = app
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(uri)
                        .header("content-type", "application/json")
                        .header("x-user-id", user_id.to_string())
                        .header("x-bill-analyser-trusted-user-secret", TRUST_SECRET)
                        .body(Body::from(body.to_string()))?,
                )
                .await?;
            let status = res.status();
            let payload: Value =
                serde_json::from_slice(&to_bytes(res.into_body(), usize::MAX).await?)?;
            Ok::<_, Box<dyn Error>>((status, payload))
        }
    };

    // 1) Frontend-shaped POST transfer omitting destinationAmountCents.
    let (status, created) = send(
        "POST",
        "/api/bills".to_string(),
        json!({
            "type": 4,
            "time": 1_735_758_245,
            "sourceAmountCents": 15_000,
            "sourceAccountId": src.to_string(),
            "destinationAccountId": dst.to_string(),
            "comment": "前端转账省略目标额"
        }),
    )
    .await?;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let bill_id = created["result"]["id"]
        .as_str()
        .and_then(|s| s.parse::<i64>().ok())
        .or_else(|| created["result"]["id"].as_i64())
        .expect("created bill id");
    let (src_bal, dst_bal): (i64, i64) = (
        sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
            .bind(src)
            .fetch_one(pool)
            .await?,
        sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
            .bind(dst)
            .fetch_one(pool)
            .await?,
    );
    assert_eq!((src_bal, dst_bal), (-15_000, 15_000));

    // 2) Frontend-shaped PUT transfer updating sourceAmountCents with destinationAmountCents: null.
    let (status, updated) = send(
        "PUT",
        format!("/api/bills/{bill_id}"),
        json!({
            "type": 4,
            "time": 1_735_758_245,
            "sourceAmountCents": 22_000,
            "destinationAmountCents": null,
            "sourceAccountId": src.to_string(),
            "destinationAccountId": dst.to_string(),
            "comment": "前端转账更新省略目标额"
        }),
    )
    .await?;
    assert_eq!(status, StatusCode::OK, "{updated}");
    let (src_bal, dst_bal): (i64, i64) = (
        sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
            .bind(src)
            .fetch_one(pool)
            .await?,
        sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
            .bind(dst)
            .fetch_one(pool)
            .await?,
    );
    assert_eq!((src_bal, dst_bal), (-22_000, 22_000));

    // 3) Backend-shaped POST with numeric string alias "5" (investment) omitting destination_amount_cents.
    let (status, inv_created) = send(
        "POST",
        "/api/bills".to_string(),
        json!({
            "type": "5",
            "date": "2025-01-02 12:00:00",
            "amount_cents": -8_000,
            "source_account_id": src,
            "destination_account_id": dst,
            "description": "数字类型别名投资"
        }),
    )
    .await?;
    assert_eq!(status, StatusCode::CREATED, "{inv_created}");
    let (src_bal, dst_bal): (i64, i64) = (
        sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
            .bind(src)
            .fetch_one(pool)
            .await?,
        sqlx::query_scalar("SELECT balance_cents FROM accounts WHERE id = $1")
            .bind(dst)
            .fetch_one(pool)
            .await?,
    );
    assert_eq!((src_bal, dst_bal), (-30_000, 30_000));

    test_db.cleanup().await?;
    Ok(())
}
