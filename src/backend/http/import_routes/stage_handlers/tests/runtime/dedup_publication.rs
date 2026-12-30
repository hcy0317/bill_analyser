async fn wait_for_decision_group_publication(pool: &PostgresPool, user_id: i64, session: &str) {
    use std::time::Duration;
    // The worker may already have committed before the response is observed.
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let status: Option<String> = sqlx::query_scalar(
                "SELECT metadata#>>'{decision_group_materialization,status}' FROM import_sessions WHERE user_id=$1 AND session_key=$2",
            )
            .bind(user_id).bind(session).fetch_one(pool).await.unwrap();
            match status.as_deref() {
                Some("completed") => break,
                Some("pending") => tokio::time::sleep(Duration::from_millis(25)).await,
                other => panic!("unexpected decision materialization state: {other:?}"),
            }
        }
    }).await.expect("decision group materialization remained pending");
}

async fn call_publication_dedup(
    state: &HttpAppState,
    user_id: i64,
    session: &str,
    include: bool,
) -> Value {
    use tower::ServiceExt as _;
    let mut request = axum::http::Request::post("/api/bills/import/v2/dedup")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            json!({"session_id": session, "includePreview": include}).to_string(),
        ))
        .unwrap();
    request.headers_mut().extend(import_test_headers(user_id));
    let response = import_runtime_router()
        .with_state(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    let (status, body) = import_test_response(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["success"], true);
    let data = &body["data"];
    assert_eq!(data["session_id"], session);
    assert_eq!(data["preview_included"], include);
    assert_eq!(data["total"], 4);
    assert_eq!(data["after_dedup"], 3);
    assert_eq!(data["dedup_stats"]["removed"], 1);
    data.clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn dedup_replay_counts_persisted_rows_even_if_the_session_counter_is_stale() {
    let (state, user_id, session) = import_postgres_test_state().await.unwrap();
    let runtime = state
        .open_postgres_repository_runtime("dedup-replay-count")
        .unwrap();
    let pool = runtime.pool();
    let user = UserId::new(user_id as u64).unwrap();
    let drafts = (1..=3)
        .map(|amount| ImportPreviewDraft {
            preview_date: "2040-03-01 12:00:00".into(),
            preview_type: "支出".into(),
            preview_amount_cents: amount,
            preview_selected: false,
            ..Default::default()
        })
        .collect::<Vec<_>>();
    bill_analyser_db::insert_preview_bills_batch(pool, &session, user, &drafts).unwrap();
    sqlx::query(
        "UPDATE import_sessions SET status='preview', total_parsed=4, total_preview=2
         WHERE user_id=$1 AND session_key=$2",
    )
    .bind(user_id)
    .bind(&session)
    .execute(pool)
    .await
    .unwrap();

    let replay = call_publication_dedup(&state, user_id, &session, false).await;
    assert_eq!(replay["match_stats"]["idempotent_replay"], true);
    assert_eq!(replay["preview"], json!([]));
    assert_eq!(replay["after_dedup"], 3);
    assert_eq!(replay["dedup_stats"]["removed"], 1);

    // 计数和整页两条读取路径都必须校验归属，失败时不能以零行或缓存的计数返回成功。
    let other_user = UserId::new(user.get() + 1).unwrap();
    for include in [false, true] {
        let error = read_dedup_replay_preview(pool, &session, other_user, include).unwrap_err();
        assert_eq!(error.status_code, 500);
        assert_eq!(error.body["success"], false);
        assert_eq!(error.body["error"], "Rust import route runtime DB error");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn dedup_route_publishes_once_and_replays_persisted_preview() {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt as _;

    const PURCHASE: &[u8] = concat!(
        "支付宝交易记录明细查询\n",
        "交易时间,交易对方,商品说明,收/支,金额(元),交易订单号,商家订单号\n",
        "2040-02-26 12:00:00,合成店铺,账单夹具,支出,12.34,SYNTHETIC-A,\n",
        "2040-03-01 12:00:00,合成店铺,账单夹具,支出,23.45,SYNTHETIC-B,\n",
    )
    .as_bytes();
    const RESEND_FILENAME: &str = r"synthetic-fixture\resend.csv";
    const RESEND: &[u8] = concat!(
        "支付宝交易记录明细查询\n",
        "交易时间,交易对方,商品说明,收/支,金额(元),交易订单号,商家订单号\n",
        "2040-02-24 12:00:00,合成店铺,账单夹具,支出,34.56,SYNTHETIC-C,\n",
        "2040-02-26 12:00:00,合成店铺,账单夹具,支出,12.34,SYNTHETIC-A,\n",
    )
    .as_bytes();
    let (state, user_id, base) = import_postgres_test_state()
        .await
        .expect("isolated PostgreSQL fixture");
    let session = format!("{base}-publication");
    let user = UserId::new(user_id as u64).unwrap();
    let runtime = state
        .open_postgres_repository_runtime("dedup-publication")
        .unwrap();
    let pool = runtime.pool();
    let category_id: i64 = sqlx::query_scalar(
        "INSERT INTO categories (user_id,name,category_type,path,is_active)
         VALUES ($1,'Synthetic purchase','3','Synthetic purchase',true) RETURNING id",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO category_rules (user_id,category_id,name,rule_expression,priority,enabled)
         VALUES ($1,$2,'Synthetic purchase',$3,1,true)",
    )
    .bind(user_id)
    .bind(category_id)
    .bind(json!({"expression": "OR={账单夹具}", "regex_enabled": false}))
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO bills (user_id, occurred_at, amount_cents, direction, description, version, category_id)
         VALUES ($1, '2039-01-01T12:00:00Z', 500, 'expense', 'synthetic prior bill', 7, $2)",
    )
    .bind(user_id)
    .bind(category_id)
    .execute(pool)
    .await
    .unwrap();
    let ledger_before = history_transfer_route_ledger_snapshot(pool, user_id).await;
    let (status, body) = recognized_empty_statement_upload(
        &state,
        user_id,
        &session,
        &[("purchase.csv", PURCHASE), (RESEND_FILENAME, RESEND)],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["parsed_count"], 4);
    let files = body["data"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    for file in files {
        assert_eq!(file["parser_id"], "alipay");
        assert_eq!(file["parsed_count"], 2);
        assert!(file.get("source_index").is_none());
    }
    let templates = get_unprocessed_templates_for_dedup(pool, &session, user).unwrap();
    assert_eq!(templates.len(), 4);

    // Read Stage 1 provenance from the actual files, not from public preview fields.
    let read_staged = || {
        sqlx::query_as::<_, (i64, String, String, i64, i64, i64)>(
            "SELECT r.id, src.original_file_name, src.parser_id, r.amount_cents,
                    src.id, src.version
             FROM import_standard_rows r
             JOIN import_sources src ON src.id = r.source_id
                 AND src.session_id = r.session_id AND src.user_id = r.user_id
             JOIN import_sessions s ON s.id = r.session_id AND s.user_id = r.user_id
             WHERE s.user_id = $1 AND s.session_key = $2
             ORDER BY src.source_index, r.source_row_index",
        )
        .bind(user_id)
        .bind(&session)
        .fetch_all(pool)
    };
    let staged = read_staged().await.unwrap();
    assert_eq!(
        staged
            .iter()
            .map(|(_, file, parser, cents, ..)| (file.as_str(), parser.as_str(), *cents))
            .collect::<Vec<_>>(),
        [
            ("purchase.csv", "alipay", -1_234),
            ("purchase.csv", "alipay", -2_345),
            (RESEND_FILENAME, "alipay", -3_456),
            (RESEND_FILENAME, "alipay", -1_234),
        ]
    );

    let old_base_rows = [1, 2].map(|index| {
        let (id, _, _, _, source_id, source_version) = &staged[index];
        let evidence = templates
            .iter()
            .find(|template| template.id == *id)
            .and_then(|template| template.preview_base_row);
        assert_eq!(
            evidence.map(|base| (base.standard_row_id, base.source_id, base.source_version)),
            Some((*id, *source_id, *source_version))
        );
        evidence
    });

    let published = call_publication_dedup(&state, user_id, &session, true).await;
    assert_eq!(published["dedup_stats"]["duplicates"], 1);
    wait_for_decision_group_publication(pool, user_id, &session).await;
    let stored = get_preview_by_session(pool, &session, user, false).unwrap();
    let preview = published["preview"].as_array().unwrap();
    assert_eq!(stored.len(), 3);
    assert_eq!(preview.len(), 3);
    for (item, row) in preview.iter().zip(&stored) {
        assert_eq!(item["id"], row.id);
        assert_eq!(item["row_version"], row.version);
        assert_eq!(item["preview_parser_id"], "alipay");
        assert_eq!(item["preview_counterparty"], "合成店铺");
        assert_eq!(item["preview_description"], "账单夹具 | 合成店铺 | 支出");
        assert!(item.get("base_standard_row_id").is_none());
        assert!(item.get("source_id").is_none());
        assert!(item.get("source_row_index").is_none());
        assert!(item.get("source_index").is_none());
        assert!(item.get("source_version").is_none());
        assert!(item.get("preview_base_row").is_none());
        assert_eq!(
            item["dedup_type"],
            if row.preview_amount_cents == 1_234 {
                "exact"
            } else {
                "remaining"
            }
        );
    }
    let read_links = || {
        sqlx::query_as::<_, (i64, i64, Option<i64>)>(
            "SELECT p.id, p.amount_cents, p.base_standard_row_id
             FROM import_preview_rows p
             JOIN import_sessions s ON s.id = p.session_id AND s.user_id = p.user_id
             WHERE s.user_id = $1 AND s.session_key = $2
             ORDER BY p.occurred_at, p.id",
        )
        .bind(user_id)
        .bind(&session)
        .fetch_all(pool)
    };
    let links = read_links().await.unwrap();
    assert_eq!(
        links,
        [
            (stored[0].id, 3_456, Some(staged[2].0)), // resend.csv only
            (stored[1].id, 1_234, None),              // synthesized from both files
            (stored[2].id, 2_345, Some(staged[1].0)), // purchase.csv only
        ]
    );
    let read_session = || get_import_session(pool, &session, user).unwrap().unwrap();
    let first = read_session();
    assert_eq!(first.status, "preview");
    assert_eq!(
        (
            first.total_parsed,
            first.total_preview,
            first.total_confirmed
        ),
        (4, 3, 0)
    );
    let processed = get_import_standard_rows_by_session(pool, &session, user).unwrap();
    assert_eq!(processed.len(), 4);
    assert!(processed
        .iter()
        .all(|r| r.parser_payload["parser_is_processed"] == true));
    assert_eq!(read_staged().await.unwrap(), staged); // Processing does not change source versions.

    for include in [false, true] {
        let replay = call_publication_dedup(&state, user_id, &session, include).await;
        assert_eq!(replay["match_stats"]["idempotent_replay"], true);
        assert_eq!(
            replay["preview"],
            if include {
                published["preview"].clone()
            } else {
                json!([])
            }
        );
        assert_eq!(read_session().version, first.version);
        assert_eq!(
            get_preview_by_session(pool, &session, user, false).unwrap(),
            stored
        );
        assert_eq!(read_links().await.unwrap(), links);
    }

    let app = import_runtime_router().with_state(state);
    let send = |mut request: Request<Body>| {
        request.headers_mut().extend(import_test_headers(user_id));
        app.clone().oneshot(request)
    };
    let get_preview = |key: &str, query: &str| {
        let request = Request::get(format!("/api/bills/import/v2/preview/{key}{query}"))
            .body(Body::empty())
            .unwrap();
        send(request)
    };
    let source_query = |source: &Value| {
        format!(
            "source_id={}&source_version={}",
            source["source_id"], source["source_version"]
        )
    };
    let assert_source_page =
        async |key: &str, filters: &str, page: usize, total: usize, rows: &[(i64, i64)]| {
            let query = format!("?{filters}&page={page}&page_size=1");
            let response = get_preview(key, &query).await.unwrap();
            let (status, body) = import_test_response(response).await;
            assert_eq!(status, StatusCode::OK, "{query}: {body}");
            assert_eq!(body["success"], true, "{query}");
            let data = &body["data"];
            assert_eq!(data["page"], page, "{query}");
            assert_eq!(data["page_size"], 1, "{query}");
            assert_eq!(data["total"], total, "{query}");
            assert_eq!(data["metadata"]["counts"]["total"], total, "{query}");
            let actual = data["preview"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    (
                        row["id"].as_i64().unwrap(),
                        row["row_version"].as_i64().unwrap(),
                    )
                })
                .collect::<Vec<_>>();
            assert_eq!(actual.as_slice(), rows, "{query}");
        };
    let read_public_preview = || async {
        let response = get_preview(&session, "").await.unwrap();
        let (status, body) = import_test_response(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["total"], 3);
        assert_eq!(body["data"]["preview"].as_array().unwrap().len(), 3);
        (
            body["data"]["preview"].clone(),
            body["data"]["metadata"]["selection_hash"]
                .as_str()
                .expect("public selection token")
                .to_owned(),
        )
    };
    let put_preview = |action: &str, payload: Value| {
        let request = Request::put(format!("/api/bills/import/v2/preview/{session}/{action}"))
            .header("content-type", "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap();
        send(request)
    };
    let source_account_payload = |row: &Value, source: &Value, account_id: i64| {
        json!({
            "id": row["id"],
            "expected_row_version": row["row_version"],
            "expected_source": {
                "source_id": source["source_id"],
                "source_version": source["source_version"],
            },
            "preview_source_account_id": account_id,
            "responseMode": "item",
        })
    };
    let write_source_account = |row: &Value, source: &Value, account_id: i64| {
        put_preview("update", source_account_payload(row, source, account_id))
    };
    let post_generic = |bills: Value| {
        let request = Request::post("/api/bills/import/v2/parse_generic")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"session_id": &session, "bills": bills}).to_string(),
            ))
            .unwrap();
        send(request)
    };
    let get_sources = |key: &str, requester: Option<i64>| {
        let mut request = Request::get(format!("/api/bills/import/v2/preview/{key}/sources"))
            .body(Body::empty())
            .unwrap();
        if let Some(requester) = requester {
            request.headers_mut().extend(import_test_headers(requester));
        }
        app.clone().oneshot(request)
    };
    let read_public_sources = || async {
        let response = get_sources(&session, Some(user_id)).await.unwrap();
        let (status, body) = import_test_response(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        // Independently count preview rows whose base address belongs to each source.
        let expected = sqlx::query_scalar::<_, Value>(
            "SELECT jsonb_build_object(
                 'source_id', src.id,
                 'source_index', src.source_index,
                 'source_version', src.version,
                 'filename', split_part(replace(src.original_file_name, chr(92), '/'), '/', -1),
                 'parser_id', src.parser_id,
                 'linked_preview_count', (
                     SELECT count(*) FROM import_preview_rows p
                     WHERE p.session_id = s.id AND p.user_id = s.user_id
                       AND p.base_standard_row_id IN (
                           SELECT r.id FROM import_standard_rows r
                           WHERE r.source_id = src.id AND r.session_id = s.id AND r.user_id = s.user_id
                       )
                 )
             )
             FROM import_sources src
             JOIN import_sessions s ON s.id = src.session_id AND s.user_id = src.user_id
             WHERE s.user_id = $1 AND s.session_key = $2
             ORDER BY src.source_index",
        )
        .bind(user_id)
        .bind(&session)
        .fetch_all(pool)
        .await
        .unwrap();
        assert_eq!(body, json!({"success": true, "data": expected}));
        body["data"].clone()
    };
    let mut expected_sources = read_public_sources().await;
    assert_eq!(expected_sources.as_array().unwrap().len(), 2);
    for (index, filename) in ["purchase.csv", "resend.csv"].into_iter().enumerate() {
        assert_eq!(expected_sources[index]["source_index"], index);
        assert_eq!(expected_sources[index]["filename"], filename);
        assert_eq!(expected_sources[index]["linked_preview_count"], 1);
    }

    let unauthorized = get_sources(&session, None).await.unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let (_, other_user_id, _) = import_postgres_test_state()
        .await
        .expect("second isolated PostgreSQL user");
    let missing = format!("{session}-missing");
    for key in [&session, &missing] {
        let response = get_sources(key, Some(other_user_id)).await.unwrap();
        let (status, body) = import_test_response(response).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(
            body,
            json!({"success": false, "error": "Session not found or expired"})
        );
    }
    let empty = get_sources(&base, Some(user_id)).await.unwrap();
    let (status, body) = import_test_response(empty).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({"success": true, "data": []}));

    let public_preview = read_public_preview().await;
    for (item, row) in public_preview.0.as_array().unwrap().iter().zip(&stored) {
        assert_eq!(item["id"], row.id);
        assert_eq!(item["row_version"], row.version);
    }
    let (status, body) = import_test_response(post_generic(json!([])).await.unwrap()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"], "No valid bills to parse");
    assert_eq!(read_links().await.unwrap(), links);
    assert_eq!(read_public_preview().await, public_preview);

    let insert_account = |owner: i64, name: &'static str| {
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO accounts (user_id,name,account_type,currency,is_active)
             VALUES ($1,$2,'cash','CNY',true) RETURNING id",
        )
        .bind(owner)
        .bind(name)
        .fetch_one(pool)
    };
    let account = insert_account(user_id, "Synthetic source").await.unwrap();
    let alternate = insert_account(user_id, "Synthetic alternate").await.unwrap();
    let foreign = insert_account(other_user_id, "Synthetic foreign").await.unwrap();
    let learning_counts = || {
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT (SELECT count(*) FROM llm_memory_events WHERE user_id = $1),
                    (SELECT count(*) FROM import_learning_samples WHERE user_id = $1)",
        )
        .bind(user_id)
        .fetch_one(pool)
    };
    let learning_before = learning_counts().await.unwrap();
    let row_for_amount = |cents: i64| {
        public_preview
            .0
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["preview_amount_cents"] == cents)
            .expect("published preview row")
    };
    let resend = row_for_amount(3_456);
    let merged = row_for_amount(1_234);
    let purchase = row_for_amount(2_345);
    let purchase_source = expected_sources[0].clone();
    let resend_source = expected_sources[1].clone();
    let purchase_query = source_query(&purchase_source);
    let resend_query = source_query(&resend_source);
    // Expected rows are backed by the actual preview -> standard row links above,
    // not guessed from parser, file order, or the source directory counts.
    for (source, staged_row, query, row) in [
        (&purchase_source, &staged[1], &purchase_query, &stored[2]),
        (&resend_source, &staged[2], &resend_query, &stored[0]),
    ] {
        assert_eq!(source["source_id"], staged_row.4);
        assert_eq!(source["source_version"], staged_row.5);
        assert_source_page(&session, query, 1, 1, &[(row.id, row.version)]).await;
        assert_source_page(&session, query, 2, 1, &[]).await;
    }
    let only_unrelated_ids = format!(
        "{resend_query}&preview_ids={},{}",
        purchase["id"], merged["id"]
    );
    assert_source_page(&session, &only_unrelated_ids, 1, 0, &[]).await;
    assert_source_page(&base, &resend_query, 1, 0, &[]).await;

    let source_id = &resend_source["source_id"];
    let source_version = &resend_source["source_version"];
    for query in [
        format!("?source_id={source_id}"),
        format!("?source_version={source_version}"),
        format!("?source_id=0&source_version={source_version}"),
        format!("?source_id={source_id}&source_version=-1"),
        format!("?source_id={source_id}&source_version="),
        format!("?source_id=not-an-id&source_version={source_version}"),
    ] {
        let response = get_preview(&session, &query).await.unwrap();
        let (status, body) = import_test_response(response).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
        assert_eq!(
            body,
            json!({"success": false, "error": "source_id and source_version must be provided together as positive integers"}),
            "{query}"
        );
    }

    let invalid_source =
        "expected_source must contain only positive integer source_id and source_version";
    let invalid_source_patch =
        "expected_source requires exactly one positive integer source account ID and no other preview changes";
    for (field, value, error) in [
        ("expected_source", Value::Null, invalid_source),
        (
            "expected_source",
            json!({"source_id": resend_source["source_id"]}),
            invalid_source,
        ),
        (
            "expected_source",
            json!({"source_id": resend_source["source_id"], "source_version": 0}),
            invalid_source,
        ),
        (
            "preview_source_account_id",
            json!(account.to_string()),
            invalid_source_patch,
        ),
        ("category_id", Value::Null, invalid_source_patch),
    ] {
        let mut payload = source_account_payload(resend, &resend_source, account);
        payload[field] = value;
        let (status, body) =
            import_test_response(put_preview("update", payload).await.unwrap()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field}: {body}");
        assert_eq!(body, json!({"success": false, "error": error}), "{field}");
    }
    assert_eq!(read_public_preview().await, public_preview);

    // Isolate the generation check while the link itself still exists.
    let mut mismatched_generation = resend_source.clone();
    mismatched_generation["source_version"] =
        json!(resend_source["source_version"].as_i64().unwrap() + 1);
    assert_source_page(&session, &source_query(&mismatched_generation), 1, 0, &[]).await;
    let source_conflict = json!({
        "success": false,
        "code": "IMPORT_PREVIEW_SOURCE_CONFLICT",
        "error": "Preview source changed or row is not eligible for source account binding; please refresh",
    });
    let foreign_account = json!({
        "success": false,
        "error": "Source account must be an active account owned by the current user",
    });
    for (case, row, source, account_id, expected_status, expected_body) in [
        (
            "other live source",
            resend,
            &purchase_source,
            account,
            StatusCode::CONFLICT,
            &source_conflict,
        ),
        (
            "wrong generation on a live source",
            resend,
            &mismatched_generation,
            account,
            StatusCode::CONFLICT,
            &source_conflict,
        ),
        (
            "merged row",
            merged,
            &resend_source,
            account,
            StatusCode::CONFLICT,
            &source_conflict,
        ),
        (
            "foreign account",
            resend,
            &resend_source,
            foreign,
            StatusCode::BAD_REQUEST,
            &foreign_account,
        ),
    ] {
        let (status, body) =
            import_test_response(write_source_account(row, source, account_id).await.unwrap())
                .await;
        assert_eq!(status, expected_status, "{case}: {body}");
        assert_eq!(&body, expected_body, "{case}");
        assert_eq!(read_public_preview().await, public_preview, "{case}");
    }

    // Restage both row positions of source 0 in place, including the linked one.
    let replacement = json!([
        {"date": "2040-04-01 12:00:00", "type": "支出", "amount": -45.67, "description": "synthetic replacement A"},
        {"date": "2040-04-02 12:00:00", "type": "支出", "amount": -56.78, "description": "synthetic replacement B"}
    ]);
    let (status, body) = import_test_response(post_generic(replacement).await.unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["session_id"], session);
    assert_eq!(body["data"]["parsed_count"], 2);
    let restaged = get_import_standard_rows_by_session(pool, &session, user).unwrap();
    assert_eq!(restaged.len(), processed.len());
    for (row, old) in restaged[..2].iter().zip(&processed[..2]) {
        assert_eq!(row.source_index, 0);
        assert_eq!(row.source_id, old.source_id);
        assert_eq!(row.source_row_index, old.source_row_index);
        assert_eq!(row.id, old.id);
        assert_eq!(row.parser_id, "rust-import");
    }
    assert_eq!(restaged[1].id, staged[1].0);
    assert_eq!(restaged[0].amount_cents, -4_567);
    assert_eq!(restaged[1].amount_cents, -5_678);
    assert_eq!(restaged[1].description, "synthetic replacement B");
    assert_eq!(restaged[2..], processed[2..]);
    let restaged_sql = read_staged().await.unwrap();
    assert_eq!(
        (restaged_sql[1].0, restaged_sql[1].4, restaged_sql[1].5),
        (staged[1].0, staged[1].4, staged[1].5 + 1)
    );
    assert_eq!(restaged_sql[2..], staged[2..]);

    let mut expected_links = links;
    expected_links[2].2 = None; // purchase.csv only; its reused row no longer describes this preview.
    assert_eq!(read_links().await.unwrap(), expected_links);
    assert_eq!(
        get_preview_by_session(pool, &session, user, false).unwrap(),
        stored
    );
    assert_eq!(read_public_preview().await, public_preview);

    expected_sources[0]["filename"] = json!("inline-standard-bills");
    expected_sources[0]["parser_id"] = json!("rust-import");
    expected_sources[0]["source_version"] = json!(staged[1].5 + 1);
    expected_sources[0]["linked_preview_count"] = json!(0);
    let current_sources = read_public_sources().await;
    assert_eq!(current_sources, expected_sources);
    assert_source_page(&session, &purchase_query, 1, 0, &[]).await; // Stale generation.
    assert_source_page(&session, &source_query(&current_sources[0]), 1, 0, &[]).await;
    assert_source_page(&session, &resend_query, 1, 1, &[(stored[0].id, stored[0].version)]).await;
    assert_eq!(read_public_preview().await, public_preview);

    // Restaging changed the source token but not this preview row's public CAS token.
    let (status, body) = import_test_response(
        write_source_account(purchase, &purchase_source, account)
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body, source_conflict);
    assert_eq!(read_public_preview().await, public_preview);

    // Explicitly select a row with an unrelated identity issue. A source-only
    // write must not clear the inactive category or silently deselect the row.
    sqlx::query("UPDATE categories SET is_active = false WHERE user_id = $1 AND id = $2")
        .bind(user_id)
        .bind(category_id)
        .execute(pool)
        .await
        .unwrap();
    let (status, body) = import_test_response(
        put_preview(
            "selection",
            json!({
                "selectionAction": "patch",
                "expected_selection_hash": public_preview.1,
                "selectedIds": [resend["id"]],
                "deselectedIds": [],
            }),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let selected_preview = read_public_preview().await;
    assert_ne!(selected_preview.1, public_preview.1);
    let position = selected_preview
        .0
        .as_array()
        .unwrap()
        .iter()
        .position(|row| row["id"] == resend["id"])
        .unwrap();
    let selected = &selected_preview.0[position];
    let resend_id = selected["id"].as_i64().expect("public preview id");
    let row_version = selected["row_version"].as_i64().expect("public row token");
    assert_eq!(selected["preview_selected"], true);
    assert_eq!(selected["dedup_type"], "remaining");
    assert_eq!(selected["category_id"], category_id);
    assert_eq!(selected["preview_amount_cents"], 3_456);
    assert!(selected["preview_source_account_id"].is_null());
    assert!(selected["preview_destination_account_id"].is_null());

    // A live source filter with no linked rows must not silently become an unscoped write.
    let (status, body) = import_test_response(
        put_preview(
            "selection",
            json!({
                "selectionAction": "select_none",
                "expected_selection_hash": selected_preview.1,
                "filters": {
                    "source_id": current_sources[0]["source_id"],
                    "source_version": current_sources[0]["source_version"],
                },
            }),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        body,
        json!({"success": false, "error": "source_id/source_version are read-only preview filters"})
    );
    assert_eq!(read_public_preview().await, selected_preview);

    // Compatibility reads prefer the payload description. Deliberately diverge
    // the physical column so an unrelated canonical rewrite is observable.
    sqlx::query(
        "UPDATE import_preview_rows SET description = 'Synthetic legacy storage description'
         WHERE id = $1 AND user_id = $2",
    )
    .bind(resend_id)
    .bind(user_id)
    .execute(pool)
    .await
    .unwrap();
    let read_business_columns = || {
        sqlx::query_scalar::<_, Value>(
            "SELECT to_jsonb(p) - ARRAY[
                        'account_id', 'version', 'updated_at', 'preview_payload',
                        'signal_parser', 'signal_platform_duplicate', 'signal_transfer',
                        'signal_history', 'signal_learning', 'signal_llm', 'signal_projection_version'
                    ]
             FROM import_preview_rows p WHERE p.id = $1 AND p.user_id = $2",
        )
        .bind(resend_id)
        .bind(user_id)
        .fetch_one(pool)
    };
    let business_before = read_business_columns().await.unwrap();
    assert_ne!(business_before["description"], selected["preview_description"]);

    let (status, body) = import_test_response(
        write_source_account(selected, &resend_source, account)
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["updated"], true);
    let latest = &body["data"]["previewItem"];
    assert_eq!(latest["id"], resend_id);
    assert_eq!(latest["row_version"], row_version + 1);
    assert_eq!(latest["preview_source_account_id"], account);
    assert_eq!(read_business_columns().await.unwrap(), business_before);
    let manual_fields = latest
        .pointer("/preview_matching_feedback/annotation/manual_fields")
        .and_then(Value::as_object)
        .expect("confirmed account ownership");
    assert_eq!(
        manual_fields
            .iter()
            .filter_map(|(field, owned)| (owned.as_bool() == Some(true)).then_some(field.as_str()))
            .collect::<Vec<_>>(),
        ["source_account_id"]
    );
    for field in [
        "preview_selected",
        "preview_type",
        "preview_amount_cents",
        "preview_destination_amount_cents",
        "preview_destination_account_id",
        "category_id",
        "preview_main_category",
        "preview_sub_category",
    ] {
        assert_eq!(latest[field], selected[field], "unexpected change to {field}");
    }
    let mut expected_preview = selected_preview.clone();
    expected_preview.0[position] = latest.clone();
    assert_eq!(read_public_preview().await, expected_preview);

    let (status, body) = import_test_response(
        write_source_account(latest, &resend_source, alternate)
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body, source_conflict);
    assert_eq!(read_public_preview().await, expected_preview);

    // A stale row token is still the ordinary row CAS conflict, even though
    // the now-populated source leg would also prevent rebinding.
    let (status, body) = import_test_response(
        write_source_account(selected, &resend_source, alternate)
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["success"], false);
    assert_eq!(body["code"], "PREVIEW_ROW_VERSION_CONFLICT");
    assert_eq!(body["data"]["expected_row_version"], row_version);
    assert_eq!(body["data"]["actual_row_version"], row_version + 1);
    assert_eq!(&body["data"]["previewItem"], latest);
    assert_eq!(read_public_preview().await, expected_preview);
    assert_eq!(read_links().await.unwrap(), expected_links);

    let account_legs = sqlx::query_as::<_, (i64, Option<i64>, Option<i64>, bool, Value)>(
        "SELECT p.id, p.account_id, p.transfer_target_account_id,
                p.selected, p.preview_payload->'preview_selected'
         FROM import_preview_rows p
         JOIN import_sessions s ON s.id = p.session_id AND s.user_id = p.user_id
         WHERE s.user_id = $1 AND s.session_key = $2
           AND (p.account_id IS NOT NULL OR p.transfer_target_account_id IS NOT NULL)",
    )
    .bind(user_id)
    .bind(&session)
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        account_legs,
        [(resend_id, Some(account), None, true, json!(true))]
    );
    assert_eq!(learning_counts().await.unwrap(), learning_before);

    // Finish a delayed publication with the evidence read before /parse_generic committed.
    // Both drafts survive, but only the untouched source still supports its link.
    let delayed_drafts = [&stored[2], &stored[0]].map(|row| ImportPreviewDraft {
        preview_date: row.preview_date.clone(),
        preview_type: row.preview_type.clone(),
        preview_amount_cents: row.preview_amount_cents,
        ..Default::default()
    });
    let required = old_base_rows.map(|base| {
        base.map(|base| bill_analyser_db::ImportPreviewBaseRow {
            require_current: true,
            ..base
        })
    });
    let before_replacement = read_session();
    // A current proof followed by a stale required proof rejects the entire
    // replacement. The previously published and manually edited rows survive.
    let mut strict_drafts = [delayed_drafts[1].clone(), delayed_drafts[0].clone()];
    for draft in &mut strict_drafts {
        draft.preview_source_account_id = Some(account);
    }
    let rejected = bill_analyser_db::import_staging::publish_stage2_preview_batch(
        pool,
        &session,
        user,
        &strict_drafts,
        &[required[1], required[0]],
        true,
    );
    assert!(matches!(
        rejected,
        Err(bill_analyser_db::DbError::PreviewSourceConflict)
    ));
    // The unchanged source proof alone cannot justify writing a foreign account.
    strict_drafts[0].preview_source_account_id = Some(foreign);
    let rejected = bill_analyser_db::import_staging::publish_stage2_preview_batch(
        pool,
        &session,
        user,
        &strict_drafts[..1],
        &required[1..],
        true,
    );
    assert!(matches!(
        rejected,
        Err(bill_analyser_db::DbError::PreviewSourceConflict)
    ));
    assert_eq!(read_links().await.unwrap(), expected_links);
    assert_eq!(read_public_preview().await, expected_preview);
    let after_rejected = read_session();
    assert_eq!(after_rejected.version, before_replacement.version);
    assert_eq!(
        after_rejected.total_preview,
        before_replacement.total_preview
    );

    assert_eq!(
        bill_analyser_db::insert_preview_bills_batch_with_base_rows(
            pool,
            &session,
            user,
            &delayed_drafts,
            &old_base_rows,
        )
        .unwrap(),
        2
    );
    let new_links = read_links()
        .await
        .unwrap()
        .into_iter()
        .filter(|(id, ..)| !stored.iter().any(|row| row.id == *id))
        .map(|(_, cents, base_id)| (cents, base_id))
        .collect::<Vec<_>>();
    assert_eq!(new_links, [(3_456, Some(staged[2].0)), (2_345, None)]);
    assert_eq!(
        history_transfer_route_ledger_snapshot(pool, user_id).await,
        ledger_before
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn preview_batch_rejects_base_rows_from_another_session_or_user() {
    use bill_analyser_db::insert_preview_bills_batch_with_base_rows;

    let (state, user_id, session) = import_postgres_test_state()
        .await
        .expect("isolated PostgreSQL fixture");
    let (_, other_user_id, _) = import_postgres_test_state()
        .await
        .expect("second isolated PostgreSQL user");
    let user = UserId::new(user_id as u64).unwrap();
    let other_user = UserId::new(other_user_id as u64).unwrap();
    let runtime = state
        .open_postgres_repository_runtime("preview-base-row-ownership")
        .unwrap();
    let pool = runtime.pool();
    let other_session = format!("{session}-other");
    for (key, owner) in [(&other_session, user), (&session, other_user)] {
        bill_analyser_db::create_import_session(
            pool,
            &ImportSessionDraft {
                session_id: key.to_owned(),
                user_id: owner,
                file_count: 1,
            },
        )
        .unwrap();
    }
    let stage_row = |key: &str, owner: UserId| {
        let id = bill_analyser_db::insert_parser_template(
            pool,
            key,
            owner,
            &bill_analyser_db::ImportParserTemplateDraft {
                parser_date: "2040-02-26 12:00:00".into(),
                parser_amount_cents: -1_234,
                parser_type: "支出".into(),
                parser_id: "alipay".into(),
                ..Default::default()
            },
        )
        .unwrap();
        get_unprocessed_templates_for_dedup(pool, key, owner)
            .unwrap()
            .into_iter()
            .find(|template| template.id == id)
            .and_then(|template| template.preview_base_row)
            .expect("staged row provenance")
    };
    let valid = stage_row(&session, user);
    let other_session_base = stage_row(&other_session, user);
    let other_user_base = stage_row(&session, other_user);
    let draft = |amount| ImportPreviewDraft {
        preview_date: "2040-02-26 12:00:00".into(),
        preview_type: "支出".into(),
        preview_amount_cents: amount,
        ..Default::default()
    };
    let drafts = [draft(1_234), draft(2_345)];
    let read_session = || get_import_session(pool, &session, user).unwrap().unwrap();
    let before = read_session();

    // A valid row first must not survive the invalid link later in the batch.
    // The foreign user's session deliberately has the same public session key.
    for (reason, invalid) in [
        ("same user, other session", other_session_base),
        ("other user, same session key", other_user_base),
    ] {
        let result = insert_preview_bills_batch_with_base_rows(
            pool,
            &session,
            user,
            &drafts,
            &[Some(valid), Some(invalid)],
        );
        assert!(
            matches!(result, Err(bill_analyser_db::DbError::InvalidOperation(_))),
            "{reason}: {result:?}"
        );
        assert!(get_preview_by_session(pool, &session, user, false)
            .unwrap()
            .is_empty());
        let after = read_session();
        assert_eq!(after.version, before.version);
        assert_eq!(after.total_preview, before.total_preview);
    }

    assert_eq!(
        insert_preview_bills_batch_with_base_rows(
            pool,
            &session,
            user,
            &drafts,
            &[Some(valid), None],
        )
        .unwrap(),
        2
    );
    let links = sqlx::query_as::<_, (i64, Option<i64>)>(
        "SELECT p.amount_cents, p.base_standard_row_id
         FROM import_preview_rows p
         JOIN import_sessions s ON s.id = p.session_id AND s.user_id = p.user_id
         WHERE s.user_id = $1 AND s.session_key = $2
         ORDER BY p.amount_cents",
    )
    .bind(user_id)
    .bind(&session)
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(links, [(1_234, Some(valid.standard_row_id)), (2_345, None)]);
}

#[allow(dead_code)]
mod parser_default_pdf_support {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tests/backend/parsers/pdf_support.rs"
    ));
}

fn synthetic_abc_account_statement(rows: &[(&str, &str, &str, &str, &str)]) -> Vec<u8> {
    let columns = [
        "交易日期",
        "交易时间",
        "交易摘要",
        "交易金额",
        "本次余额",
        "对手信息",
        "日志号",
        "交易渠道",
        "交易附言",
    ];
    let mut page = vec![
        (195.0, 790.0, "中国农业银行账户活期交易明细清单"),
        (50.0, 770.0, "币种：人民币"),
    ];
    let data = rows
        .iter()
        .enumerate()
        .map(|(index, &(date, summary, amount, balance, log))| {
            (
                [date, "123000", summary, amount, balance, "", log, "", ""],
                725.0 - 20.0 * index as f32,
            )
        });
    for (cells, y) in std::iter::once((columns, 745.0)).chain(data) {
        page.extend(
            cells
                .into_iter()
                .enumerate()
                .filter(|(_, value)| !value.is_empty())
                .map(|(index, value)| (50.0 + 50.0 * index as f32, y, value)),
        );
    }
    parser_default_pdf_support::pdf(&[page], false, None)
}

async fn parser_default_route_request(
    state: &HttpAppState,
    user_id: i64,
    method: &str,
    path: &str,
    payload: Option<String>,
) -> (StatusCode, Value) {
    use tower::ServiceExt as _;

    let request = axum::http::Request::builder().method(method).uri(path);
    let mut request = match payload {
        Some(payload) => request
            .header("content-type", "application/json")
            .body(axum::body::Body::from(payload)),
        None => request.body(axum::body::Body::empty()),
    }
    .unwrap();
    request.headers_mut().extend(import_test_headers(user_id));
    let response = import_runtime_router()
        .with_state(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    import_test_response(response).await
}

async fn parser_default_route_json(
    state: &HttpAppState,
    user_id: i64,
    method: &str,
    path: &str,
    payload: Option<Value>,
) -> Value {
    let (status, body) = parser_default_route_request(
        state,
        user_id,
        method,
        path,
        payload.map(|value| value.to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{method} {path}: {body}");
    assert_eq!(body["success"], true, "{method} {path}: {body}");
    body["data"].clone()
}

async fn parser_default_route_publish(
    state: &HttpAppState,
    pool: &PostgresPool,
    user_id: i64,
    session: &str,
    count: usize,
) -> Value {
    let dedup = parser_default_route_json(
        state,
        user_id,
        "POST",
        "/api/bills/import/v2/dedup",
        Some(json!({"session_id": session, "include_preview": true})),
    )
    .await;
    assert_eq!(dedup["total"], count);
    assert_eq!(dedup["after_dedup"], count);
    assert_eq!(dedup["match_stats"]["learning_applied"], 0);
    wait_for_decision_group_publication(pool, user_id, session).await;
    let page = parser_default_route_json(
        state,
        user_id,
        "GET",
        &format!("/api/bills/import/v2/preview/{session}"),
        None,
    )
    .await;
    assert_eq!(page["total"], count);
    let mut actual = page["preview"].as_array().unwrap().clone();
    let mut published = dedup["preview"].as_array().unwrap().clone();
    actual.sort_unstable_by_key(|row| row["id"].as_i64().unwrap());
    published.sort_unstable_by_key(|row| row["id"].as_i64().unwrap());
    assert_eq!(actual, published);
    page["preview"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn parser_account_default_requires_observed_dedicated_upload_and_abstaining_rules_stay_empty() {
    const SETTINGS: &str = "/api/bills/import/v2/parser-account-defaults";
    const RECEIPTS: &str = "synthetic-abc-receipts.pdf";
    const PAYMENTS: &str = "synthetic-abc-payments.pdf";
    let receipts = synthetic_abc_account_statement(&[
        ("20410101", "唯一规则", "+34.56", "100.00", "T000000001"),
        ("20410201", "合成收入", "+12.34", "112.34", "T000000002"),
    ]);
    let payments = synthetic_abc_account_statement(&[
        ("20410301", "合成支出", "-23.45", "111.11", "T000000003"),
        ("20410401", "冲突规则", "-45.67", "65.44", "T000000004"),
        ("20410501", "唯一规则", "-56.78", "8.66", "T000000005"),
    ]);
    let (state, owner, inline_session) = import_postgres_test_state()
        .await
        .expect("isolated PostgreSQL fixture");
    let (_, other_user, other_session) = import_postgres_test_state()
        .await
        .expect("second isolated PostgreSQL fixture");
    let runtime = state
        .open_postgres_repository_runtime("parser-account-default-contract")
        .unwrap();
    let pool = runtime.pool();
    let insert_account = |user_id: i64, name: &'static str| {
        sqlx::query_scalar::<_, i64>(
            "INSERT INTO accounts (user_id,name,account_type,currency,is_active)
             VALUES ($1,$2,'cash','CNY',true) RETURNING id",
        )
        .bind(user_id)
        .bind(name)
        .fetch_one(pool)
    };
    let default = insert_account(owner, "Synthetic ABC default").await.unwrap();
    let rule = insert_account(owner, "Synthetic rule account").await.unwrap();
    let existing = insert_account(owner, "Synthetic prior account").await.unwrap();
    let old_default = insert_account(other_user, "Synthetic old profile default").await.unwrap();
    let inactive = insert_account(owner, "Synthetic inactive account").await.unwrap();
    sqlx::query("UPDATE accounts SET is_active = false WHERE user_id = $1 AND id = $2")
        .bind(owner)
        .bind(inactive)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET metadata = jsonb_build_object('default_account_id', $2::bigint) WHERE id = $1")
        .bind(other_user)
        .bind(old_default)
        .execute(pool)
        .await
        .unwrap();
    let configured = parser_default_route_json(
        &state,
        owner,
        "PUT",
        SETTINGS,
        Some(json!({"parser_id": "abc", "source_account_id": default})),
    )
    .await;
    assert_eq!(configured["source_account_id"], default);
    assert_eq!(configured["parser_id"], "abc");
    let active_owned_error = "source_account_id must identify an active account owned by the current user";
    let valid_payload = json!({"parser_id": "abc", "source_account_id": default});
    for (payload, error) in [
        (
            json!({"parser_id": "abc", "source_account_id": old_default}).to_string(),
            active_owned_error,
        ),
        (
            json!({"parser_id": "abc", "source_account_id": inactive}).to_string(),
            active_owned_error,
        ),
        (
            format!("{valid_payload} null"),
            "Expected parser_id and an explicit source_account_id (positive integer or null)",
        ),
        (
            json!({"parser_id": "ABC", "source_account_id": default}).to_string(),
            "Invalid dedicated parser_id",
        ),
        (
            json!({"parser_id": "abc", "source_account_id": 0}).to_string(),
            "source_account_id must be a positive integer or null",
        ),
    ] {
        let (status, body) =
            parser_default_route_request(&state, owner, "PUT", SETTINGS, Some(payload)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body, json!({"success": false, "error": error}));
    }
    let own_settings = parser_default_route_json(&state, owner, "GET", SETTINGS, None).await;
    assert!(own_settings.as_array().unwrap().contains(&configured));
    let others = parser_default_route_json(&state, other_user, "GET", SETTINGS, None).await;
    assert!(others
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["parser_id"] == "abc" && row["source_account_id"].is_null()));

    let effects = |user_id: i64| {
        sqlx::query_as::<_, (i64, i64, i64, i64, i64, i64)>(
            "SELECT (SELECT count(*) FROM bills WHERE user_id = $1),
                    (SELECT count(*) FROM import_learning_samples WHERE user_id = $1),
                    (SELECT count(*) FROM import_learning_suggestions WHERE user_id = $1),
                    (SELECT count(*) FROM import_learning_feedback_events WHERE user_id = $1),
                    (SELECT count(*) FROM import_learning_lifecycle WHERE user_id = $1),
                    (SELECT count(*) FROM llm_memory_events WHERE user_id = $1)",
        )
        .bind(user_id)
        .fetch_one(pool)
    };
    let before = effects(owner).await.unwrap();
    let other_before = effects(other_user).await.unwrap();
    for (name, marker, account_id) in [
        ("unique", "唯一规则", rule),
        ("conflict one", "冲突规则", rule),
        ("conflict two", "冲突规则", existing),
    ] {
        sqlx::query(
            "INSERT INTO account_rules (user_id,account_id,name,rule_expression,regex_enabled,priority,enabled)
             VALUES ($1,$2,$3,$4,false,1,true)",
        )
        .bind(owner)
        .bind(account_id)
        .bind(name)
        .bind(json!({"expression": format!("OR={{{marker}}}")}))
        .execute(pool)
        .await
        .unwrap();
    }

    let dedicated_session = format!("{inline_session}-dedicated");
    for (user_id, session) in [(owner, &dedicated_session), (other_user, &other_session)] {
        let (status, body) = recognized_empty_statement_upload(
            &state,
            user_id,
            session,
            &[(RECEIPTS, &receipts), (PAYMENTS, &payments)],
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["parsed_count"], 5);
        assert_eq!(body["data"]["unmatched_files"], json!([]));
        let files = body["data"]["files"].as_array().unwrap();
        assert_eq!(files.len(), 2);
        for (file, (name, parsed)) in files.iter().zip([(RECEIPTS, 2), (PAYMENTS, 3)]) {
            assert_eq!(file["filename"], name);
            assert_eq!(file["parser_id"], "abc");
            assert_eq!(file["parser_decision"]["status"], "matched");
            assert_eq!(file["parser_decision"]["selected_parser_id"], "abc");
            assert_eq!(file["parsed_count"], parsed);
        }
    }

    let canonical_owner = UserId::new(owner as u64).unwrap();
    let staged = get_unprocessed_templates_for_dedup(pool, &dedicated_session, canonical_owner)
        .expect("real dedicated uploads staged rows");
    assert_eq!(staged.len(), 5);
    assert!(staged.iter().all(|row| {
        row.observed_dedicated_parser_id.as_deref() == Some("abc") && row.parser_account_id == "abc"
    }));
    // ABC never embeds a local ledger ID. Seed one existing account on the real
    // staged row without touching its parser witness, to exercise precedence
    // against both a matching account rule and the dedicated fallback.
    let explicit_row = staged
        .iter()
        .find(|row| row.parser_amount_cents == -5_678)
        .expect("dedicated row for existing-account precedence");
    let updated = sqlx::query(
        "UPDATE import_standard_rows SET parser_payload =
             jsonb_set(parser_payload, '{parser_account_id}', to_jsonb($3::text))
         WHERE user_id = $1 AND id = $2",
    )
    .bind(owner)
    .bind(explicit_row.id)
    .bind(existing.to_string())
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(updated.rows_affected(), 1);

    let preview = parser_default_route_publish(&state, pool, owner, &dedicated_session, 5).await;
    for (cents, kind, account_id, applied) in [
        (1_234, "收入", Some(default), true),
        (2_345, "支出", Some(default), true),
        (3_456, "收入", Some(rule), false),
        (4_567, "支出", None, false),
        (5_678, "支出", Some(existing), false),
    ] {
        let row = preview
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["preview_amount_cents"] == cents)
            .expect("published exact cent amount");
        assert_eq!(row["dedup_type"], "remaining", "{row}");
        assert_eq!(row["preview_type"], kind, "{row}");
        assert_eq!(row["preview_source_account_id"], json!(account_id), "{row}");
        assert!(row["preview_destination_account_id"].is_null(), "{row}");
        assert_eq!(row["preview_destination_amount_cents"], 0, "{row}");
        assert!(row.get("observed_dedicated_parser_id").is_none(), "{row}");
        let feedback = &row["preview_matching_feedback"];
        if applied {
            assert_eq!(feedback["parser_default_account"]["parser_id"], "abc");
            assert_eq!(feedback["parser_default_account"]["account_id"], default);
            assert_eq!(feedback["parser_default_account"]["review_status"], "auto_applied");
            assert_ne!(
                feedback["annotation"]["manual_fields"]["source_account_id"],
                true
            );
        } else {
            assert!(feedback.get("parser_default_account").is_none(), "{row}");
        }
        if cents == 3_456 {
            assert_eq!(feedback["account_rule"]["source"]["account_id"], rule, "{row}");
        }
        if cents == 4_567 {
            assert_eq!(
                feedback["classification_policy"]["source_account"]["code"],
                "account_rule_conflict",
                "{row}"
            );
        }
    }

    let update_path = format!("/api/bills/import/v2/preview/{dedicated_session}/update");
    let reclassify_path = format!("/api/bills/import/v2/reclassify/{dedicated_session}");
    let update = |payload| {
        parser_default_route_json(&state, owner, "PUT", &update_path, Some(payload))
    };
    let read_binding = |id: i64| {
        sqlx::query_as::<_, (Option<i64>, Option<Value>)>(
            "SELECT p.account_id, p.preview_payload #> '{preview_matching_feedback,parser_default_account}'
             FROM import_preview_rows p
             JOIN import_sessions s ON s.id = p.session_id AND s.user_id = p.user_id
             WHERE s.user_id = $1 AND s.session_key = $2 AND p.id = $3",
        )
        .bind(owner)
        .bind(&dedicated_session)
        .bind(id)
        .fetch_one(pool)
    };
    for (cents, replacement) in [(1_234, Some(existing)), (2_345, None)] {
        let row = preview
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["preview_amount_cents"] == cents)
            .expect("automatically bound preview row");
        let id = row["id"].as_i64().unwrap();
        let mut version = row["row_version"].as_i64().unwrap();
        let applied = row["preview_matching_feedback"]["parser_default_account"].clone();
        assert_eq!(
            read_binding(id).await.unwrap(),
            (Some(default), Some(applied.clone()))
        );
        if replacement.is_some() {
            let edited = update(json!({
                "id": id, "expected_row_version": version, "description": "synthetic unrelated edit",
            }))
            .await;
            let item = &edited["previewItem"];
            assert_eq!(item["preview_description"], "synthetic unrelated edit");
            version = item["row_version"].as_i64().unwrap();
            assert_eq!(read_binding(id).await.unwrap(), (Some(default), Some(applied)));
        }

        // This is the ordinary CAS update, without an expected_source guard.
        let edited = update(json!({
            "id": id, "expected_row_version": version, "preview_source_account_id": replacement,
        }))
        .await;
        assert_eq!(edited["updated"], true);
        assert_eq!(read_binding(id).await.unwrap(), (replacement, None));
        let edited_version = edited["previewItem"]["row_version"].as_i64().unwrap();
        assert!(edited_version > version);

        let reclassified = parser_default_route_json(
            &state,
            owner,
            "POST",
            &reclassify_path,
            Some(json!({"preview_updates": [{"id": id, "expected_row_version": edited_version}]})),
        )
        .await;
        let item = &reclassified["preview"][0];
        assert_eq!(item["id"], id);
        assert_eq!(item["row_version"], edited_version + 1);
        assert!(item["preview_matching_feedback"].get("parser_default_account").is_none());
        assert_eq!(read_binding(id).await.unwrap(), (replacement, None));
    }

    let other_preview =
        parser_default_route_publish(&state, pool, other_user, &other_session, 5).await;
    for row in other_preview.as_array().unwrap() {
        assert_eq!(row["preview_parser_id"], "abc", "{row}");
        assert!(row["preview_source_account_id"].is_null(), "{row}");
        assert!(row["preview_matching_feedback"].get("parser_default_account").is_none());
    }

    // Short restaging leaves the previous second row in the source. Reusing
    // the registered parser ID must not carry its admission into a new source generation.
    let (status, body) = recognized_empty_statement_upload(
        &state,
        owner,
        &inline_session,
        &[(RECEIPTS, &receipts)],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["parsed_count"], 2);
    let original_rows =
        get_unprocessed_templates_for_dedup(pool, &inline_session, canonical_owner).unwrap();
    assert_eq!(original_rows.len(), 2);
    assert!(original_rows
        .iter()
        .all(|row| row.observed_dedicated_parser_id.as_deref() == Some("abc")));
    let retained = original_rows
        .iter()
        .find(|row| row.parser_amount_cents == 1_234)
        .expect("second original row survives a short restage");
    let old_source_version = retained.preview_base_row.unwrap().source_version;
    let claimed_source_version = old_source_version + 1;
    let forged_decision = json!({"status": "matched", "selected_parser_id": "abc"});
    let parsed = parser_default_route_json(
        &state,
        owner,
        "POST",
        "/api/bills/import/v2/parse_generic",
        Some(json!({
            "session_id": inline_session,
            "filename": RECEIPTS,
            "parser_id": "abc",
            "parser_decision": forged_decision,
            "observed_dedicated_parser_id": "abc",
            "observed_dedicated_source_version": claimed_source_version,
            "bills": [{
                "date": "2041-06-01 12:30:00", "type": "支出", "amount": "-67.89",
                "description": "通用夹具", "filename": RECEIPTS, "parser_id": "abc", "source_account_id": "abc",
                "parser_decision": forged_decision, "observed_dedicated_parser_id": "abc",
                "observed_dedicated_source_version": claimed_source_version
            }]
        })),
    )
    .await;
    assert_eq!(parsed["parsed_count"], 1);
    let inline =
        get_unprocessed_templates_for_dedup(pool, &inline_session, canonical_owner).unwrap();
    assert_eq!(inline.len(), 2);
    let leftover = inline
        .iter()
        .find(|row| row.id == retained.id)
        .expect("short restage retains the old row at its original address");
    assert_eq!(leftover.parser_amount_cents, 1_234);
    assert_eq!(
        leftover.preview_base_row.unwrap().source_version,
        claimed_source_version
    );
    assert!(inline.iter().all(|row| {
        row.parser_id == "abc" && row.observed_dedicated_parser_id.is_none()
    }));
    let inline_preview = parser_default_route_publish(&state, pool, owner, &inline_session, 2).await;
    let inline_preview = inline_preview.as_array().unwrap();
    let forged = inline_preview
        .iter()
        .find(|row| row["preview_amount_cents"] == 6_789)
        .expect("new inline amount");
    assert!(forged["preview_source_account_id"].is_null(), "{forged}");
    let leftover = inline_preview
        .iter()
        .find(|row| row["preview_amount_cents"] == 1_234)
        .expect("old dedicated amount");
    assert!(leftover["preview_source_account_id"].is_null(), "{leftover}");
    for row in inline_preview {
        assert_eq!(row["preview_parser_id"], "abc");
        assert!(row["preview_matching_feedback"].get("parser_default_account").is_none());
    }
    assert_eq!(effects(owner).await.unwrap(), before);
    assert_eq!(effects(other_user).await.unwrap(), other_before);
}

#[test]
fn stage2_publication_errors_preserve_public_http_contract() {
    let stale = stage2_preview_publish_error_response(Stage2PreviewPublishError::Database(
        bill_analyser_db::DbError::PreviewSourceConflict,
    ));
    assert_eq!(stale.status_code, 409);
    assert_eq!(stale.body["success"], false);
    assert_eq!(stale.body["code"], "IMPORT_PREVIEW_SOURCE_CONFLICT");

    for (error, message) in [
        (
            Stage2PreviewPublishError::Pending,
            "Failed to mark decision materialization pending",
        ),
        (
            Stage2PreviewPublishError::Database(bill_analyser_db::DbError::InvalidOperation(
                "synthetic internal database sentinel".into(),
            )),
            "Rust import route runtime DB error",
        ),
    ] {
        let response = stage2_preview_publish_error_response(error);
        assert_eq!(response.status_code, 500);
        assert_eq!(response.body, json!({"success": false, "error": message}));
    }
}
