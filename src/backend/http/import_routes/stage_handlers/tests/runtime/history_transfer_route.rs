async fn history_transfer_route_ledger_snapshot(pool: &PostgresPool, user_id: i64) -> Value {
    sqlx::query_scalar(
        "SELECT COALESCE(jsonb_agg(to_jsonb(bill) ORDER BY bill.id), '[]'::jsonb) FROM bills bill WHERE bill.user_id=$1",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await
    .expect("read isolated user's original ledger rows")
}

#[tokio::test(flavor = "multi_thread")]
async fn dedup_router_stages_one_pending_history_transfer_without_mutating_ledger() {
    use tower::ServiceExt as _;

    let (state, user_id, session_id) = import_postgres_test_state()
        .await
        .expect("isolated PostgreSQL fixture");
    let runtime = state
        .open_postgres_repository_runtime("history-transfer-route")
        .expect("isolated runtime");
    let pool = runtime.pool();
    let user = UserId::new(user_id as u64).expect("positive user ID");
    let mut accounts = Vec::<i64>::new();
    for name in ["Synthetic history outgoing", "Synthetic import incoming"] {
        accounts.push(
            sqlx::query_scalar(
                "INSERT INTO accounts (user_id,name,account_type,currency,is_active) VALUES ($1,$2,'cash','CNY',true) RETURNING id",
            )
            .bind(user_id)
            .bind(name)
            .fetch_one(pool)
            .await
            .expect("insert active CNY account"),
        );
    }
    let (history_account, import_account) = (accounts[0], accounts[1]);
    assert_ne!(history_account, import_account);
    let transfer_category: i64 = sqlx::query_scalar(
        "INSERT INTO categories (user_id,name,category_type,path,is_active) VALUES ($1,'Synthetic transfer','4','Synthetic transfer',true) RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await
    .expect("insert transfer category");
    let template_id = bill_analyser_db::insert_parser_template(
        pool,
        &session_id,
        user,
        &bill_analyser_db::ImportParserTemplateDraft {
            parser_date: "2026-10-03 12:00:40".into(),
            parser_amount_cents: 12_346, // The incoming leg differs by one cent.
            parser_type: "收入".into(),
            parser_id: "alipay".into(),
            parser_account_id: import_account.to_string(),
            parser_counterparty: "Synthetic receiving leg".into(),
            parser_description: "Synthetic deposit".into(),
            ..Default::default()
        },
    )
    .expect("insert incoming standard row, using its real identity");
    let history_version = 17_i64;
    // Anchor to the stored instant, before it is formatted for parsing. This
    // gives a ten-second separation even if the server timezone changes.
    let history_id: i64 = sqlx::query_scalar(
        r#"INSERT INTO bills
           (user_id, occurred_at, amount_cents, direction, transaction_type,
            source_account_id, account_id, version, merchant, description, standard_payload)
           SELECT $1, r.occurred_at - INTERVAL '10 seconds', 12345, 'expense', 'expense',
                  $3, $3, $4, 'Synthetic sending leg', 'Synthetic withdrawal', '{"currency":"CNY"}'::jsonb
           FROM import_standard_rows r WHERE r.user_id=$1 AND r.id=$2
           RETURNING id"#,
    )
    .bind(user_id)
    .bind(template_id)
    .bind(history_account)
    .bind(history_version)
    .fetch_one(pool)
    .await
    .expect("insert a real isolated ledger expense");
    let before = history_transfer_route_ledger_snapshot(pool, user_id).await;
    assert_eq!(before.as_array().unwrap().len(), 1);
    let original = &before[0];
    assert_eq!(original["id"], history_id);
    assert_eq!(original["version"], history_version);
    assert_eq!(original["amount_cents"], 12_345);
    assert_eq!(original["direction"], "expense");
    assert_eq!(original["source_account_id"], history_account);

    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/bills/import/v2/dedup")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            json!({"session_id": session_id, "include_preview": true}).to_string(),
        ))
        .expect("build dedup request");
    request.headers_mut().extend(import_test_headers(user_id));
    let response = import_runtime_router()
        .with_state(state.clone())
        .oneshot(request)
        .await
        .expect("route request");
    let (status, body) = import_test_response(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["match_stats"]["database_candidates"], 1);
    let rows = body["data"]["preview"]
        .as_array()
        .expect("response preview rows");
    assert_eq!(rows.len(), 1, "{body}");
    let row = &rows[0];
    let preview_id = row["id"].as_i64().expect("public preview ID");
    assert_eq!(row["preview_type"], "转账");
    assert_eq!(row["preview_amount_cents"], 12_345);
    assert_eq!(row["preview_destination_amount_cents"], 12_346);
    assert_eq!(row["preview_source_account_id"], history_account);
    assert_eq!(row["preview_destination_account_id"], import_account);
    assert_eq!(row["category_id"], transfer_category);
    assert_eq!(row["dedup_source_ids"], json!([template_id]));
    assert_eq!(row["preview_selected"], false);
    assert_eq!(row["dedup_type"], "transfer_cross_batch");

    let feedback = &row["preview_matching_feedback"];
    let reconciliation = &feedback["reconciliation"];
    let candidate_id = reconciliation["candidate_id"]
        .as_str()
        .expect("transfer candidate ID");
    assert!(candidate_id.starts_with(&format!("reconcile:import:transfer:bill:{history_id}:")));
    let date = row["preview_date"].as_str().expect("preview date");
    let group_key = format!(
        "import_reconciliation:transfer:bill:{history_id}:amount:123.46:{}",
        &date[..10]
    );
    assert_eq!(reconciliation["group_key"], group_key);
    assert_eq!(reconciliation["candidate_type"], "transfer");
    assert_eq!(reconciliation["history_bill_id"], history_id);
    assert_eq!(reconciliation["history_bill_version"], history_version);
    assert_eq!(reconciliation["history_role"], "outgoing");
    assert_eq!(reconciliation["import_role"], "incoming");
    assert_eq!(
        reconciliation["planned_operation"],
        "merge_transfer_history"
    );
    assert_eq!(reconciliation["time_diff_seconds"], 10);
    assert_eq!(reconciliation["review_status"], "pending");
    assert_eq!(feedback["transfer"]["review_status"], "pending");
    let chain = &feedback["dedup"]["source_chain"];
    assert_eq!(chain[0]["role"], "current_bill_outgoing");
    assert_eq!(chain[0]["history_bill_id"], history_id);
    assert_eq!(chain[0]["amount_cents"], -12_345);
    assert_eq!(chain[1]["role"], "import_incoming");
    assert_eq!(chain[1]["template_id"], template_id.to_string());
    assert_eq!(chain[1]["amount_cents"], 12_346);

    let stored = bill_analyser_db::get_preview_bill_by_id(pool, preview_id, user)
        .expect("read staged preview")
        .expect("preview row exists");
    assert_eq!(stored.version, row["row_version"].as_i64().unwrap());
    assert!(!stored.preview_selected);
    assert_eq!(stored.preview_source_account_id, Some(history_account));
    assert_eq!(stored.preview_destination_account_id, Some(import_account));
    assert_eq!(&stored.preview_matching_feedback, feedback);
    let materializations =
        bill_analyser_db::get_import_history_materializations_by_session(pool, &session_id, user)
            .expect("read version-bound pending history materialization");
    assert_eq!(materializations.len(), 1);
    let plan = &materializations[0];
    assert_eq!(plan.history_bill_id, history_id);
    assert_eq!(plan.history_bill_version, history_version);
    let payload = &plan.materialized_payload;
    assert_eq!(payload["operation"], "merge_transfer_history");
    assert_eq!(payload["candidate_id"], candidate_id);
    assert_eq!(payload["group_key"], group_key);
    assert_eq!(payload["history_role"], "outgoing");
    assert_eq!(payload["import_role"], "incoming");
    assert_eq!(payload["history_snapshot"]["id"], history_id);
    assert_eq!(payload["history_snapshot"]["version"], history_version);
    assert_eq!(payload["history_snapshot"]["amount_cents"], 12_345);
    assert_eq!(payload["history_snapshot"]["direction"], "expense");
    assert_eq!(
        payload["history_snapshot"]["source_account_id"],
        history_account
    );
    assert_eq!(payload["merged_preview"]["preview_selected"], false);
    assert_eq!(payload["merged_preview"]["preview_amount_cents"], 12_345);
    assert_eq!(
        payload["merged_preview"]["preview_destination_amount_cents"],
        12_346
    );
    assert_eq!(
        history_transfer_route_ledger_snapshot(pool, user_id).await,
        before
    );
}
