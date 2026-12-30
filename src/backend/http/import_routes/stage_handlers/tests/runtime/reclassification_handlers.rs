    async fn insert_reclassification_group(
        pool: &PostgresPool,
        session_id: &str,
        user_id: i64,
        status: &str,
        operation_id: &str,
    ) -> i64 {
        let session_db_id: i64 = sqlx::query_scalar(
            "SELECT id FROM import_sessions WHERE session_key=$1 AND user_id=$2",
        )
        .bind(session_id)
        .bind(user_id)
        .fetch_one(pool)
        .await
        .expect("session database id");
        let group_id: i64 = sqlx::query_scalar(
            "INSERT INTO import_decision_groups(session_id,user_id,group_type,group_key,signal_payload) VALUES($1,$2,'same_batch_transfer',$3,jsonb_build_object('reclassification',jsonb_build_object('status',$4::text,'lease_expires_at',clock_timestamp()+interval '5 minutes'))) RETURNING id",
        )
        .bind(session_db_id)
        .bind(user_id)
        .bind(format!("reclass-{operation_id}"))
        .bind(status)
        .fetch_one(pool)
        .await
        .expect("insert reclassification group");
        sqlx::query("INSERT INTO import_confirm_operations(session_id,user_id,operation_kind,operation_id,status,payload) VALUES($1,$2,'decision_group',$3,'completed',jsonb_build_object('group_id',$4,'result',jsonb_build_object('upserted_preview_items',jsonb_build_array())))")
            .bind(session_db_id)
            .bind(user_id)
            .bind(operation_id)
            .bind(group_id)
            .execute(pool)
            .await
            .expect("insert operation ledger");
        group_id
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn dematerialized_reclassification_covers_claim_finish_replay_and_state_errors() {
        let Some((state, user_id, session_id)) = import_postgres_test_state().await else {
            return;
        };
        let mut runtime = open_runtime(&state).expect("import runtime");
        let canonical_user = UserId::new(user_id as u64).expect("positive user id");
        let preview_id = bill_analyser_db::insert_preview_bill(
            runtime.connection(),
            &session_id,
            canonical_user,
            &ImportPreviewDraft {
                preview_date: "2026-07-11 12:00:00".into(),
                preview_type: "支出".into(),
                preview_amount_cents: 2_800,
                preview_destination_amount_cents: 2_800,
                preview_counterparty: "覆盖率商户".into(),
                preview_payment_method: "测试渠道".into(),
                preview_description: "撤销转账后重新分类".into(),
                preview_parser_id: "coverage-parser".into(),
                preview_selected: true,
                ..ImportPreviewDraft::default()
            },
        )
        .expect("insert preview");
        let operation_id = format!("reclass-success-{preview_id}");
        let group_id = insert_reclassification_group(
            runtime.connection(),
            &session_id,
            user_id,
            "pending",
            &operation_id,
        )
        .await;

        for (operation_id, decision) in [("invalid-decision", "unexpected"), ("", "accept")] {
            let result = apply_import_decision_group_command(
                runtime.connection(),
                canonical_user,
                &ImportDecisionGroupCommand {
                    operation_id: operation_id.into(),
                    session_id: session_id.clone(),
                    group_id,
                    decision: decision.into(),
                    expected_group_version: 1,
                    expected_preview_versions: vec![],
                },
            )
            .expect("invalid command returns a conflict result");
            assert_eq!(result, ImportDecisionGroupCommandResult::Conflict);
        }

        let items = reclassify_dematerialized_preview_items(
            &mut runtime,
            &session_id,
            canonical_user,
            group_id,
            &operation_id,
            &[preview_id],
        )
        .await
        .expect("claimed reclassification succeeds");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], preview_id);

        let replay = reclassify_dematerialized_preview_items(
            &mut runtime,
            &session_id,
            canonical_user,
            group_id,
            &operation_id,
            &[preview_id],
        )
        .await
        .expect("completed operation replays items");
        assert_eq!(replay, items);

        let completed_empty_operation = format!("reclass-empty-{preview_id}");
        let completed_empty_group = insert_reclassification_group(
            runtime.connection(),
            &session_id,
            user_id,
            "completed",
            &completed_empty_operation,
        )
        .await;
        let error = reclassify_dematerialized_preview_items(
            &mut runtime,
            &session_id,
            canonical_user,
            completed_empty_group,
            &completed_empty_operation,
            &[],
        )
        .await
        .expect_err("completed without items is invalid");
        assert!(error.to_string().contains("completed without preview items"));

        let running_operation = format!("reclass-running-{preview_id}");
        let running_group = insert_reclassification_group(
            runtime.connection(),
            &session_id,
            user_id,
            "running",
            &running_operation,
        )
        .await;
        let error = reclassify_dematerialized_preview_items(
            &mut runtime,
            &session_id,
            canonical_user,
            running_group,
            &running_operation,
            &[],
        )
        .await
        .expect_err("live running lease remains pending");
        assert!(error.to_string().contains("reclassification pending"));

        let unknown_operation = format!("reclass-unknown-{preview_id}");
        let unknown_group = insert_reclassification_group(
            runtime.connection(),
            &session_id,
            user_id,
            "unknown",
            &unknown_operation,
        )
        .await;
        let error = reclassify_dematerialized_preview_items(
            &mut runtime,
            &session_id,
            canonical_user,
            unknown_group,
            &unknown_operation,
            &[],
        )
        .await
        .expect_err("unknown state is rejected");
        assert!(error.to_string().contains("state missing"));

        let failed_operation = format!("reclass-failed-{preview_id}");
        let failed_group = insert_reclassification_group(
            runtime.connection(),
            &session_id,
            user_id,
            "failed",
            &failed_operation,
        )
        .await;
        let error = reclassify_dematerialized_preview_items(
            &mut runtime,
            &session_id,
            canonical_user,
            failed_group,
            &failed_operation,
            &[],
        )
        .await
        .expect_err("retry with no preview rows fails and records failure");
        assert!(error.to_string().contains("has no preview rows"));
        assert_eq!(
            get_import_group_reclassification_state(
                runtime.connection(),
                canonical_user,
                failed_group,
                &failed_operation,
            )
            .expect("failed state persisted")
            .0,
            "failed"
        );
    }

    struct ScopedReclassificationRows {
        targets: [i64; 3],
        unrelated: i64,
        other_session: i64,
        category: i64,
    }

    async fn scoped_reclassification_rows(
        pool: &PostgresPool,
        session_id: &str,
        user_id: i64,
        user: UserId,
    ) -> ScopedReclassificationRows {
        let category: i64 = sqlx::query_scalar(
            "INSERT INTO categories (user_id,name,category_type,path,is_active) VALUES ($1,'Scoped reclassification','3','Test/Scoped reclassification',true) RETURNING id",
        )
        .bind(user_id)
        .fetch_one(pool)
        .await
        .expect("insert scoped category");
        sqlx::query(
            "INSERT INTO category_rules (user_id,category_id,name,rule_expression,priority,enabled) VALUES ($1,$2,'Scoped reclassification',$3,1,true)",
        )
        .bind(user_id)
        .bind(category)
        .bind(json!({"expression": "OR={scoped-reclassify-marker}", "regex_enabled": false}))
        .execute(pool)
        .await
        .expect("insert scoped category rule");

        let other_session = format!("{session_id}-other");
        bill_analyser_db::create_import_session(
            pool,
            &ImportSessionDraft {
                session_id: other_session.clone(),
                user_id: user,
                file_count: 1,
            },
        )
        .expect("create another session for the same user");
        let insert = |session: &str, at: &str, selected| {
            bill_analyser_db::insert_preview_bill(
                pool,
                session,
                user,
                &ImportPreviewDraft {
                    preview_date: format!("2026-07-11 {at}:00"),
                    preview_type: "支出".into(),
                    preview_amount_cents: 2_800,
                    preview_description: "scoped-reclassify-marker original".into(),
                    preview_selected: selected,
                    // Stage 2 does not call a model; this old signal distinguishes
                    // the explicit edit invalidation from the claimed path.
                    preview_matching_feedback: json!({
                        "llm": {"review_status": "accepted", "reason": "previous inputs"}
                    }),
                    ..ImportPreviewDraft::default()
                },
            )
            .expect("insert preview for reclassification scope")
        };
        let later = insert(session_id, "12:00", true);
        let first = insert(session_id, "10:00", false);
        let tied = insert(session_id, "10:00", true);
        ScopedReclassificationRows {
            targets: [first, tied, later],
            unrelated: insert(session_id, "09:00", true),
            other_session: insert(&other_session, "08:00", true),
            category,
        }
    }

    fn persisted_reclassification_row(
        pool: &PostgresPool,
        id: i64,
        user: UserId,
    ) -> ImportPreviewRow {
        bill_analyser_db::get_preview_bill_by_id(pool, id, user)
            .expect("load persisted preview")
            .expect("preview still exists")
    }

    // The response projection does not expose every stored JSON key. Observe the
    // persistence boundary separately when asserting that rows were untouched.
    async fn reclassification_row_states(
        pool: &PostgresPool,
        user_id: i64,
        ids: &[i64],
    ) -> Vec<(i64, i64, Value)> {
        let rows = sqlx::query_as(
            "SELECT id, version, preview_payload FROM import_preview_rows WHERE user_id=$1 AND id=ANY($2) ORDER BY id",
        )
        .bind(user_id)
        .bind(ids)
        .fetch_all(pool)
        .await
        .expect("read preview payloads and versions");
        assert_eq!(rows.len(), ids.len());
        rows
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn direct_reclassification_keeps_target_order_scope_and_invalidates_old_signals() {
        let (state, user_id, session_id) = import_postgres_test_state()
            .await
            .expect("isolated PostgreSQL fixture is required");
        let runtime = open_runtime(&state).expect("import runtime");
        let pool = runtime.connection();
        let user = UserId::new(user_id as u64).expect("positive user id");
        let fixture = scoped_reclassification_rows(pool, &session_id, user_id, user).await;
        let targets = fixture.targets.map(|id| persisted_reclassification_row(pool, id, user));
        let untouched_ids = [fixture.unrelated, fixture.other_session];
        let untouched = untouched_ids.map(|id| persisted_reclassification_row(pool, id, user));
        let untouched_state = reclassification_row_states(pool, user_id, &untouched_ids).await;
        assert!(!targets[0].preview_selected);
        assert!(targets.iter().all(|row| row.category_id.is_none()
            && row.preview_matching_feedback.get("llm").is_some()));

        // Deliberately disagree with both the event-time order and the id tie-breaker.
        let updates = [2, 1, 0].map(|index| {
            let row = &targets[index];
            json!({
                "id": row.id,
                "expected_row_version": row.version,
                "description": "scoped-reclassify-marker edit"
            })
        });
        let (status, body) = import_test_response(
            import_reclassify_runtime_handler(
                State(state),
                Path(session_id),
                import_test_headers(user_id),
                Json(json!({"preview_updates": updates})),
            )
            .await,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert_eq!(body["data"]["updated"], 3);
        assert_eq!(body["data"]["total"], 3);
        let returned = body["data"]["preview"].as_array().expect("target preview array");
        assert_eq!(
            returned.iter().map(|row| row["id"].as_i64().expect("preview ID")).collect::<Vec<_>>(),
            fixture.targets
        );
        for (returned, before) in returned.iter().zip(&targets) {
            let after = persisted_reclassification_row(pool, before.id, user);
            assert_eq!(after.category_id, Some(fixture.category));
            assert_eq!(after.preview_description, "scoped-reclassify-marker edit");
            assert_eq!(after.preview_selected, before.preview_selected);
            assert!(after.preview_matching_feedback.get("llm").is_none());
            assert!(returned.pointer("/preview_matching_feedback/llm").is_none());
            assert_eq!(after.version, before.version + 1);
            assert_eq!(returned["row_version"], after.version);
        }
        for before in untouched {
            assert_eq!(persisted_reclassification_row(pool, before.id, user), before);
        }
        assert_eq!(
            reclassification_row_states(pool, user_id, &untouched_ids).await,
            untouched_state
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn split_group_reclassification_conflict_returns_the_concurrent_row_without_partial_publish() {
        let (state, user_id, session_id) = import_postgres_test_state().await.unwrap();
        let mut runtime = open_runtime(&state).unwrap();
        let pool = runtime.connection().clone();
        let user = UserId::new(user_id as u64).unwrap();
        let rows = scoped_reclassification_rows(&pool, &session_id, user_id, user).await;
        let [first, second, _] = rows.targets;
        let before = persisted_reclassification_row(&pool, first, user);
        let stale = persisted_reclassification_row(&pool, second, user);
        let operation = "split-row-conflict";
        let group_id = insert_reclassification_group(&pool, &session_id, user_id, "pending", operation).await;
        let command = ImportDecisionGroupCommand {
            operation_id: operation.into(), session_id: session_id.clone(), group_id,
            decision: "reject".into(), expected_group_version: 1, expected_preview_versions: vec![],
        };
        let mutation = bill_analyser_db::ImportDecisionGroupMutation {
            group_id, group_version: 2, decision_status: "rejected".into(),
            removed_preview_ids: vec![], upserted_preview_ids: vec![first, second],
            upserted_preview_items: vec![json!({"id": first}), json!({"id": second})],
        };
        let writer = pool.clone();
        let edit = move || {
            let patch = ImportPreviewPatch::new(second).with_change(
                ImportPreviewPatchField::Description, ImportPreviewPatchValue::Text("other edit".into()),
            );
            assert!(update_preview_bill(&writer, &session_id, user, &patch).unwrap());
        };
        let response = BEFORE_RECLASSIFY_PUBLISH.scope(Box::new(edit), decision_group_applied_response(
            &mut runtime, user, &command, mutation, DecisionGroupRoute::Group,
        )).await;
        let (status, body) = import_test_response(response).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], "PREVIEW_ROW_VERSION_CONFLICT");
        assert_eq!(body["data"]["expected_row_version"], stale.version);
        assert_eq!(body["data"]["actual_row_version"], stale.version + 1);
        assert_eq!(body["data"]["previewItem"]["preview_description"], "other edit");
        assert_eq!(persisted_reclassification_row(&pool, first, user), before);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn claimed_reclassification_preserves_signals_and_replays_without_rewriting() {
        let (state, user_id, session_id) = import_postgres_test_state()
            .await
            .expect("isolated PostgreSQL fixture is required");
        let mut runtime = open_runtime(&state).expect("import runtime");
        let user = UserId::new(user_id as u64).expect("positive user id");
        let fixture = scoped_reclassification_rows(runtime.connection(), &session_id, user_id, user).await;
        let targets = fixture.targets.map(|id| persisted_reclassification_row(runtime.connection(), id, user));
        let untouched_ids = [fixture.unrelated, fixture.other_session];
        let untouched = untouched_ids
            .map(|id| persisted_reclassification_row(runtime.connection(), id, user));
        let untouched_state = reclassification_row_states(runtime.connection(), user_id, &untouched_ids).await;
        let [first, tied, later] = fixture.targets;
        assert!(!targets[0].preview_selected);
        let operation = format!("scoped-claimed-reclassify-{first}");
        let group = insert_reclassification_group(runtime.connection(), &session_id, user_id, "pending", &operation).await;

        // Exercise the stateful claim/finish helper, not the decision-group HTTP route.
        let returned = reclassify_dematerialized_preview_items(
            &mut runtime,
            &session_id,
            user,
            group,
            &operation,
            &[later, tied, first, first, fixture.other_session],
        )
        .await
        .expect("claimed reclassification succeeds");
        assert_eq!(
            returned.iter().map(|row| row["id"].as_i64().expect("preview ID")).collect::<Vec<_>>(),
            fixture.targets
        );
        let after_claim = fixture.targets.map(|id| persisted_reclassification_row(runtime.connection(), id, user));
        for ((item, before), after) in returned.iter().zip(targets).zip(&after_claim) {
            assert_eq!(after.category_id, Some(fixture.category));
            assert_eq!(after.preview_selected, before.preview_selected);
            assert!(before.preview_matching_feedback.get("llm").is_some());
            assert_eq!(after.preview_matching_feedback["llm"], before.preview_matching_feedback["llm"]);
            assert_eq!(item["preview_matching_feedback"]["llm"], before.preview_matching_feedback["llm"]);
            assert_eq!(after.version, before.version + 1);
            assert_eq!(item["row_version"], after.version);
        }
        for before in &untouched {
            assert_eq!(&persisted_reclassification_row(runtime.connection(), before.id, user), before);
        }

        assert_eq!(
            reclassification_row_states(runtime.connection(), user_id, &untouched_ids).await,
            untouched_state
        );
        let all_ids = [first, tied, later, fixture.unrelated, fixture.other_session];
        let before_replay = reclassification_row_states(runtime.connection(), user_id, &all_ids).await;
        let replayed = reclassify_dematerialized_preview_items(
            &mut runtime,
            &session_id,
            user,
            group,
            &operation,
            &[fixture.unrelated, fixture.other_session],
        )
        .await
        .expect("completed operation returns its persisted result");
        assert_eq!(replayed, returned);
        for before in after_claim.into_iter().chain(untouched) {
            assert_eq!(persisted_reclassification_row(runtime.connection(), before.id, user), before);
        }
        assert_eq!(
            reclassification_row_states(runtime.connection(), user_id, &all_ids).await,
            before_replay
        );
    }
