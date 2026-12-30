#[tokio::test(flavor = "multi_thread")]
async fn dedup_http_route_persists_history_duplicate_preview_without_rewriting_ledger() {
    use tower::ServiceExt;

    let (state, user_id, session_id) = import_postgres_test_state()
        .await
        .expect("isolated PostgreSQL test state");
    let runtime = state
        .open_postgres_repository_runtime("history-duplicate-route")
        .expect("postgres runtime");
    let pool = runtime.pool();
    let user = UserId::new(user_id as u64).expect("positive test user ID");
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (user_id, name, account_type, currency)
         VALUES ($1, '历史重复回归账户', 'cash', 'CNY') RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await
    .expect("seed historical source account");
    let template_id = bill_analyser_db::insert_parser_template(
        pool,
        &session_id,
        user,
        &bill_analyser_db::ImportParserTemplateDraft {
            parser_date: "2040-04-12 12:00:10".into(),
            parser_amount_cents: -4_250,
            parser_type: "支出".into(),
            parser_id: "alipay".into(),
            parser_counterparty: "回归咖啡店".into(),
            parser_description: "手冲咖啡小票".into(),
            parser_account_id: account_id.to_string(),
            ..Default::default()
        },
    )
    .expect("seed a standard import row");

    // Offset the stored standard-row time so the two seeds agree in any PG time zone.
    // The other historical bill shares the text and time but differs in amount.
    let history = sqlx::query_as::<_, (i64, i64, i64)>(
        r#"
        INSERT INTO bills (
            user_id, occurred_at, amount_cents, direction, transaction_type,
            account_id, source_account_id, merchant, description, version
        )
        SELECT sr.user_id, sr.occurred_at - INTERVAL '10 seconds', seeded.amount_cents,
               'expense', 'expense', $3, $3, '回归咖啡店', '手冲咖啡', 7
        FROM import_standard_rows sr
        CROSS JOIN (VALUES (4250), (9900)) AS seeded(amount_cents)
        WHERE sr.user_id = $1 AND sr.id = $2
        RETURNING id, version, amount_cents
        "#,
    )
    .bind(user_id)
    .bind(template_id)
    .bind(account_id)
    .fetch_all(pool)
    .await
    .expect("seed matching and unrelated historical bills");
    assert_eq!(history.len(), 2);
    let &(history_id, history_version, _) = history
        .iter()
        .find(|(_, _, amount_cents)| *amount_cents == 4250)
        .expect("matching historical bill");
    const LEDGER_SNAPSHOT: &str =
        "SELECT jsonb_agg(to_jsonb(bill) ORDER BY bill.id) FROM bills bill WHERE bill.user_id = $1";
    let before: Value = sqlx::query_scalar(LEDGER_SNAPSHOT)
        .bind(user_id)
        .fetch_one(pool)
        .await
        .expect("snapshot this user's ledger before preview");

    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/bills/import/v2/dedup");
    request
        .headers_mut()
        .expect("dedup request headers")
        .extend(import_test_headers(user_id));
    let response = import_runtime_router()
        .with_state(state)
        .oneshot(
            request
                .header(axum::http::header::CONTENT_TYPE, "application/json")
                .body(axum::body::Body::from(
                    json!({"session_id": session_id, "include_preview": true}).to_string(),
                ))
                .expect("build authenticated dedup request"),
        )
        .await
        .expect("call production import router");
    let (status, body) = import_test_response(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["success"], true, "{body}");
    let data = &body["data"];
    assert_eq!(data["session_id"], session_id);
    assert_eq!(data["match_stats"]["database_candidates"], 1);
    let rows = data["preview"].as_array().expect("preview response rows");
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row["user_id"], user_id);
    assert_eq!(row["session_id"], session_id);
    assert_eq!(row["dedup_type"], "database_duplicate");
    assert_eq!(row["dedup_source_ids"], json!([template_id]));
    assert_eq!(row["preview_amount_cents"], 4250);
    assert_eq!(row["preview_source_account_id"], account_id);
    assert_eq!(row["preview_selected"], false);
    let candidate = &row["matching"]["reconciliation"];
    assert_eq!(candidate["candidate_type"], "duplicate");
    assert_eq!(candidate["history_bill_id"], history_id);
    assert_eq!(candidate["history_bill_version"], history_version);
    assert_eq!(candidate["planned_operation"], "update_history");
    assert_eq!(candidate["review_status"], "pending");
    assert_eq!(candidate["time_diff_seconds"], 10);
    let candidate_id = candidate["candidate_id"].as_str().expect("candidate ID");
    assert!(candidate_id.starts_with(&format!("reconcile:import:duplicate:bill:{history_id}:")));
    let group_key = candidate["group_key"]
        .as_str()
        .expect("candidate group key");
    assert!(group_key.starts_with(&format!(
        "import_reconciliation:duplicate:bill:{history_id}:"
    )));

    let stored_preview =
        get_preview_by_session(pool, &session_id, user, false).expect("read persisted preview");
    assert_eq!(stored_preview.len(), 1);
    assert_eq!(row["id"], stored_preview[0].id);
    assert_eq!(stored_preview[0].user_id, user_id);
    assert_eq!(stored_preview[0].session_id, session_id);
    assert_eq!(
        stored_preview[0].preview_matching_feedback["reconciliation"]["candidate_id"],
        candidate_id
    );

    let plans =
        bill_analyser_db::get_import_history_materializations_by_session(pool, &session_id, user)
            .expect("read synchronously persisted history plan");
    assert_eq!(plans.len(), 1);
    let plan = &plans[0];
    assert_eq!(plan.user_id, user_id);
    assert_eq!(plan.session_id, session_id);
    assert_eq!(plan.history_bill_id, history_id);
    assert_eq!(plan.history_bill_version, history_version);
    let payload = &plan.materialized_payload;
    assert_eq!(payload["candidate_id"], candidate_id);
    assert_eq!(payload["group_key"], group_key);
    assert_eq!(payload["operation"], "update_history");
    assert_eq!(
        payload["import_source_ids"],
        json!([template_id.to_string()])
    );
    assert_eq!(payload["history_snapshot"]["id"], history_id);
    assert_eq!(payload["history_snapshot"]["version"], history_version);
    assert_eq!(payload["history_snapshot"]["direction"], "expense");
    assert_eq!(payload["history_snapshot"]["source_account_id"], account_id);

    wait_for_decision_group_publication(pool, user_id, &session_id).await;
    let groups = bill_analyser_db::get_import_decision_groups_by_session(pool, &session_id, user)
        .expect("read completed decision group");
    let [group] = groups.as_slice() else {
        panic!("expected one history decision group")
    };
    assert_eq!(group.group_type, "historical_duplicate");
    assert_eq!(group.group_key, group_key);
    assert_eq!(group.base_preview_row_id, Some(stored_preview[0].id));
    assert_eq!(group.signal_payload["history_bill_id"], history_id);

    let standard_rows = get_import_standard_rows_by_session(pool, &session_id, user)
        .expect("read the processed standard row");
    assert_eq!(standard_rows.len(), 1);
    let standard_row = &standard_rows[0];
    assert_eq!(standard_row.id, template_id);
    assert_eq!(standard_row.user_id, user_id);
    assert_eq!(standard_row.session_id, session_id);
    assert_eq!(standard_row.parser_payload["parser_is_processed"], true);
    let session = bill_analyser_db::get_import_session(pool, &session_id, user)
        .expect("read the persisted import session")
        .expect("session exists");
    assert_eq!(session.user_id, user_id);
    assert_eq!(session.status, "preview");
    assert_eq!(
        (
            session.total_parsed,
            session.total_preview,
            session.total_confirmed
        ),
        (1, 1, 0)
    );

    let after: Value = sqlx::query_scalar(LEDGER_SNAPSHOT)
        .bind(user_id)
        .fetch_one(pool)
        .await
        .expect("snapshot this user's ledger after preview");
    assert_eq!(after, before, "the dedup route must not alter the ledger");
}
