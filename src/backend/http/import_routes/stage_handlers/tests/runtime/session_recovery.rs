#[tokio::test(flavor = "multi_thread")]
async fn recoverable_sessions_route_returns_only_current_users_preview_sessions() {
    let Some((state, user_id, session_id)) = import_postgres_test_state().await else {
        return;
    };
    let runtime = state
        .open_postgres_repository_runtime("session-recovery-contract")
        .expect("postgres runtime");
    let canonical_user = UserId::new(user_id as u64).expect("positive user id");
    bill_analyser_db::insert_preview_bill(
        runtime.pool(),
        &session_id,
        canonical_user,
        &ImportPreviewDraft {
            preview_date: "2026-08-26 08:00:00".into(),
            preview_type: "支出".into(),
            preview_amount_cents: -1_200,
            preview_description: "recoverable preview".into(),
            preview_selected: true,
            ..ImportPreviewDraft::default()
        },
    )
    .expect("insert recoverable preview");
    update_import_session_status(
        runtime.pool(),
        &ImportSessionStatusUpdate {
            session_id: session_id.clone(),
            user_id: canonical_user,
            status: "preview".into(),
            total_parsed: Some(1),
            total_preview: Some(1),
            total_confirmed: None,
        },
    )
    .expect("mark session preview");

    let (status, body) = import_test_response(
        import_sessions_recovery_runtime_handler(
            State(state.clone()),
            import_test_headers(user_id),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["data"].as_array().map(Vec::len), Some(1));
    assert_eq!(body["data"][0]["session_id"], session_id);
    assert_eq!(body["data"][0]["preview_count"], 1);

    let (status, plan) = import_test_response(
        import_session_creation_plan_runtime_handler(State(state.clone()), import_test_headers(user_id)).await,
    ).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(plan["data"]["sessions"][0]["session_id"], session_id);
    assert_eq!(plan["data"]["sessions"][0]["preview_count"], 1);
    assert_eq!(plan["data"]["sessions"][0]["protected"], false);
    assert_eq!(plan["data"]["evict_session_ids"], json!([]));

    clear_session_data(runtime.pool(), &session_id, canonical_user)
        .expect("recoverable session cleanup");
    let (_, empty_body) = import_test_response(
        import_sessions_recovery_runtime_handler(State(state), import_test_headers(user_id)).await,
    )
    .await;
    assert_eq!(empty_body["data"].as_array().map(Vec::len), Some(0));
}

#[tokio::test(flavor = "multi_thread")]
async fn recovery_activity_completes_explicitly_but_cancelled_future_stays_protected() {
    let Some((state, user_id, session_id)) = import_postgres_test_state().await else { return; };
    let user = UserId::new(user_id as u64).unwrap();
    let runtime = open_runtime(&state).unwrap();
    update_import_session_status(runtime.pool(), &ImportSessionStatusUpdate {
        session_id: session_id.clone(), user_id: user, status: "preview".into(),
        total_parsed: None, total_preview: None, total_confirmed: None,
    }).unwrap();
    let completed = run_import_recovery_activity(&state, user, Some(&session_id), "model", async {
        let plan = bill_analyser_db::import_staging::import_recovery_creation_plan(runtime.pool(), user).unwrap();
        assert!(plan.sessions[0].protected);
        route_response(import_v2_error_response(400, "provider rejected"))
    }).await;
    assert_eq!(completed.status(), StatusCode::BAD_REQUEST);
    assert!(!bill_analyser_db::import_staging::import_recovery_creation_plan(runtime.pool(), user).unwrap().sessions[0].protected);
    assert!(tokio::time::timeout(std::time::Duration::from_millis(30),
        run_import_recovery_activity(&state, user, Some(&session_id), "model", std::future::pending())
    ).await.is_err());
    assert!(bill_analyser_db::import_staging::import_recovery_creation_plan(runtime.pool(), user).unwrap().sessions[0].protected);
    let response = run_import_recovery_activity(&state, user, None, "model", async { route_response(import_v2_data_response(json!({}))) }).await;
    assert_eq!(response.status(), StatusCode::OK);
    let missing = run_import_recovery_activity(&state, user, Some("missing"), "parse", std::future::pending()).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    // Explicit cancellation still removes unfinished data; an interrupted marker
    // is never independently treated as authorization to clean it up.
    clear_session_data(runtime.pool(), &session_id, user).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn parse_requires_current_recovery_consent_and_rolls_creation_back_on_conflict() {
    let Some((state, id, first)) = import_postgres_test_state().await else { return; };
    let user = UserId::new(id as u64).unwrap();
    let runtime = open_runtime(&state).unwrap();
    let second = format!("{first}-second");
    bill_analyser_db::create_import_session(runtime.pool(), &ImportSessionDraft {
        session_id: second.clone(), user_id: user, file_count: 1,
    }).unwrap();
    for key in [&first, &second] {
        update_import_session_status(runtime.pool(), &ImportSessionStatusUpdate {
            session_id: key.clone(), user_id: user, status: "preview".into(),
            total_parsed: None,total_preview: None,total_confirmed: None,
        }).unwrap();
    }
    let third = format!("{first}-third");
    let payload = json!({"session_id":third,"bills":[{"date":"2026-10-05 12:00:00","type":"支出","amount":-12.34,"description":"synthetic"}]});
    let (status, response) = import_test_response(import_parse_json_runtime_response(&state, &import_test_headers(id), &payload, false).await).await;
    assert_eq!(status, StatusCode::CONFLICT, "{response}");
    assert_eq!(response["code"], "IMPORT_RECOVERY_CONSENT_REQUIRED");
    assert!(get_import_session(runtime.pool(), &third, user).unwrap().is_none());
    let plan = bill_analyser_db::import_staging::import_recovery_creation_plan(runtime.pool(), user).unwrap();
    let mut confirmed = payload.clone();
    confirmed["recovery_consent"] = json!(plan);
    let (status, response) = import_test_response(import_parse_json_runtime_response(&state, &import_test_headers(id), &confirmed, false).await).await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert!(get_import_session(runtime.pool(), &first, user).unwrap().is_none());
    assert!(get_import_session(runtime.pool(), &second, user).unwrap().is_some());
    let rows = get_import_standard_rows_by_session(runtime.pool(), &third, user).unwrap();
    assert_eq!(rows[0].amount_cents, -1234, "-12.34 yuan enters staging as -1234 minor units");
    assert_eq!(rows[0].direction, "expense");
    let (status, response) = import_test_response(import_parse_json_runtime_response(&state, &import_test_headers(id), &confirmed, false).await).await;
    assert_eq!(status, StatusCode::CONFLICT, "{response}");
    assert_eq!(response["code"], "IMPORT_RECOVERY_SNAPSHOT_CHANGED");
    confirmed["recovery_consent"] = json!({"unexpected":true});
    let (status, _) = import_test_response(import_parse_json_runtime_response(&state, &import_test_headers(id), &confirmed, false).await).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    clear_session_data(runtime.pool(), &second, user).unwrap();
    clear_session_data(runtime.pool(), &third, user).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn inline_json_parse_routes_stage_exact_yuan_amounts() {
    use axum::{body::Body, http::Request};
    use std::{
        io::Write,
        sync::{Arc, Mutex},
    };
    use tower::ServiceExt as _;
    use tracing::instrument::WithSubscriber as _;
    use tracing_subscriber::fmt::format::FmtSpan;

    const PARSE: &str = "/api/bills/import/v2/parse";
    const GENERIC: &str = "/api/bills/import/v2/parse_generic";
    const JSON: &str = "application/json";
    const LARGE_CENTS: i64 = 100_000_000_000_000_001;
    const EXPECTED_CENTS: [i64; 8] = [
        LARGE_CENTS, LARGE_CENTS, -1_234, 12_300, LARGE_CENTS, 250, 1_250, 0,
    ];
    // Keep the original numeric tokens: constructing a Value first loses the last cent.
    const BILLS: &str = r#"[
        {"date":"2026-01-02 12:00:00","amount":1000000000000000.01,"金额":1},
        {"date":"2026-01-02 12:00:00","amount":"1000000000000000.01"},
        {"date":"2026-01-02 12:00:00","amount":-12.34,"type":"支出"},
        {"date":"2026-01-02 12:00:00","amount":123},
        {"date":"2026-01-02 12:00:00","amount":null,"金额":1000000000000000.01,"金额(元)":2,"交易金额":3},
        {"date":"2026-01-02 12:00:00","金额(元)":2.50,"交易金额":3},
        {"date":"2026-01-02 12:00:00","交易金额":1.25e1},
        {"date":"2026-01-02 12:00:00","amount_cents":12345,"amount_minor_units":67890}
    ]"#;

    struct LogWriter(Arc<Mutex<Vec<u8>>>);
    impl Write for LogWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let (state, id, generic_session) = import_postgres_test_state()
        .await
        .expect("isolated PostgreSQL fixture");
    let (_, foreign_id, foreign_session) = import_postgres_test_state()
        .await
        .expect("isolated PostgreSQL fixture for another owner");
    let user = UserId::new(id as u64).unwrap();
    let foreign_user = UserId::new(foreign_id as u64).unwrap();
    let runtime = open_runtime(&state).unwrap();
    let parse_session = format!("{generic_session}-inline");
    let app = import_runtime_router().with_state(state);
    let logs = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_span_events(FmtSpan::NEW)
        .with_ansi(false)
        .with_writer({
            let logs = Arc::clone(&logs);
            move || LogWriter(Arc::clone(&logs))
        })
        .finish();
    let dispatch = tracing::Dispatch::new(subscriber);
    let payload = |session: &str| format!(r#"{{"session_id":"{session}","bills":{BILLS}}}"#);
    let post = |path: &str, content_type: &str, raw: String| {
        let mut request = Request::post(path)
            .header(axum::http::header::CONTENT_TYPE, content_type)
            .body(Body::from(raw))
            .unwrap();
        request.headers_mut().extend(import_test_headers(id));
        app.clone()
            .oneshot(request)
            .with_subscriber(dispatch.clone())
    };

    let malformed = r#"{"bills":[{"amount":1000000000000000.01"#;
    for (path, mime, raw, expected) in [
        (PARSE, JSON, malformed.to_owned(), StatusCode::BAD_REQUEST),
        (GENERIC, JSON, malformed.to_owned(), StatusCode::BAD_REQUEST),
        (
            GENERIC,
            "text/plain",
            payload(&generic_session),
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
        (
            PARSE,
            JSON,
            format!("{} {{}}", payload(&parse_session)),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let response = post(path, mime, raw).await.unwrap();
        assert_eq!(response.status(), expected, "{path} ({mime})");
    }

    // Rejections must neither create a session nor touch the other owner's slot or staging.
    let staging_snapshot = || {
        sqlx::query_as::<_, (i64, i64, i64, Value)>(
            r#"SELECT
                (SELECT count(*) FROM import_sessions WHERE user_id IN ($1, $2)),
                (SELECT count(*) FROM import_sources WHERE user_id IN ($1, $2)),
                (SELECT count(*) FROM import_standard_rows WHERE user_id IN ($1, $2)),
                (SELECT to_jsonb(s) FROM import_sessions s WHERE user_id = $2 AND session_key = $3)"#,
        )
        .bind(id)
        .bind(foreign_id)
        .bind(&foreign_session)
        .fetch_one(runtime.pool())
    };
    let before = staging_snapshot().await.unwrap();
    let missing_session = format!("{generic_session}-missing");
    for (raw, expected_status, error) in [
        (
            format!(r#"{{"bills":{BILLS}}}"#),
            StatusCode::BAD_REQUEST,
            "Missing session_id",
        ),
        (
            payload(&missing_session),
            StatusCode::NOT_FOUND,
            "Session not found or expired",
        ),
        (
            payload(&foreign_session),
            StatusCode::NOT_FOUND,
            "Session not found or expired",
        ),
    ] {
        let (status, body) = import_test_response(post(GENERIC, JSON, raw).await.unwrap()).await;
        assert_eq!(status, expected_status, "{body}");
        assert_eq!(body, json!({"success": false, "error": error}));
        assert_eq!(staging_snapshot().await.unwrap(), before, "{error}: staging unchanged");
    }

    let recovery_activity = || {
        sqlx::query_scalar::<_, Option<Value>>(
            "SELECT metadata->'recovery_activity' FROM import_sessions WHERE user_id = $1 AND session_key = $2",
        )
        .bind(id)
        .bind(&generic_session)
        .fetch_one(runtime.pool())
    };
    assert_eq!(recovery_activity().await.unwrap(), None);
    for (path, session) in [(PARSE, &parse_session), (GENERIC, &generic_session)] {
        let invalid_array =
            format!(r#"{{"session_id":"{session}","bills":{{}},"rows":{BILLS}}}"#);
        let (status, body) =
            import_test_response(post(path, JSON, invalid_array).await.unwrap()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(
            body,
            json!({"success": false, "error": "Rust import parse currently requires inline normalized bills"}),
            "the first present bill field must not fall back to rows: {path}"
        );
        if path == GENERIC {
            // The failed owned request entered the guard and finished its activity.
            assert_eq!(recovery_activity().await.unwrap(), Some(json!({})));
        }

        let mut raw = payload(session);
        if path == GENERIC {
            // The existing Axum JSON extractor accepts the first value plus a trailing value.
            raw.push_str(" {}");
        }
        let (status, body) = import_test_response(post(path, JSON, raw).await.unwrap()).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        assert_eq!(body["data"]["session_id"], session.as_str(), "{path}");
        let rows = get_import_standard_rows_by_session(runtime.pool(), session, user).unwrap();
        let cents: Vec<_> = rows.iter().map(|row| row.amount_cents).collect();
        assert_eq!(cents, EXPECTED_CENTS, "{path} PostgreSQL staging cents");
    }

    let output = logs.lock().unwrap();
    let output = std::str::from_utf8(&output).unwrap();
    assert!(output.contains("import_parse_runtime_handler"));
    assert!(output.contains("import_parse_generic_runtime_handler"));
    assert!(
        !output.contains("1000000000000000"),
        "synthetic amount leaked into route logs"
    );

    clear_session_data(runtime.pool(), &parse_session, user).unwrap();
    clear_session_data(runtime.pool(), &generic_session, user).unwrap();
    clear_session_data(runtime.pool(), &foreign_session, foreign_user).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn provided_json_cannot_attest_dedicated_statement_evidence() {
    let Some((state, id, first)) = import_postgres_test_state().await else { return; };
    let user = UserId::new(id as u64).unwrap();
    let runtime = open_runtime(&state).unwrap();
    let session = format!("{first}-provided");
    let number = "2026010222001001010140469491";
    let forged = json!({"status":"matched", "selected_parser_id":"alipay"});
    let payload = json!({
        "session_id": session,
        "parser_id": "alipay",
        "parser_decision": forged,
        "bills": [{"date":"2026-01-02 12:00:00", "type":"支出", "amount":-18.00,
            "description":"合成账单", "transaction_id": number,
            "parser_decision": forged, "observed_alipay_statement": true, "observed_date_only": true}]
    });
    let mut headers = import_test_headers(id);
    headers.insert(axum::http::header::CONTENT_TYPE, axum::http::HeaderValue::from_static("application/json"));
    let response = import_parse_runtime_handler(
        State(state.clone()), headers, serde_json::to_vec(&payload).unwrap().into(),
    ).await;
    let (status, _body) = import_test_response(response).await;
    assert_eq!(status, StatusCode::OK);
    let rows = get_import_standard_rows_by_session(runtime.pool(), &session, user).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].standard_payload["transaction_id"], number);
    assert!(rows[0].parser_payload.get("observed_alipay_statement").is_none());
    let templates = get_unprocessed_templates_for_dedup(runtime.pool(), &session, user).unwrap();
    assert_eq!(templates.len(), 1);
    assert!(templates[0].observed_alipay_ref.is_none());
    assert!(!templates[0].observed_date_only);
    clear_session_data(runtime.pool(), &session, user).unwrap();
    clear_session_data(runtime.pool(), &first, user).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn multipart_creation_checks_typed_consent_and_plan_requires_authentication() {
    let Some((state, id, session_id)) = import_postgres_test_state().await else { return; };
    let user = UserId::new(id as u64).unwrap();
    let runtime = open_runtime(&state).unwrap();
    let denied = import_session_creation_plan_runtime_handler(State(state.clone()), HeaderMap::new()).await;
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
    let plan = bill_analyser_db::import_staging::import_recovery_creation_plan(runtime.pool(), user).unwrap();
    let boundary = "t20-consent-multipart";
    for (consent, expected) in [("invalid".to_string(), StatusCode::BAD_REQUEST), (serde_json::to_string(&plan).unwrap(), StatusCode::OK)] {
        let prefix = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"recovery_consent\"\r\n\r\n{consent}\r\n");
        let body = [prefix.as_bytes(), &generic_mapping_multipart_body(boundary, &session_id)].concat();
        let (status, result) = import_test_response(import_parse_multipart_runtime_response(
            &state, &import_test_headers(id), &format!("multipart/form-data; boundary={boundary}"), &body,
        ).await).await;
        assert_eq!(status, expected, "{result}");
        if let Some(files) = result["data"]["unmatched_files"].as_array() {
            for file in files {
                if let Some(path) = file["temp_path"].as_str() { remove_generic_mapping_temp_file(path); }
            }
        }
    }
    clear_session_data(runtime.pool(), &session_id, user).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn recovery_plan_runtime_failures_and_group_activity_fail_closed() {
    let Some((state, id, session_id)) = import_postgres_test_state().await else { return; };
    let user = UserId::new(id as u64).unwrap();
    let mut config = state.config.clone();
    config.postgres_url = None;
    let unavailable = HttpAppState::new(config).unwrap();
    let response = import_session_creation_plan_runtime_handler(State(unavailable.clone()), import_test_headers(id)).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let response = run_import_recovery_activity(&unavailable, user, Some(&session_id), "model", std::future::pending()).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let response = import_session_creation_plan_runtime_handler(State(state.clone()), import_test_headers(i64::MAX)).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let mut runtime = open_runtime(&state).unwrap();
    assert!(reclassify_dematerialized_preview_items(&mut runtime, "absent-session", user, 0, "absent", &[]).await.is_err());
    let operation = format!("t20-group-{id}");
    let group = insert_reclassification_group(runtime.pool(), &session_id, id, "completed", &operation).await;
    // The fault is scoped to this synthetic user's completion update, not other
    // users or creation writes. An uncertain cleanup must leave protection intact.
    let trigger = format!("t20_activity_completion_{id}");
    sqlx::query(&format!(r#"CREATE FUNCTION {trigger}() RETURNS trigger AS $$ BEGIN
        IF OLD.user_id={id} AND OLD.metadata->'recovery_activity' <> '{{}}'::jsonb
           AND NEW.metadata->'recovery_activity' = '{{}}'::jsonb THEN
            RAISE EXCEPTION 'synthetic activity completion failure';
        END IF; RETURN NEW; END; $$ LANGUAGE plpgsql"#)).execute(runtime.pool()).await.unwrap();
    sqlx::query(&format!("CREATE TRIGGER {trigger} BEFORE UPDATE ON import_sessions FOR EACH ROW EXECUTE FUNCTION {trigger}()"))
        .execute(runtime.pool()).await.unwrap();
    let error = reclassify_dematerialized_preview_items(&mut runtime, &session_id, user, group, &operation, &[]).await.unwrap_err();
    assert!(error.to_string().contains("synthetic activity completion failure"));
    let activity: Value = sqlx::query_scalar("SELECT metadata->'recovery_activity' FROM import_sessions WHERE user_id=$1 AND session_key=$2")
        .bind(id).bind(&session_id).fetch_one(runtime.pool()).await.unwrap();
    assert_eq!(activity.as_object().unwrap().len(), 1);
    sqlx::query(&format!("DROP TRIGGER {trigger} ON import_sessions")).execute(runtime.pool()).await.unwrap();
    sqlx::query(&format!("DROP FUNCTION {trigger}()")).execute(runtime.pool()).await.unwrap();
    clear_session_data(runtime.pool(), &session_id, user).unwrap();
}
