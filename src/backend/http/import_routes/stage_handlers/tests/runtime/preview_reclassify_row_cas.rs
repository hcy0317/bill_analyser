    // Scope fault injection to this request, never to other tests sharing PostgreSQL.
    tokio::task_local! {
        pub(super) static RECLASSIFY_EVALUATION_POOL: PostgresPool;
        pub(super) static BEFORE_RECLASSIFY_PUBLISH: Box<dyn Fn() + Send + Sync>;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reclassification_rejects_duplicates_and_rolls_back_failures_and_publication_races() {
        let (state, user_id, session_id) = import_postgres_test_state().await.unwrap();
        let runtime = open_runtime(&state).unwrap();
        let pool = runtime.connection();
        let user = UserId::new(user_id as u64).unwrap();
        let fixture = scoped_reclassification_rows(pool, &session_id, user_id, user).await;
        let [first, second, _] = fixture.targets;
        let ids = [first, second];
        let before = reclassification_row_states(pool, user_id, &ids).await;
        let update = |id, version| json!({
            "id": id, "expected_row_version": version, "description": "unpublished edit"
        });
        let request = |updates: Value| import_reclassify_runtime_handler(
            State(state.clone()), Path(session_id.clone()), import_test_headers(user_id),
            Json(json!({"preview_updates":updates})),
        );
        let first_edit = update(first, before[0].1);
        let edits = json!([first_edit, update(second, before[1].1)]);
        let duplicate = request(json!([first_edit, first_edit])).await;
        assert_eq!(duplicate.status(), StatusCode::BAD_REQUEST);
        let foreign = request(json!([first_edit, update(fixture.other_session, 1)])).await;
        assert_eq!(foreign.status(), StatusCode::NOT_FOUND);

        // If a versioned row is missing from this session at publication, the
        // repository must roll back even the rows it already updated.
        let patches = [first, fixture.other_session].map(|id| {
            ImportPreviewPatch::new(id).with_expected_row_version(before[0].1).with_change(
                ImportPreviewPatchField::Description,
                ImportPreviewPatchValue::Text("unpublished edit".into()),
            )
        });
        assert!(matches!(
            update_preview_bills_batch(pool, &session_id, user, &patches),
            Err(DbError::PreviewVersionConflict { preview_id, actual: 0, .. })
                if preview_id == fixture.other_session
        ));
        assert_eq!(reclassification_row_states(pool, user_id, &ids).await, before);

        // The overlay and refresh use the live repository; only Stage 2 loses its pool.
        let closed = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy_with((*pool.connect_options()).clone());
        closed.close().await;
        let failed = RECLASSIFY_EVALUATION_POOL.scope(closed, request(edits.clone())).await;
        assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(reclassification_row_states(pool, user_id, &ids).await, before);

        let writer = pool.clone();
        let session = session_id.clone();
        let concurrent = move || {
            let patch = ImportPreviewPatch::new(second).with_change(
                ImportPreviewPatchField::Description,
                ImportPreviewPatchValue::Text("committed by another editor".into()),
            );
            assert!(update_preview_bill(&writer, &session, user, &patch).unwrap());
        };
        let response = BEFORE_RECLASSIFY_PUBLISH.scope(Box::new(concurrent), request(edits)).await;
        let (status, body) = import_test_response(response).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "PREVIEW_ROW_VERSION_CONFLICT");
        assert_eq!(body["data"]["previewItem"]["id"], second);
        assert_eq!(body["data"]["previewItem"]["preview_description"], "committed by another editor");
        assert_eq!(body["data"]["actual_row_version"], before[1].1 + 1);
        let after = reclassification_row_states(pool, user_id, &ids).await;
        assert_eq!(after[0], before[0]);
        assert_eq!(after[1].1, before[1].1 + 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reclassification_clear_decisions_invalidate_evidence_without_semantic_edits() {
        let (state, user_id, session_id) = import_postgres_test_state().await.unwrap();
        let runtime = open_runtime(&state).unwrap();
        let pool = runtime.connection();
        let user = UserId::new(user_id as u64).unwrap();
        let mut updates = Vec::new();
        // The transfer-only control must keep its evidence. The other two rows differ
        // only in which decision is explicitly cleared, not in any learning input.
        for flag in ["clear_transfer_decision", "clear_learning_decision", "clear_llm_decision"] {
            let id = bill_analyser_db::insert_preview_bill(pool, &session_id, user, &ImportPreviewDraft {
                preview_date: "2026-08-13 10:00:00".into(),
                preview_type: "支出".into(),
                preview_amount_cents: -1_000,
                preview_matching_feedback: json!({
                    "transfer": {"review_status":"rejected"},
                    "transfer_review": {"decision":"reject"}
                }),
                ..ImportPreviewDraft::default()
            }).unwrap();
            let row = persisted_reclassification_row(pool, id, user);
            sqlx::query(
                r#"INSERT INTO llm_memory_events (user_id, session_id, preview_id, event_type, metadata)
                   VALUES ($1, $2, $3, 'preview_review', '{"evidence_state":"active"}')"#,
            )
            .bind(user_id).bind(&session_id).bind(id).execute(pool).await.unwrap();
            updates.push(json!({"id":id, "expected_row_version":row.version, (flag):true}));
        }
        let (status, body) = import_test_response(import_reclassify_runtime_handler(
            State(state), Path(session_id.clone()), import_test_headers(user_id),
            Json(json!({"preview_updates":updates})),
        ).await).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["data"]["updated"], 3);
        let states = sqlx::query_scalar::<_, String>(
            "SELECT metadata->>'evidence_state' FROM llm_memory_events
             WHERE user_id=$1 AND session_id=$2 ORDER BY preview_id",
        )
        .bind(user_id).bind(&session_id).fetch_all(pool).await.unwrap();
        assert_eq!(states, ["active", "invalidated", "invalidated"]);
        let control = persisted_reclassification_row(pool, updates[0]["id"].as_i64().unwrap(), user);
        for key in ["transfer", "transfer_review"] {
            assert!(control.preview_matching_feedback.get(key).is_none());
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reclassification_clear_learning_invalidates_evidence_but_keeps_fresh_match() {
        let (state, user_id, session_id) = import_postgres_test_state().await.unwrap();
        let runtime = open_runtime(&state).unwrap();
        let pool = runtime.connection();
        let user = UserId::new(user_id as u64).unwrap();
        let draft = ImportPreviewDraft {
            preview_date: "2026-08-13 10:00:00".into(),
            preview_type: "支出".into(),
            preview_amount_cents: -1_000,
            preview_parser_id: "reclassify-test".into(),
            preview_counterparty: "测试商户".into(),
            preview_description: "测试订单".into(),
            preview_matching_feedback: json!({"learning": {"review_status": "rejected"}}),
            ..ImportPreviewDraft::default()
        };
        let features = build_composite_match_features(
            &draft.preview_parser_id, &draft.preview_counterparty,
            &draft.preview_description, &draft.preview_payment_method,
        ).unwrap();
        let rule_id = sqlx::query_scalar::<_, i64>(
            "INSERT INTO import_learning_lifecycle (user_id,recommendation_key,recommendation_type,status,metadata)
             VALUES ($1,'fresh-match','收入','yellow',$2) RETURNING id",
        )
        .bind(user_id).bind(json!({
            "parser_id": draft.preview_parser_id,
            "composite_hash": composite_hash_from_features(&features),
            "match_features": features
        })).fetch_one(pool).await.unwrap();
        let id = bill_analyser_db::insert_preview_bill(pool, &session_id, user, &draft).unwrap();
        let before = persisted_reclassification_row(pool, id, user);
        sqlx::query(
            r#"INSERT INTO llm_memory_events (user_id, session_id, preview_id, event_type, metadata)
               VALUES ($1, $2, $3, 'preview_review', '{"evidence_state":"active"}')"#,
        )
        .bind(user_id).bind(&session_id).bind(id).execute(pool).await.unwrap();

        let (status, body) = import_test_response(import_reclassify_runtime_handler(
            State(state), Path(session_id.clone()), import_test_headers(user_id),
            Json(json!({"preview_updates":[{
                "id":id, "expected_row_version":before.version, "clear_learning_decision":true
            }]})),
        ).await).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let evidence = sqlx::query_scalar::<_, String>(
            "SELECT metadata->>'evidence_state' FROM llm_memory_events
             WHERE user_id=$1 AND session_id=$2 AND preview_id=$3",
        )
        .bind(user_id).bind(&session_id).bind(id).fetch_one(pool).await.unwrap();
        assert_eq!(evidence, "invalidated");
        let after = persisted_reclassification_row(pool, id, user);
        assert_eq!(after.preview_type, before.preview_type);
        let learning = &after.preview_matching_feedback["learning"];
        assert_eq!(learning["rule_id"], rule_id);
        assert_eq!(learning["review_status"], "pending");
        assert_eq!(learning["recommended_type"], "收入");
        assert_eq!(body["data"]["preview"][0]["preview_matching_feedback"]["learning"], *learning);
    }

    #[test]
    fn required_row_version_attaches_the_supplied_token() {
        let versioned_patch = attach_expected_row_version(ImportPreviewPatch::new(12), 7);
        assert_eq!(versioned_patch.expected_row_version, Some(7));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stale_reclassify_preview_update_rolls_back_the_entire_patch_batch() {
        let Some((state, user_id, session_id)) = import_postgres_test_state().await else {
            return;
        };
        let runtime = state
            .open_postgres_repository_runtime("stale-reclassify-preview-update")
            .expect("postgres runtime");
        let pool = runtime.pool();
        let canonical_user = UserId::new(user_id as u64).expect("positive user id");
        let first_preview_id = bill_analyser_db::insert_preview_bill(
            pool,
            &session_id,
            canonical_user,
            &ImportPreviewDraft {
                preview_date: "2026-08-13 08:00:00".into(),
                preview_type: "支出".into(),
                preview_amount_cents: 1_000,
                preview_description: "first original".into(),
                preview_selected: true,
                ..ImportPreviewDraft::default()
            },
        )
        .expect("insert first reclassify preview");
        let second_preview_id = bill_analyser_db::insert_preview_bill(
            pool,
            &session_id,
            canonical_user,
            &ImportPreviewDraft {
                preview_date: "2026-08-13 09:00:00".into(),
                preview_type: "支出".into(),
                preview_amount_cents: 2_000,
                preview_description: "second original".into(),
                preview_selected: true,
                ..ImportPreviewDraft::default()
            },
        )
        .expect("insert second reclassify preview");
        let first_before = bill_analyser_db::get_preview_bill_by_id(
            pool,
            first_preview_id,
            canonical_user,
        )
        .expect("load first preview")
        .expect("first preview exists");
        let second_stale = bill_analyser_db::get_preview_bill_by_id(
            pool,
            second_preview_id,
            canonical_user,
        )
        .expect("load second stale preview")
        .expect("second preview exists");
        assert!(bill_analyser_db::update_preview_bill(
            pool,
            &session_id,
            canonical_user,
            &ImportPreviewPatch::new(second_preview_id).with_change(
                ImportPreviewPatchField::Description,
                ImportPreviewPatchValue::Text("second concurrent writer".into()),
            ),
        )
        .expect("apply concurrent second-row update"));
        let second_latest = bill_analyser_db::get_preview_bill_by_id(
            pool,
            second_preview_id,
            canonical_user,
        )
        .expect("load second latest preview")
        .expect("second latest preview exists");
        assert_eq!(second_latest.version, second_stale.version + 1);

        let (status, body) = import_test_response(
            import_reclassify_runtime_handler(
                State(state),
                Path(session_id.clone()),
                import_test_headers(user_id),
                Json(json!({
                    "preview_updates": [
                        {
                            "id": first_preview_id,
                            "description": "first stale batch writer",
                            "expected_row_version": first_before.version
                        },
                        {
                            "id": second_preview_id,
                            "description": "second stale batch writer",
                            "expected_row_version": second_stale.version
                        }
                    ]
                })),
            )
            .await,
        )
        .await;

        assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
        assert_eq!(body["code"], "PREVIEW_ROW_VERSION_CONFLICT");
        assert_eq!(body["data"]["expected_row_version"], second_stale.version);
        assert_eq!(body["data"]["actual_row_version"], second_latest.version);
        assert_eq!(body["data"]["previewItem"]["id"], second_preview_id);
        assert_eq!(
            body["data"]["previewItem"]["preview_description"],
            "second concurrent writer"
        );

        let first_after = bill_analyser_db::get_preview_bill_by_id(
            pool,
            first_preview_id,
            canonical_user,
        )
        .expect("reload first preview")
        .expect("first preview remains");
        let second_after = bill_analyser_db::get_preview_bill_by_id(
            pool,
            second_preview_id,
            canonical_user,
        )
        .expect("reload second preview")
        .expect("second preview remains");
        assert_eq!(first_after, first_before, "first patch must roll back");
        assert_eq!(second_after, second_latest, "stale patch must not write");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn current_reclassify_preview_version_succeeds_and_returns_new_token() {
        let Some((state, user_id, session_id)) = import_postgres_test_state().await else {
            return;
        };
        let runtime = state
            .open_postgres_repository_runtime("current-reclassify-preview-version")
            .expect("postgres runtime");
        let pool = runtime.pool();
        let canonical_user = UserId::new(user_id as u64).expect("positive user id");
        let preview_id = bill_analyser_db::insert_preview_bill(
            pool,
            &session_id,
            canonical_user,
            &ImportPreviewDraft {
                preview_date: "2026-08-13 10:00:00".into(),
                preview_type: "支出".into(),
                preview_amount_cents: 3_000,
                preview_description: "current original".into(),
                preview_selected: true,
                ..ImportPreviewDraft::default()
            },
        )
        .expect("insert current-version reclassify preview");
        let before = bill_analyser_db::get_preview_bill_by_id(pool, preview_id, canonical_user)
            .expect("load current-version preview")
            .expect("current-version preview exists");

        let (status, body) = import_test_response(
            import_reclassify_runtime_handler(
                State(state),
                Path(session_id.clone()),
                import_test_headers(user_id),
                Json(json!({
                    "preview_updates": [{
                        "id": preview_id,
                        "description": "current reclassify writer",
                        "expected_row_version": before.version
                    }]
                })),
            )
            .await,
        )
        .await;

        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert_eq!(body["data"]["updated"], 1);
        assert_eq!(body["data"]["preview"][0]["id"], preview_id);
        assert_eq!(
            body["data"]["preview"][0]["preview_description"],
            "current reclassify writer"
        );
        assert_eq!(body["data"]["preview"][0]["row_version"], before.version + 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reclassify_repairs_a_missing_category_even_when_stale_feedback_claims_manual_ownership() {
        let Some((state, user_id, session_id)) = import_postgres_test_state().await else {
            return;
        };
        let runtime = state
            .open_postgres_repository_runtime("reclassify-stale-null-manual-category")
            .expect("postgres runtime");
        let pool = runtime.pool();
        let canonical_user = UserId::new(user_id as u64).expect("positive user id");
        let account_id: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (user_id,name,account_type,is_active) VALUES($1,'重分类修复账户','asset',true) RETURNING id",
        )
        .bind(user_id)
        .fetch_one(pool)
        .await
        .expect("insert reclassify account");
        let category_id: i64 = sqlx::query_scalar(
            "INSERT INTO categories (user_id,name,category_type,path,is_active) VALUES($1,'重分类修复分类','3','测试/重分类修复分类',true) RETURNING id",
        )
        .bind(user_id)
        .fetch_one(pool)
        .await
        .expect("insert reclassify category");
        sqlx::query(
            "INSERT INTO category_rules (user_id,category_id,name,rule_expression,priority,enabled) VALUES ($1,$2,'重分类修复规则',$3,1,true)",
        )
        .bind(user_id)
        .bind(category_id)
        .bind(json!({"expression":"OR={stale-null-rematch}","regex_enabled":false}))
        .execute(pool)
        .await
        .expect("insert reclassify category rule");
        let preview_id = bill_analyser_db::insert_preview_bill(
            pool,
            &session_id,
            canonical_user,
            &ImportPreviewDraft {
                preview_date: "2026-08-13 11:00:00".into(),
                preview_type: "支出".into(),
                preview_amount_cents: 4_200,
                preview_source_account_id: Some(account_id),
                preview_description: "stale-null-rematch".into(),
                preview_selected: false,
                preview_matching_feedback: json!({
                    "annotation": {
                        "is_manually_annotated": true,
                        "manual_fields": {
                            "category_id": true,
                            "source_account_id": false,
                            "destination_account_id": false
                        }
                    },
                    "identity_validation": {
                        "review_status": "requires_identity_review",
                        "issues": [{"field":"category_id","reason":"missing","value":null}]
                    }
                }),
                ..ImportPreviewDraft::default()
            },
        )
        .expect("insert stale null manual preview");
        let before = bill_analyser_db::get_preview_bill_by_id(pool, preview_id, canonical_user)
            .expect("load stale null preview")
            .expect("stale null preview exists");

        let (status, body) = import_test_response(
            import_reclassify_runtime_handler(
                State(state),
                Path(session_id.clone()),
                import_test_headers(user_id),
                Json(json!({
                    "preview_updates": [{
                        "id": preview_id,
                        "expected_row_version": before.version
                    }]
                })),
            )
            .await,
        )
        .await;

        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert_eq!(body["data"]["preview"][0]["category_id"], category_id);
        assert!(body["data"]["preview"][0]
            .pointer("/preview_matching_feedback/identity_validation")
            .is_none());
    }
