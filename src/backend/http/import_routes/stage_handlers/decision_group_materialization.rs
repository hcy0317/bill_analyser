struct ImportDecisionGroupMaterializationInput {
    session_id: String,
    user_id: UserId,
    duplicate_groups: Vec<DuplicateGroup>,
    transfer_pairs: Vec<TransferPair>,
    templates: Vec<bill_analyser_db::ImportParserTemplateRow>,
    standard_rows: Vec<bill_analyser_db::ImportStandardRow>,
    history_duplicate_plan: Vec<HistoryDuplicatePreviewPlan>,
    history_transfer_plan: Vec<HistoryTransferPreviewPlan>,
}

struct PublishedStage2Preview {
    inserted_preview: usize,
    preview_insert_elapsed_ms: u128,
    _preview_clear_elapsed_ms: u128,
    _preview_writer_elapsed_ms: u128,
    _history_materialization_elapsed_ms: u128,
}

enum Stage2PreviewPublishError {
    Database(bill_analyser_db::DbError),
    Pending,
}

fn publish_stage2_preview(
    pool: &PostgresPool,
    preview_drafts: &[ImportPreviewDraft],
    base_rows: &[Option<ImportPreviewBaseRow>],
    mut input: ImportDecisionGroupMaterializationInput,
    _stage_started_at: Instant,
) -> Result<PublishedStage2Preview, Stage2PreviewPublishError> {
    let template_count = input.templates.len();
    let user_id = input.user_id;
    let session_id = input.session_id.clone();
    refresh_history_duplicate_materialization_payloads(
        &mut input.history_duplicate_plan,
        preview_drafts,
    );
    refresh_history_transfer_materialization_payloads(
        &mut input.history_transfer_plan,
        preview_drafts,
    );
    let _preview_insert_started_at = Instant::now();
    let write = publish_stage2_preview_batch(
        pool,
        &session_id,
        user_id,
        preview_drafts,
        base_rows,
        !input.templates.is_empty(),
    )
    .map_err(Stage2PreviewPublishError::Database)?;
    let inserted_preview = write.inserted_preview;
    let _preview_clear_elapsed_ms = write.elapsed_preview_clear_ms;
    let _preview_writer_elapsed_ms = write.elapsed_preview_writer_ms;
    let _history_materialization_started_at = Instant::now();
    insert_import_history_materializations_batch(
        pool,
        &session_id,
        user_id,
        &input
            .history_duplicate_plan
            .iter()
            .map(|plan| plan.materialization.clone())
            .chain(
                input
                    .history_transfer_plan
                    .iter()
                    .map(|plan| plan.materialization.clone()),
            )
            .collect::<Vec<_>>(),
    )
    .map_err(Stage2PreviewPublishError::Database)?;
    let _history_materialization_elapsed_ms =
        import_stage_elapsed_ms(_history_materialization_started_at);
    let _preview_insert_elapsed_ms = import_stage_elapsed_ms(_preview_insert_started_at);
    set_import_decision_materialization_status(pool, &session_id, user_id, "pending").map_err(|error| {
        tracing::error!(operation = "import_decision_group_materialization", error = %error, "failed to mark decision materialization pending");
        Stage2PreviewPublishError::Pending
    })?;
    spawn_import_decision_group_materialization(pool.clone(), input);
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "import_dedup_runtime_handler",
        user_id = user_id.get(),
        session_id = %session_id,
        preview_rows = inserted_preview,
        elapsed_ms = _preview_insert_elapsed_ms,
        elapsed_preview_clear_ms = _preview_clear_elapsed_ms,
        elapsed_preview_writer_ms = _preview_writer_elapsed_ms,
        elapsed_history_materialization_ms = _history_materialization_elapsed_ms,
        decision_groups_deferred = true,
        decision_groups_elapsed_ms = 0u128,
        "stage2 preview inserted"
    );
    let _status_update_started_at = Instant::now();
    update_import_session_status(
        pool,
        &ImportSessionStatusUpdate {
            session_id: session_id.clone(),
            user_id,
            status: "preview".to_string(),
            total_parsed: Some(usize_to_i64(template_count)),
            total_preview: Some(usize_to_i64(inserted_preview)),
            total_confirmed: None,
        },
    )
    .map_err(Stage2PreviewPublishError::Database)?;
    let _updated_templates =
        mark_unprocessed_parser_templates_processed_for_session(pool, &session_id, user_id)
            .map_err(Stage2PreviewPublishError::Database)?;
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "import_dedup_runtime_handler",
        user_id = user_id.get(),
        session_id = %session_id,
        template_rows = template_count,
        updated_template_rows = _updated_templates,
        total_elapsed_ms = import_stage_elapsed_ms(_stage_started_at),
        status_elapsed_ms = import_stage_elapsed_ms(_status_update_started_at),
        "stage2 status updated"
    );
    Ok(PublishedStage2Preview {
        inserted_preview,
        preview_insert_elapsed_ms: _preview_insert_elapsed_ms,
        _preview_clear_elapsed_ms,
        _preview_writer_elapsed_ms,
        _history_materialization_elapsed_ms,
    })
}

fn spawn_import_decision_group_materialization(
    pool: PostgresPool,
    input: ImportDecisionGroupMaterializationInput,
) {
    tokio::task::spawn_blocking(move || {
        let started_at = Instant::now();
        let preview_rows_for_groups =
            match get_preview_by_session(&pool, &input.session_id, input.user_id, false) {
                Ok(rows) => rows,
                Err(error) => {
                    let _ = set_import_decision_materialization_failed(
                        &pool,
                        &input.session_id,
                        input.user_id,
                        &error.to_string(),
                    );
                    tracing::error!(
                        domain = "import_parser",
                        operation = "import_decision_group_materialization",
                        user_id = input.user_id.get(),
                        session_id = %input.session_id,
                        error = %error,
                        "import decision group materialization failed to load preview rows"
                    );
                    return;
                }
            };
        let decision_groups = build_import_match_decision_groups(ImportMatchDecisionGroupInput {
            session_id: &input.session_id,
            duplicate_groups: &input.duplicate_groups,
            transfer_pairs: &input.transfer_pairs,
            templates: &input.templates,
            standard_rows: &input.standard_rows,
            preview_rows: &preview_rows_for_groups,
            history_duplicate_plan: &input.history_duplicate_plan,
            history_transfer_plan: &input.history_transfer_plan,
        });
        match insert_import_decision_groups_batch(
            &pool,
            &input.session_id,
            input.user_id,
            &decision_groups,
        ) {
            Ok(inserted) => {
                if let Err(error) = set_import_decision_materialization_status(
                    &pool,
                    &input.session_id,
                    input.user_id,
                    "completed",
                ) {
                    tracing::error!(operation = "import_decision_group_materialization", error = %error, "failed to mark decision group materialization completed");
                    return;
                }
                tracing::debug!(
                    domain = "import_parser",
                    operation = "import_decision_group_materialization",
                    user_id = input.user_id.get(),
                    session_id = %input.session_id,
                    decision_groups = inserted,
                    elapsed_ms = import_stage_elapsed_ms(started_at),
                    "import decision group materialization completed"
                );
            }
            Err(error) => {
                let _ = set_import_decision_materialization_failed(
                    &pool,
                    &input.session_id,
                    input.user_id,
                    &error.to_string(),
                );
                tracing::error!(
                    domain = "import_parser",
                    operation = "import_decision_group_materialization",
                    user_id = input.user_id.get(),
                    session_id = %input.session_id,
                    error = %error,
                    elapsed_ms = import_stage_elapsed_ms(started_at),
                    "import decision group materialization failed"
                );
            }
        }
    });
}
