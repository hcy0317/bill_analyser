async fn insert_recurring_decision_preview_fixture(
    state: &HttpAppState,
    user_id: i64,
    session_id: &str,
) -> i64 {
    let runtime = state
        .open_postgres_repository_runtime("recurring-decision-row-cas-fixture")
        .expect("postgres runtime");
    bill_analyser_db::insert_preview_bill(
        runtime.pool(),
        session_id,
        UserId::new(user_id as u64).expect("positive user id"),
        &ImportPreviewDraft {
            preview_date: "2026-08-17 00:00:00".into(),
            preview_type: "支出".into(),
            preview_amount_cents: -2_500,
            preview_counterparty: "recurring-row-cas".into(),
            preview_payment_method: "card".into(),
            preview_description: "recurring row CAS fixture".into(),
            preview_parser_id: "fixture".into(),
            preview_selected: true,
            ..ImportPreviewDraft::default()
        },
    )
    .expect("insert recurring decision preview")
}

#[tokio::test(flavor = "multi_thread")]
async fn recurring_candidates_get_returns_scoped_numeric_match_without_writes() {
    use tower::ServiceExt;

    let (state, user_id, session_id) = import_postgres_test_state()
        .await
        .expect("isolated PostgreSQL test state");
    let (_, other_user_id, _) = import_postgres_test_state()
        .await
        .expect("second PostgreSQL test user");
    let preview_id = insert_recurring_decision_preview_fixture(&state, user_id, &session_id).await;
    let runtime = state
        .open_postgres_repository_runtime("recurring-candidates-get")
        .expect("postgres runtime");
    let pool = runtime.pool();
    let user = UserId::new(user_id as u64).expect("positive test user ID");
    let before = get_preview_bill_by_id(pool, preview_id, user)
        .expect("preview lookup")
        .expect("seeded preview");
    // Both templates match the row; only the requesting user's ID may appear.
    let seed_template = |owner| {
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO transaction_templates (user_id, template_type, name, transaction_type,
                source_amount_minor_units, scheduled_next_date, metadata)
             VALUES ($1, 2, 'Monthly coffee', '支出', 2500, '2026-08-17', $2) RETURNING id",
        )
        .bind(owner)
        .bind(json!({"counterparty": "recurring-row-cas"}))
        .fetch_one(pool)
    };
    let template_id = seed_template(user_id).await.expect("seed matching template");
    seed_template(other_user_id).await.expect("seed foreign template");

    let router = import_runtime_router().with_state(state);
    let get = |requester| {
        let mut request = axum::http::Request::get(format!(
            "/api/bills/import/v2/preview-item/{preview_id}/recurring-candidates"
        ))
        .body(axum::body::Body::empty())
        .expect("build candidate GET");
        request.headers_mut().extend(import_test_headers(requester));
        router.clone().oneshot(request)
    };
    let (status, body) = import_test_response(get(user_id).await.expect("owner GET")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["success"], true);
    assert!(body.get("result").is_none());
    let data = &body["data"];
    assert_eq!(data["previewId"], preview_id);
    assert_eq!(data["sessionId"], session_id);
    assert_eq!(data["candidate_count"], 1);
    let candidates = data["candidates"].as_array().expect("candidate array");
    assert_eq!(candidates.len(), 1);
    let matched = &candidates[0];
    assert_eq!(matched["id"].as_i64(), Some(template_id));
    assert_eq!(matched["name"], "Monthly coffee");
    assert_eq!(matched["matchScore"], 0.9);
    assert_eq!(matched["matchReasons"], json!(["amount", "schedule", "counterparty"]));
    assert_eq!(matched["matchedOccurrenceDate"], "2026-08-17");
    assert_eq!(get(other_user_id).await.expect("foreign GET").status(), StatusCode::NOT_FOUND);

    let after = get_preview_bill_by_id(pool, preview_id, user)
        .expect("preview lookup after GET")
        .expect("preview still exists");
    assert_eq!(after.version, before.version);
    assert_eq!(after, before);
    let ledger_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM bills WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(pool)
        .await
        .expect("read isolated user's ledger");
    assert_eq!(ledger_count, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn recurring_decision_current_versions_increment_and_missing_version_writes_nothing() {
    let Some((state, user_id, session_id)) = import_postgres_test_state().await else {
        return;
    };
    let preview_id =
        insert_recurring_decision_preview_fixture(&state, user_id, &session_id).await;
    let runtime = state
        .open_postgres_repository_runtime("recurring-decision-current-version")
        .expect("postgres runtime");
    let pool = runtime.pool();
    let canonical_user = UserId::new(user_id as u64).expect("positive user id");
    let before = get_preview_bill_by_id(pool, preview_id, canonical_user)
        .expect("preview lookup")
        .expect("preview row");

    let (put_status, put_body) = import_test_response(
        preview_recurring_match_put_runtime_handler(
            State(state.clone()),
            Path(preview_id),
            import_test_headers(user_id),
            Json(json!({
                "recurringId": 17,
                "candidate": {
                    "id": 17,
                    "name": "Monthly coffee",
                    "matchScore": 0.92,
                    "matchReasons": ["amount", "date"],
                    "matchedOccurrenceDate": "2026-08-17"
                },
                "expectedState": {
                    "sessionId": session_id,
                    "rowVersion": before.version
                },
                "responseMode": "preview-item"
            })),
        )
        .await,
    )
    .await;
    assert_eq!(put_status, StatusCode::OK, "body: {put_body}");
    assert_eq!(put_body["data"]["previewItem"]["id"], preview_id);
    assert_eq!(put_body["data"]["previewItem"]["row_version"], before.version + 1);
    assert_eq!(put_body["data"]["previewItem"]["preview_recurring_id"], 17);
    assert_eq!(
        put_body["data"]["previewItem"]["preview_recurring_name"],
        "Monthly coffee"
    );

    let after_put = get_preview_bill_by_id(pool, preview_id, canonical_user)
        .expect("preview lookup after put")
        .expect("preview row after put");
    assert_eq!(after_put.version, before.version + 1);
    assert_eq!(after_put.preview_recurring_id, Some(17));

    let (delete_status, delete_body) = import_test_response(
        preview_recurring_match_delete_runtime_handler(
            State(state.clone()),
            Path(preview_id),
            import_test_headers(user_id),
            Json(json!({
                "expectedState": {
                    "sessionId": session_id,
                    "rowVersion": after_put.version
                },
                "responseMode": "preview-item"
            })),
        )
        .await,
    )
    .await;
    assert_eq!(delete_status, StatusCode::OK, "body: {delete_body}");
    assert_eq!(
        delete_body["data"]["previewItem"]["row_version"],
        after_put.version + 1
    );
    assert!(delete_body["data"]["previewItem"]["preview_recurring_id"].is_null());

    let after_delete = get_preview_bill_by_id(pool, preview_id, canonical_user)
        .expect("preview lookup after delete")
        .expect("preview row after delete");
    let (missing_status, missing_body) = import_test_response(
        preview_recurring_match_put_runtime_handler(
            State(state),
            Path(preview_id),
            import_test_headers(user_id),
            Json(json!({
                "recurringId": 23,
                "expectedState": { "sessionId": session_id },
                "responseMode": "preview-item"
            })),
        )
        .await,
    )
    .await;
    assert_eq!(
        missing_status,
        StatusCode::PRECONDITION_REQUIRED,
        "body: {missing_body}"
    );
    assert_eq!(missing_body["code"], "PREVIEW_ROW_VERSION_REQUIRED");
    let after_missing = get_preview_bill_by_id(pool, preview_id, canonical_user)
        .expect("preview lookup after missing token")
        .expect("preview row after missing token");
    assert_eq!(after_missing.version, after_delete.version);
    assert_eq!(after_missing.preview_recurring_id, after_delete.preview_recurring_id);
}

#[tokio::test(flavor = "multi_thread")]
async fn stale_recurring_decision_returns_latest_row_and_writes_nothing() {
    let Some((state, user_id, session_id)) = import_postgres_test_state().await else {
        return;
    };
    let preview_id =
        insert_recurring_decision_preview_fixture(&state, user_id, &session_id).await;
    let runtime = state
        .open_postgres_repository_runtime("recurring-decision-stale-version")
        .expect("postgres runtime");
    let pool = runtime.pool();
    let canonical_user = UserId::new(user_id as u64).expect("positive user id");
    let stale = get_preview_bill_by_id(pool, preview_id, canonical_user)
        .expect("stale preview lookup")
        .expect("stale preview row");
    let concurrent_patch = ImportPreviewPatch::new(preview_id).with_change(
        ImportPreviewPatchField::Description,
        ImportPreviewPatchValue::Text("newer recurring description".into()),
    );
    assert!(
        update_preview_bill(pool, &session_id, canonical_user, &concurrent_patch)
            .expect("concurrent preview update")
    );
    let latest = get_preview_bill_by_id(pool, preview_id, canonical_user)
        .expect("latest preview lookup")
        .expect("latest preview row");

    let (status, body) = import_test_response(
        preview_recurring_match_put_runtime_handler(
            State(state),
            Path(preview_id),
            import_test_headers(user_id),
            Json(json!({
                "recurringId": 17,
                "expectedState": {
                    "sessionId": session_id,
                    "rowVersion": stale.version
                },
                "responseMode": "preview-item"
            })),
        )
        .await,
    )
    .await;

    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
    assert_eq!(body["code"], "PREVIEW_ROW_VERSION_CONFLICT");
    assert_eq!(body["data"]["expected_row_version"], stale.version);
    assert_eq!(body["data"]["actual_row_version"], latest.version);
    assert_eq!(body["data"]["previewItem"]["id"], preview_id);
    assert_eq!(
        body["data"]["previewItem"]["preview_description"],
        "newer recurring description"
    );

    let after = get_preview_bill_by_id(pool, preview_id, canonical_user)
        .expect("preview lookup after stale request")
        .expect("preview row after stale request");
    assert_eq!(after, latest);
    assert_eq!(after.preview_recurring_id, None);
}
