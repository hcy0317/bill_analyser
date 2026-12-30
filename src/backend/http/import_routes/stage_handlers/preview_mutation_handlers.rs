fn attach_expected_row_version(
    patch: ImportPreviewPatch,
    expected_row_version: i64,
) -> ImportPreviewPatch {
    patch.with_expected_row_version(expected_row_version)
}

fn expected_source_from_preview_update(
    object: &Map<String, Value>,
) -> Result<Option<ImportPreviewExpectedSource>, ImportV2RouteResponse> {
    let Some(expected_source) = object.get("expected_source") else {
        return Ok(None);
    };
    let invalid_source = || {
        import_v2_error_response(
            400,
            "expected_source must contain only positive integer source_id and source_version",
        )
    };
    let source = expected_source
        .as_object()
        .filter(|source| source.len() == 2)
        .ok_or_else(invalid_source)?;
    let positive_integer = |key: &str| {
        source
            .get(key)
            .and_then(Value::as_i64)
            .filter(|value| *value > 0)
    };
    let source_id = positive_integer("source_id").ok_or_else(invalid_source)?;
    let source_version = positive_integer("source_version").ok_or_else(invalid_source)?;

    // This opt-in is a single-purpose write, even when other fields are null or no-ops.
    const SOURCE_ACCOUNT_KEYS: &[&str] = &[
        "sourceAccountId",
        "preview_source_account_id",
        "previewSourceAccountId",
    ];
    let mut source_accounts = SOURCE_ACCOUNT_KEYS.iter().filter_map(|key| object.get(*key));
    let valid_account = source_accounts
        .next()
        .and_then(Value::as_i64)
        .is_some_and(|id| id > 0)
        && source_accounts.next().is_none();
    let has_other_fields = object.keys().any(|key| {
        !SOURCE_ACCOUNT_KEYS.contains(&key.as_str())
            && !matches!(
                key.as_str(),
                "id" | "preview_id"
                    | "previewId"
                    | "expected_row_version"
                    | "expectedRowVersion"
                    | "row_version"
                    | "rowVersion"
                    | "expected_source"
                    | "responseMode"
            )
    });
    if !valid_account || has_other_fields {
        return Err(import_v2_error_response(
            400,
            "expected_source requires exactly one positive integer source account ID and no other preview changes",
        ));
    }
    Ok(Some(ImportPreviewExpectedSource {
        source_id,
        source_version,
    }))
}

fn preview_source_conflict_response() -> ImportV2RouteResponse {
    let mut response = import_v2_error_response(
        409,
        "Preview source changed or row is not eligible for source account binding; please refresh",
    );
    response.body["code"] = json!("IMPORT_PREVIEW_SOURCE_CONFLICT");
    response
}

/// 处理单行 preview 更新，构建 patch、落库身份校验并返回更新后的单行。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn import_preview_update_runtime_handler(
    State(state): State<HttpAppState>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    #[cfg(not(coverage))]
    tracing::debug!(domain = "import_parser", operation = "import_preview_update_runtime_handler", "business operation entered");
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(user_id) => user_id,
        Err(response) => return route_response(response),
    };
    let runtime = match open_runtime(&state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };
    if let Err(response) = init_import_runtime_schema(&runtime) {
        return route_response(response);
    }
    match get_import_session(runtime.connection(), &session_id, user_id) {
        Ok(Some(_)) => {}
        Ok(None) => return route_response(import_session_not_found_response()),
        Err(error) => return route_response(db_error_response(error)),
    }
    let object = match payload_object(&payload) {
        Ok(object) => object,
        Err(response) => return route_response(response),
    };
    let preview_id = match preview_id_from_payload(object) {
        Ok(preview_id) => preview_id,
        Err(response) => return route_response(response),
    };
    let expected_row_version = match expected_row_version_from_payload(object) {
        Ok(expected_row_version) => expected_row_version,
        Err(response) => return route_response(response),
    };
    let expected_source = match expected_source_from_preview_update(object) {
        Ok(expected_source) => expected_source,
        Err(response) => return route_response(response),
    };
    observe_import_version_contract(
        "preview_update",
        "row_version",
        1,
        1,
    );
    let preview = match get_preview_bill_by_id(runtime.connection(), preview_id, user_id) {
        Ok(Some(preview)) if preview.session_id == session_id => preview,
        Ok(Some(_)) | Ok(None) => {
            return route_response(import_v2_error_response(404, "Preview bill not found"));
        }
        Err(error) => return route_response(db_error_response(error)),
    };
    let patch = match build_preview_patch_from_payload_with_category_lookup(
        runtime.connection(),
        user_id,
        preview.id,
        object,
    ) {
        Ok(patch) => patch,
        Err(response) => return route_response(response),
    };
    let patch = attach_expected_row_version(patch, expected_row_version);
    let patch = match expected_source {
        Some(expected_source) => patch.with_expected_source(expected_source),
        None => patch,
    };
    let updated = match update_preview_bill(runtime.connection(), &session_id, user_id, &patch) {
        Ok(updated) => updated,
        Err(bill_analyser_db::DbError::PreviewVersionConflict {
            preview_id,
            expected,
            ..
        }) => {
            let latest_row = match get_preview_bill_by_id(
                runtime.connection(),
                preview_id,
                user_id,
            ) {
                Ok(Some(row)) if row.session_id == session_id => row,
                Ok(Some(_)) | Ok(None) => {
                    return route_response(import_v2_error_response(404, "Preview bill not found"));
                }
                Err(error) => return route_response(db_error_response(error)),
            };
            return route_response(preview_row_version_conflict_response(expected, latest_row));
        }
        Err(DbError::PreviewSourceConflict) => {
            return route_response(preview_source_conflict_response());
        }
        Err(DbError::InvalidPreviewSourceAccount) => {
            return route_response(import_v2_error_response(
                400,
                "Source account must be an active account owned by the current user",
            ));
        }
        Err(error) => return route_response(db_error_response(error)),
    };
    let preview_item = match get_preview_bill_by_id(runtime.connection(), preview_id, user_id) {
        Ok(Some(preview)) if preview.session_id == session_id => preview_row_to_value(preview),
        Ok(Some(_)) | Ok(None) => Value::Null,
        Err(error) => return route_response(db_error_response(error)),
    };
    route_response(import_v2_data_response(json!({
        "updated": updated,
        "previewItem": preview_item,
    })))
}

/// 处理批量 reclassify 请求，复用 preview update patch 链路并刷新分类/账户匹配统计。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn import_reclassify_runtime_handler(
    State(state): State<HttpAppState>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    #[cfg(not(coverage))]
    tracing::debug!(domain = "import_parser", operation = "import_reclassify_runtime_handler", "business operation entered");
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(user_id) => user_id,
        Err(response) => return route_response(response),
    };
    let runtime = match open_runtime(&state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };
    if let Err(response) = init_import_runtime_schema(&runtime) {
        return route_response(response);
    }
    match get_import_session(runtime.connection(), &session_id, user_id) {
        Ok(Some(_)) => {}
        Ok(None) => return route_response(import_session_not_found_response()),
        Err(error) => return route_response(db_error_response(error)),
    }
    let update_items = match preview_update_items_from_payload(&payload) {
        Ok(update_items) => update_items,
        Err(response) => return route_response(response),
    };
    if update_items.is_empty() {
        observe_import_version_contract("preview_reclassify", "row_version", 1, 0);
        return route_response(import_version_required_response("row_version"));
    }
    let mut edits = BTreeMap::new();
    for item in update_items {
        let id = match preview_id_from_payload(item) {
            Ok(id) => id,
            Err(response) => return route_response(response),
        };
        let version = match expected_row_version_from_payload(item) {
            Ok(version) => version,
            Err(response) => return route_response(response),
        };
        if edits.insert(id, (version, item)).is_some() {
            return route_response(import_v2_error_response(400, "Duplicate preview ID"));
        }
    }
    observe_import_version_contract(
        "preview_reclassify",
        "row_version",
        edits.len(),
        edits.len(),
    );
    let target_ids = edits.keys().copied().collect::<Vec<_>>();
    run_import_recovery_activity(&state, user_id, Some(&session_id), "reclassify", async {
    let preview = match get_preview_by_ids(runtime.connection(), &session_id, &target_ids, user_id) {
        Ok(rows) if rows.len() == target_ids.len() => rows,
        Ok(_) => return route_response(import_v2_error_response(404, "Preview bill not found")),
        Err(error) => return route_response(db_error_response(error)),
    };
    let category_ids = edits.values()
        .filter_map(|(_, item)| first_value(item, &["categoryId", "category_id"]))
        .filter_map(value_to_i64)
        .filter(|id| *id > 0)
        .collect::<Vec<_>>();
    let categories = match get_import_preview_categories_by_ids(runtime.connection(), user_id, &category_ids) {
        Ok(categories) => categories,
        Err(error) => return route_response(db_error_response(error)),
    };
    let mut patches = BTreeMap::new();
    for (id, (version, item)) in edits {
        let patch = match build_preview_patch_from_payload_with_loaded_categories(id, item, &categories) {
            Ok(patch) => patch,
            Err(response) => return route_response(response),
        };
        patches.insert(id, attach_expected_row_version(patch, version));
    }
    let updated = match reclassify_preview_rows(
        runtime.connection(), &session_id, user_id, preview, Some(patches),
    ).await {
        Ok(updated) => updated,
        Err(bill_analyser_db::DbError::PreviewVersionConflict {
            preview_id,
            expected,
            ..
        }) => {
            return route_response(reclassification_conflict_response(
                runtime.connection(), &session_id, user_id, preview_id, expected,
            ));
        }
        Err(error) => return route_response(db_error_response(error)),
    };
    let preview = match get_preview_by_ids(runtime.connection(), &session_id, &target_ids, user_id) {
        Ok(preview) => preview,
        Err(error) => return route_response(db_error_response(error)),
    };
    let categorized = preview.iter().filter(preview_row_is_categorized).count();
    let account_matched = preview.iter().filter(preview_row_has_account).count();
    let preview: Vec<Value> = preview.into_iter().map(preview_row_to_value).collect();
    route_response(import_v2_data_response(json!({
        "session_id": session_id,
        "total": preview.len(),
        "categorized": categorized,
        "account_matched": account_matched,
        "session_samples_saved": 0,
        "annotation_applied": 0,
        "updated": updated,
        "preview": preview,
    })))
    }).await
}

fn reclassification_conflict_response(
    connection: &Connection,
    session_id: &str,
    user_id: UserId,
    preview_id: i64,
    expected: i64,
) -> ImportV2RouteResponse {
    match get_preview_bill_by_id(connection, preview_id, user_id) {
        Ok(Some(row)) if row.session_id == session_id => preview_row_version_conflict_response(expected, row),
        Ok(_) => import_v2_error_response(404, "Preview bill not found"),
        Err(error) => db_error_response(error),
    }
}

async fn reclassify_preview_rows(
    connection: &Connection,
    session_id: &str,
    user_id: UserId,
    mut preview: Vec<ImportPreviewRow>,
    edits: Option<BTreeMap<i64, ImportPreviewPatch>>,
) -> Result<usize, DbError> {
    if let Some(edits) = &edits {
        bill_analyser_db::import_staging::overlay_preview_edits(
            connection, user_id, &mut preview, edits,
        ).await?;
    }
    let mut drafts = preview.iter().map(import_preview_draft_from_row).collect::<Vec<_>>();
    if edits.is_some() {
        for draft in &mut drafts {
            invalidate_reclassification_dependent_signals(draft);
        }
    }
    {
        #[cfg(test)]
        let connection = &tests::RECLASSIFY_EVALUATION_POOL.try_with(Clone::clone)
            .unwrap_or_else(|_| connection.clone());
        ImportStage2::evaluate(connection, user_id, &mut drafts, None).await?;
    }
    if let Some(edits) = &edits {
        for (row, draft) in preview.iter().zip(&mut drafts) {
            preserve_reclassification_clears(draft, &edits[&row.id], &row.preview_type);
        }
    }
    enforce_import_preview_invariants(&mut drafts);
    let patches = preview.iter().zip(&drafts).map(|(row, draft)| {
        let mut patch = import_preview_patch_from_draft(row.id, draft);
        if let Some(edits) = &edits {
            let edit = &edits[&row.id];
            // The projected feedback already includes ownership for the edited fields.
            // Replaying ManualAnnotation here would mark every Stage 2 result as manual.
            patch.changes.extend(edit.changes.iter().filter(|(field, _)| matches!(field,
                ImportPreviewPatchField::Date | ImportPreviewPatchField::Amount
                | ImportPreviewPatchField::Counterparty | ImportPreviewPatchField::PaymentMethod
                | ImportPreviewPatchField::Description
            )).cloned());
            patch.expected_row_version = edit.expected_row_version;
            // Stale decisions were cleared before Stage 2. Keep its fresh feedback.
            patch.invalidate_learning_evidence = edit.clear_learning_decision || edit.clear_llm_decision;
        } else {
            patch.expected_row_version = Some(row.version);
        }
        patch
    }).collect::<Vec<_>>();
    #[cfg(test)]
    let _ = tests::BEFORE_RECLASSIFY_PUBLISH.try_with(|write| write());
    update_preview_bills_batch(connection, session_id, user_id, &patches)
}

/// Reclassification changes the semantic inputs consumed by recommendation and history matching.
/// Drop those projections before rebuilding the intelligence chain so the response cannot expose
/// an accepted/rejected recommendation or destructive history plan for the previous row state.
fn invalidate_reclassification_dependent_signals(draft: &mut ImportPreviewDraft) {
    clear_automatic_identities(draft);
    draft.preview_recurring_id = None;
    draft.preview_recurring_name.clear();
    draft.preview_recurring_candidate_count = 0;
    draft.preview_recurring_match_score = 0.0;
    draft.preview_recurring_match_reasons.clear();
    draft.preview_recurring_matched_date.clear();

    let Some(feedback) = draft.preview_matching_feedback.as_object_mut() else {
        draft.preview_matching_feedback = json!({});
        return;
    };

    feedback.remove("learning");
    feedback.remove("llm");
    feedback.remove("history");
    feedback.remove("recurring");

    let reconciliation_depends_on_history = feedback
        .get("reconciliation")
        .and_then(Value::as_object)
        .is_some_and(|reconciliation| {
            [
                "planned_operation",
                "history_bill_id",
                "history_bill_version",
                "operation_id",
                "acknowledgement_token",
                "destructive_ack_required",
            ]
            .iter()
            .any(|key| reconciliation.contains_key(*key))
        });
    if reconciliation_depends_on_history {
        feedback.remove("reconciliation");
    }
}

async fn reclassify_dematerialized_preview_items(
    runtime: &mut ImportRuntime,
    session_id: &str,
    user_id: UserId,
    group_id: i64,
    operation_id: &str,
    preview_ids: &[i64],
) -> Result<Vec<Value>, bill_analyser_db::DbError> {
    let activity = bill_analyser_db::import_staging::begin_import_recovery_activity(
        runtime.pool(), session_id, user_id, "reclassify",
    )?;
    let outcome = async {
    let Some(owner_token) =
        claim_import_group_reclassification(runtime.connection(), user_id, group_id)?
    else {
        let (status, items) = get_import_group_reclassification_state(
            runtime.connection(),
            user_id,
            group_id,
            operation_id,
        )?;
        return match status.as_str() {
            "completed" if !items.is_empty() => Ok(items),
            "completed" => Err(bill_analyser_db::DbError::InvalidOperation(
                "decision group reclassification completed without preview items".into(),
            )),
            "running" | "pending" => Err(bill_analyser_db::DbError::InvalidOperation(
                "decision group reclassification pending".into(),
            )),
            "failed" => Err(bill_analyser_db::DbError::InvalidOperation(
                "decision group reclassification retry conflict".into(),
            )),
            _ => Err(bill_analyser_db::DbError::InvalidOperation(
                "decision group reclassification state missing".into(),
            )),
        };
    };
    let result =
        reclassify_dematerialized_preview_items_claimed(runtime, session_id, user_id, preview_ids)
            .await;
    match &result {
        Ok(items) => finish_import_group_reclassification(
            runtime.connection(),
            user_id,
            group_id,
            operation_id,
            &owner_token,
            "completed",
            None,
            items,
        )?,
        Err(error) => finish_import_group_reclassification(
            runtime.connection(),
            user_id,
            group_id,
            operation_id,
            &owner_token,
            "failed",
            Some(&error.to_string()),
            &[],
        )?,
    }
    result
    }.await;
    bill_analyser_db::import_staging::finish_import_recovery_activity(
        runtime.pool(), session_id, user_id, &activity,
    )?;
    outcome
}

async fn reclassify_dematerialized_preview_items_claimed(
    runtime: &mut ImportRuntime,
    session_id: &str,
    user_id: UserId,
    preview_ids: &[i64],
) -> Result<Vec<Value>, bill_analyser_db::DbError> {
    let preview = get_preview_by_ids(runtime.connection(), session_id, preview_ids, user_id)?;
    if preview.is_empty() {
        return Err(bill_analyser_db::DbError::InvalidOperation(
            "decision group reclassification has no preview rows".into(),
        ));
    }
    reclassify_preview_rows(
        runtime.connection(),
        session_id,
        user_id,
        preview,
        None,
    )
    .await?;
    let items = get_preview_by_ids(runtime.connection(), session_id, preview_ids, user_id)?
        .into_iter()
        .map(preview_row_to_value)
        .collect::<Vec<_>>();
    if items.is_empty() {
        return Err(bill_analyser_db::DbError::InvalidOperation(
            "decision group reclassification produced no preview items".into(),
        ));
    }
    Ok(items)
}
