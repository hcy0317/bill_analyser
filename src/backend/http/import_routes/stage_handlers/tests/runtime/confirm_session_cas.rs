    #[tokio::test(flavor = "multi_thread")]
    async fn stale_confirm_session_version_returns_latest_snapshot_without_writing() {
        let Some((state, user_id, session_id)) = import_postgres_test_state().await else {
            return;
        };
        let runtime = state
            .open_postgres_repository_runtime("confirm-session-version-cas")
            .expect("postgres runtime");
        let pool = runtime.pool();
        let canonical_user = UserId::new(user_id as u64).expect("positive user id");
        let preview_id = bill_analyser_db::insert_preview_bill(
            pool,
            &session_id,
            canonical_user,
            &ImportPreviewDraft {
                preview_date: "2026-08-17 08:00:00".into(),
                preview_type: "支出".into(),
                preview_amount_cents: -1_200,
                preview_description: "must survive stale confirm".into(),
                preview_selected: true,
                ..ImportPreviewDraft::default()
            },
        )
        .expect("insert preview");
        let session_before = get_import_session(pool, &session_id, canonical_user)
            .expect("session lookup")
            .expect("session row");
        let state_before: (String, i64, Value, i64, i64) = sqlx::query_as(
            r#"
            SELECT status,
                   version,
                   metadata,
                   (SELECT COUNT(*)::BIGINT FROM import_preview_rows WHERE user_id=$1 AND session_id=import_sessions.id),
                   (SELECT COUNT(*)::BIGINT FROM bills WHERE user_id=$1)
            FROM import_sessions
            WHERE session_key=$2 AND user_id=$1
            "#,
        )
        .bind(user_id)
        .bind(&session_id)
        .fetch_one(pool)
        .await
        .expect("confirm state before stale request");

        let (session_status, session_body) = import_test_response(
            import_session_runtime_handler(
                State(state.clone()),
                Path(session_id.clone()),
                import_test_headers(user_id),
            )
            .await,
        )
        .await;
        assert_eq!(session_status, StatusCode::OK, "body: {session_body}");
        assert_eq!(
            session_body["data"]["session_version"],
            session_before.version
        );

        let stale_version = session_before.version + 1;
        let (status, body) = import_test_response(
            import_confirm_runtime_handler(
                State(state),
                import_test_headers(user_id),
                Json(json!({
                    "session_id": session_id,
                    "expected_session_version": stale_version,
                    "preview_updates": [{
                        "id": preview_id,
                        "description": "must not be written"
                    }]
                })),
            )
            .await,
        )
        .await;

        assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
        assert_eq!(body["code"], "IMPORT_SESSION_VERSION_CONFLICT");
        assert_eq!(body["data"]["expected_session_version"], stale_version);
        assert_eq!(
            body["data"]["actual_session_version"],
            session_before.version
        );
        assert_eq!(
            body["data"]["session"]["session_version"],
            session_before.version
        );

        let state_after: (String, i64, Value, i64, i64) = sqlx::query_as(
            r#"
            SELECT status,
                   version,
                   metadata,
                   (SELECT COUNT(*)::BIGINT FROM import_preview_rows WHERE user_id=$1 AND session_id=import_sessions.id),
                   (SELECT COUNT(*)::BIGINT FROM bills WHERE user_id=$1)
            FROM import_sessions
            WHERE session_key=$2 AND user_id=$1
            "#,
        )
        .bind(user_id)
        .bind(&session_id)
        .fetch_one(pool)
        .await
        .expect("confirm state after stale request");
        assert_eq!(state_after, state_before, "stale confirm left partial state");
        let preview_after = bill_analyser_db::get_preview_bill_by_id(
            pool,
            preview_id,
            canonical_user,
        )
        .expect("preview lookup after stale confirm")
        .expect("preview must remain staged");
        assert_eq!(
            preview_after.preview_description,
            "must survive stale confirm"
        );
        assert!(state_after.2.get("confirm_receipt").is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn confirm_requires_session_version_and_plan_but_terminal_replay_remains_compatible() {
        let Some((state, user_id, session_id)) = import_postgres_test_state().await else {
            return;
        };
        let runtime = state
            .open_postgres_repository_runtime("confirm-session-version-required")
            .expect("postgres runtime");
        let canonical_user = UserId::new(user_id as u64).expect("positive user id");
        let before = get_import_session(runtime.pool(), &session_id, canonical_user)
            .expect("session lookup")
            .expect("session row");

        let (missing_status, missing_body) = import_test_response(
            import_confirm_runtime_handler(
                State(state.clone()),
                import_test_headers(user_id),
                Json(json!({"session_id": session_id.clone()})),
            )
            .await,
        )
        .await;
        assert_eq!(missing_status, StatusCode::PRECONDITION_REQUIRED);
        assert_eq!(missing_body["code"], "IMPORT_SESSION_VERSION_REQUIRED");
        let after_missing = get_import_session(runtime.pool(), &session_id, canonical_user)
            .expect("session lookup after missing token")
            .expect("session row after missing token");
        assert_eq!(after_missing.status, before.status);
        assert_eq!(after_missing.version, before.version);

        let (status, body) = import_test_response(
            import_confirm_runtime_handler(
                State(state.clone()),
                import_test_headers(user_id),
                Json(json!({
                    "session_id": session_id.clone(),
                    "expected_session_version": before.version
                })),
            )
            .await,
        )
        .await;

        assert_eq!(status, StatusCode::PRECONDITION_REQUIRED, "body: {body}");
        assert_eq!(body["code"], "IMPORT_CONFIRM_PLAN_REQUIRED");

        // A terminal receipt generated by the earlier command protocol still replays over HTTP.
        let legacy = bill_analyser_db::confirm_import_command(
            runtime.pool(), canonical_user,
            &ConfirmCommand {
                session_id: session_id.clone(),
                expected_session_version: Some(before.version),
                preview_patches: vec![],
                selected_preview_ids: None,
                preserve_unpatched_selection: false,
                history_acknowledgement: None,
                declared_confirm_time_effects: vec![],
            }
        ).expect("legacy writer fixture");
        assert_eq!(legacy.result.confirmed_count, 0);

        let (replay_status, replay_body) = import_test_response(
            import_confirm_runtime_handler(
                State(state),
                import_test_headers(user_id),
                Json(json!({"session_id": session_id})),
            )
            .await,
        )
        .await;
        assert_eq!(replay_status, StatusCode::OK, "body: {replay_body}");
        assert_eq!(replay_body["success"], true);
    }
   #[tokio::test(flavor = "multi_thread")]
    async fn confirm_plan_rest_produces_review_token_and_accepts_exact_replay() {
        let Some((state, user_id, session_id)) = import_postgres_test_state().await else {
            return;
        };
        let (status, body) = import_test_response(
            import_confirm_plan_runtime_handler(
                State(state.clone()), import_test_headers(user_id),
                Json(json!({"session_id": session_id, "preserve_unpatched_selection": true})),
            ).await,
        ).await;
        assert_eq!(status, StatusCode::OK, "plan: {body}");
        let token = body["data"]["plan_token"].as_str().expect("review token");
        assert_eq!(token.len(), 64);
        assert_eq!(body["data"]["selected_count"], 0);
        let command = json!({
            "session_id": session_id,
            "expected_session_version": body["data"]["session_version"],
            "preserve_unpatched_selection": true,
            "confirm_plan_token": token,
        });
        let (status, first) = import_test_response(import_confirm_runtime_handler(
            State(state.clone()), import_test_headers(user_id), Json(command.clone()),
        ).await).await;
        assert_eq!(status, StatusCode::OK, "first: {first}");
        let (status, replay) = import_test_response(import_confirm_runtime_handler(
            State(state), import_test_headers(user_id), Json(command),
        ).await).await;
        assert_eq!(status, StatusCode::OK, "replay: {replay}");
        assert_eq!(replay, first);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn confirm_plan_preserves_stale_rows_and_validates_proof_contract_over_http() {
        let Some((state, user_id, session_id)) = import_postgres_test_state().await else {
            return;
        };
        let runtime = state.open_postgres_repository_runtime("confirm-review-http").expect("postgres");
        let user = UserId::new(user_id as u64).expect("user id");
        let row = bill_analyser_db::insert_preview_bill(
            runtime.pool(), &session_id, user, &ImportPreviewDraft {
                preview_amount_cents: -500, preview_type: "支出".into(),
                preview_date: "2026-08-17 08:00:00".into(), preview_selected: true,
                preview_description: "existing row".into(), ..ImportPreviewDraft::default()
            },
        ).expect("insert preview");
        let before = get_preview_bill_by_id(runtime.pool(), row, user).unwrap().unwrap();
        let make_plan = |payload| import_confirm_plan_runtime_handler(
            State(state.clone()), import_test_headers(user_id), Json(payload),
        );
        let (status, _) = import_test_response(make_plan(json!({})).await).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, missing) = import_test_response(make_plan(json!({"session_id": session_id, "preview_updates": [{"id": row}]})).await).await;
        assert_eq!(status, StatusCode::PRECONDITION_REQUIRED, "{missing}");
        assert_eq!(missing["code"], "PREVIEW_ROW_VERSION_REQUIRED");
        let (status, invalid) = import_test_response(make_plan(json!({"session_id": session_id, "preview_updates": [{"id": row, "expectedRowVersion":0}]})).await).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
        let (status, stale) = import_test_response(make_plan(json!({"session_id": session_id, "preview_updates": [{"id": row, "expected_row_version":2}]})).await).await;
        assert_eq!(status, StatusCode::CONFLICT, "{stale}");
        assert_eq!(stale["code"], "PREVIEW_ROW_VERSION_CONFLICT");
        assert_eq!(stale["data"]["previewItem"]["preview_description"], "existing row");

        let mut scope = json!({"session_id":session_id, "preserve_unpatched_selection":true,
            "preview_updates": [{"id":row,"expected_row_version":1, "selected":false,"description":"review-only value"}]});
        let (status, plan) = import_test_response(make_plan(scope.clone()).await).await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        assert_eq!(plan["data"]["selected_count"], 0);
        scope["expected_session_version"] = plan["data"]["session_version"].clone();
        scope["confirm_plan_token"] = Value::Null;
        let make_confirm = |payload| import_confirm_runtime_handler(
            State(state.clone()), import_test_headers(user_id), Json(payload),
        );
        let (status, body) = import_test_response(make_confirm(scope.clone()).await).await;
        assert_eq!(status, StatusCode::PRECONDITION_REQUIRED, "{body}");
        assert_eq!(body["code"], "IMPORT_CONFIRM_PLAN_REQUIRED");
        scope["confirm_plan_token"] = json!("1".repeat(64));
        let (status, body) = import_test_response(make_confirm(scope).await).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "IMPORT_CONFIRM_REVIEW_CONFLICT");
        assert_eq!(body["data"]["reason"], "preview_changed");
        let live = get_preview_bill_by_id(runtime.pool(), row, user).unwrap().unwrap();
        assert_eq!(live.version, 1);
        assert_eq!(live.preview_description, "existing row");
        assert_eq!(live.preview_selected, before.preview_selected);
    }
