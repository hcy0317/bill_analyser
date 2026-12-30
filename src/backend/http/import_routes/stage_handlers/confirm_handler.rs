/// 处理导入 confirm 请求：HTTP 仅构造规范化命令，所有读写由单个 DB 事务入口完成。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn import_confirm_runtime_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "import_confirm_runtime_handler",
        "business operation entered"
    );
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(user_id) => user_id,
        Err(response) => return route_response(response),
    };
    let command = match confirm_command_from_payload(&payload) {
        Ok(command) => command,
        Err(response) => return route_response(response),
    };
    let plan_token = match confirm_plan_token_from_payload(&payload) {
        Ok(token) => token,
        Err(response) => return route_response(response),
    };
    observe_import_version_contract(
        "confirm",
        "session_version",
        1,
        usize::from(command.expected_session_version.is_some()),
    );
    let runtime = match open_runtime(&state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };

    match bill_analyser_db::import_staging::confirm_reviewed_import_command_with_receipt_read_source(
        runtime.pool(),
        user_id,
        &command,
        plan_token,
        state.config.confirm_receipt_read_source,
    ) {
        Ok(outcome) => route_response(import_stage_confirm_success(ImportStageConfirmData {
            imported_count: outcome.result.confirmed_count,
            skipped_count: outcome.result.skipped_count + outcome.result.duplicate_count,
            errors: outcome.result.errors,
        })),
        Err(DbError::ImportSessionVersionConflict {
            session_id,
            expected,
            ..
        }) => route_response(match load_import_session_summary(&runtime, &session_id, user_id) {
            Ok(Some(session)) => confirm_session_version_conflict_response(expected, session),
            Ok(None) => import_session_not_found_response(),
            Err(error) => db_error_response(error),
        }),
        Err(error) => route_response(confirm_review_error_response(
            &runtime, &command.session_id, user_id, error,
        )),
    }
}

pub async fn import_confirm_plan_runtime_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(user_id) => user_id,
        Err(response) => return route_response(response),
    };
    let command = match confirm_command_from_payload(&payload) {
        Ok(command) => command,
        Err(response) => return route_response(response),
    };
    let runtime = match open_runtime(&state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };
    match bill_analyser_db::import_staging::prepare_import_confirm_review(runtime.pool(), user_id, &command) {
        Ok(plan) => route_response(import_v2_data_response(json!(plan))),
        Err(error) => route_response(confirm_review_error_response(&runtime, &command.session_id, user_id, error)),
    }
}

fn confirm_command_from_payload(
    payload: &Value,
) -> Result<ConfirmCommand, ImportV2RouteResponse> {
    let object = payload_object(payload)?;
    let session_id = required_session_id_from_payload(object)?;
    let expected_session_version = optional_confirm_session_version(object)?;
    let history_acknowledgement = history_rewrite_acknowledgement_from_payload(object)?;
    let declared_confirm_time_effects = declared_confirm_time_effects_from_payload(object)?;
    let preview_patches = preview_update_items_from_payload(payload)?
        .into_iter()
        .map(confirm_preview_patch_from_payload)
        .collect::<Result<Vec<_>, _>>()?;
    let selected_preview_ids = selected_preview_ids_from_payload(object)?;
    let preserve_unpatched_selection = first_value(
        object,
        &["preserve_unpatched_selection", "preserveUnpatchedSelection"],
    )
    .and_then(Value::as_bool)
    .unwrap_or(false);

    Ok(ConfirmCommand {
        session_id,
        expected_session_version,
        preview_patches,
        selected_preview_ids,
        preserve_unpatched_selection,
        history_acknowledgement,
        declared_confirm_time_effects,
    })
}

fn optional_confirm_session_version(
    object: &Map<String, Value>,
) -> Result<Option<i64>, ImportV2RouteResponse> {
    let Some(value) = first_value(
        object,
        &[
            "expected_session_version",
            "expectedSessionVersion",
            "session_version",
            "sessionVersion",
        ],
    ) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    value_to_i64(value)
        .filter(|version| *version > 0)
        .map(Some)
        .ok_or_else(|| import_v2_error_response(400, "Invalid expected session version"))
}

fn selected_preview_ids_from_payload(
    object: &Map<String, Value>,
) -> Result<Option<Vec<i64>>, ImportV2RouteResponse> {
    let Some(value) = first_value(object, &["selected_ids", "selectedIds"]) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let values = value
        .as_array()
        .ok_or_else(|| import_v2_error_response(400, "Invalid selected preview ids"))?;
    for value in values {
        value_to_i64(value)
            .filter(|id| *id > 0)
            .ok_or_else(|| import_v2_error_response(400, "Invalid selected preview ids"))?;
    }
    Ok(id_list_field_from_object(
        object,
        &["selected_ids", "selectedIds"],
    ))
}

fn declared_confirm_time_effects_from_payload(
    object: &Map<String, Value>,
) -> Result<Vec<ConfirmTimeEffect>, ImportV2RouteResponse> {
    let Some(value) = first_value(
        object,
        &[
            "declared_confirm_time_effects",
            "declaredConfirmTimeEffects",
            "confirm_time_effects",
            "confirmTimeEffects",
        ],
    ) else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let effects = value
        .as_array()
        .ok_or_else(|| import_v2_error_response(400, "Invalid confirm-time effects"))?;
    if effects.is_empty() {
        Ok(Vec::new())
    } else {
        Err(import_v2_error_response(
            400,
            "Unsupported confirm-time effects",
        ))
    }
}

fn confirm_preview_patch_from_payload(
    object: &Map<String, Value>,
) -> Result<ImportPreviewPatch, ImportV2RouteResponse> {
    let preview_id = preview_id_from_payload(object)?;
    let mut patch = build_preview_patch_from_payload(preview_id, object)?;
    if let Some(version) = first_value(object, &["expected_row_version", "expectedRowVersion", "row_version", "rowVersion"])
        .filter(|value| !value.is_null())
    {
        patch.expected_row_version = Some(value_to_i64(version).filter(|value| *value > 0)
            .ok_or_else(|| import_v2_error_response(400, "Invalid expected_row_version"))?);
    }
    if let Some(value) = first_value(object, &["categoryId", "category_id"]) {
        patch
            .changes
            .retain(|(field, _)| {
                !matches!(
                    field,
                    ImportPreviewPatchField::CategoryId
                        | ImportPreviewPatchField::MainCategory
                        | ImportPreviewPatchField::SubCategory
                )
            });
        if let Some(category_id) = value_to_i64(value).filter(|value| *value > 0) {
            patch.changes.push((
                ImportPreviewPatchField::CategoryId,
                ImportPreviewPatchValue::Integer(category_id),
            ));
        } else {
            patch
                .changes
                .push((ImportPreviewPatchField::CategoryId, ImportPreviewPatchValue::Null));
            set_preview_patch_text_change(
                &mut patch,
                ImportPreviewPatchField::MainCategory,
                String::new(),
            );
            set_preview_patch_text_change(
                &mut patch,
                ImportPreviewPatchField::SubCategory,
                String::new(),
            );
        }
    }
    Ok(patch)
}

fn confirm_plan_token_from_payload(payload: &Value) -> Result<Option<&str>, ImportV2RouteResponse> {
    let object = payload_object(payload)?;
    let Some(value) = first_value(object, &["confirm_plan_token", "confirmPlanToken"]) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    value.as_str()
        .filter(|token| token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
        .map(Some)
        .ok_or_else(|| import_v2_error_response(400, "Invalid confirm_plan_token"))
}

fn confirm_review_error_response(runtime: &ImportRuntime, session_id: &str, user_id: UserId, error: DbError) -> ImportV2RouteResponse {
    match error {
        DbError::PreviewVersionConflict { preview_id, expected, .. } => {
            match get_preview_bill_by_id(runtime.connection(), preview_id, user_id) {
                Ok(Some(row)) if row.session_id == session_id => preview_row_version_conflict_response(expected, row),
                Ok(Some(_)) | Ok(None) => import_v2_error_response(404, "Preview bill not found"),
                Err(error) => db_error_response(error),
            }
        }
        DbError::InvalidOperation(message) => confirm_invalid_operation_response(&message),
        error => db_error_response(error),
    }
}

fn confirm_review_conflict_response(reason: &str) -> ImportV2RouteResponse {
    ImportV2RouteResponse {
        status_code: 409,
        body: json!({
            "success": false,
            "error": "Import confirmation changed, please review again",
            "code": "IMPORT_CONFIRM_REVIEW_CONFLICT",
            "data": {"reason": reason},
        }),
    }
}

fn confirm_invalid_operation_is_conflict(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains("fingerprint conflict")
        || message.contains("session version")
        || message.contains("confirm cas mismatch")
        || message.contains("confirmed import session is terminal")
}

fn confirm_invalid_operation_response(message: &str) -> ImportV2RouteResponse {
    if message == "import session not found" {
        return import_session_not_found_response();
    }
    if message.starts_with("preview bill not found") {
        return import_v2_error_response(404, "Preview bill not found");
    }
    if message == "invalid category" {
        return import_v2_error_response(400, "Invalid category");
    }
    if message == "expected_session_version is required" {
        return import_version_required_response("session_version");
    }
    if message == "expected_row_version is required" {
        return import_version_required_response("row_version");
    }
    if message == "confirm_plan_token is required" {
        return import_version_required_response("confirm_plan_token");
    }
    if message == "confirm review snapshot changed" {
        return confirm_review_conflict_response("preview_changed");
    }
    if message.starts_with("history bill CAS mismatch") || message == "history bill confirm CAS mismatch" || message == "history materialization CAS mismatch" {
        return confirm_review_conflict_response("history_changed");
    }
    if confirm_invalid_operation_is_conflict(message) {
        return import_v2_error_response(409, message);
    }
    import_v2_error_response(400, message)
}

fn confirm_session_version_conflict_response(
    expected_session_version: i64,
    latest_session: ImportSessionSummary,
) -> ImportV2RouteResponse {
    let actual_session_version = latest_session.session_version;
    ImportV2RouteResponse {
        status_code: 409,
        body: json!({
            "success": false,
            "error": "Import session changed, please refresh",
            "code": "IMPORT_SESSION_VERSION_CONFLICT",
            "data": {
                "expected_session_version": expected_session_version,
                "actual_session_version": actual_session_version,
                "session": latest_session,
            },
        }),
    }
}

fn history_rewrite_acknowledgement_from_payload(
    object: &Map<String, Value>,
) -> Result<Option<ImportHistoryRewriteAcknowledgement>, ImportV2RouteResponse> {
    let Some(value) = first_value(
        object,
        &[
            "history_rewrite_acknowledgement",
            "historyRewriteAcknowledgement",
            "history_rewrite_ack",
            "historyRewriteAck",
        ],
    ) else {
        return Ok(None);
    };
    let mut acknowledgement =
        serde_json::from_value::<ImportHistoryRewriteAcknowledgement>(value.clone()).map_err(
            |_| import_v2_error_response(400, "Invalid history rewrite acknowledgement"),
        )?;
    for operation in &mut acknowledgement.operations {
        let Some(canonical_operation) = normalize_history_operation(&operation.planned_operation)
        else {
            return Err(import_v2_error_response(
                400,
                "Invalid history rewrite acknowledgement operation",
            ));
        };
        operation.planned_operation = canonical_operation.as_str().to_string();
    }
    Ok(Some(acknowledgement))
}

#[cfg(test)]
mod confirm_handler_contract_tests {
    use super::*;

    fn acknowledgement_payload(planned_operation: &str) -> Value {
        json!({
            "acknowledged": true,
            "selectedPreviewIds": [7],
            "operations": [{
                "previewId": 7,
                "operationId": "operation-7",
                "plannedOperation": planned_operation,
                "historyBillId": 42,
                "historyBillVersion": 3,
                "acknowledgementToken": "token-7"
            }],
            "selectionScope": {"mode": "selected"}
        })
    }

    #[test]
    fn confirm_payload_aliases_build_the_same_command_shape() {
        for payload in [
            json!({
                "session_id": "session-7",
                "expected_session_version": 9,
                "preview_updates": [{
                    "id": 7,
                    "category_id": 42,
                    "mainCategory": "client value",
                    "subCategory": "client value",
                    "description": "edited"
                }],
                "selected_ids": [7],
                "preserve_unpatched_selection": true,
                "history_rewrite_acknowledgement": acknowledgement_payload("merge_transfer"),
                "declared_confirm_time_effects": []
            }),
            json!({
                "sessionId": "session-7",
                "expectedSessionVersion": 9,
                "previewUpdates": [{
                    "previewId": 7,
                    "categoryId": 42,
                    "mainCategory": "client value",
                    "subCategory": "client value",
                    "description": "edited"
                }],
                "selectedIds": [7],
                "preserveUnpatchedSelection": true,
                "historyRewriteAcknowledgement": acknowledgement_payload("merge_current_bill_transfer"),
                "declaredConfirmTimeEffects": []
            }),
        ] {
            let command = confirm_command_from_payload(&payload).expect("valid confirm command");
            assert_eq!(command.session_id, "session-7");
            assert_eq!(command.expected_session_version, Some(9));
            assert_eq!(command.selected_preview_ids, Some(vec![7]));
            assert!(command.preserve_unpatched_selection);
            assert_eq!(command.preview_patches.len(), 1);
            assert!(command.preview_patches[0].changes.contains(&(
                ImportPreviewPatchField::CategoryId,
                ImportPreviewPatchValue::Integer(42),
            )));
            assert!(!command.preview_patches[0].changes.iter().any(|(field, _)| {
                matches!(
                    field,
                    ImportPreviewPatchField::MainCategory
                        | ImportPreviewPatchField::SubCategory
                )
            }));
            assert_eq!(
                command
                    .history_acknowledgement
                    .expect("history acknowledgement")
                    .operations[0]
                    .planned_operation,
                "merge_transfer_history"
            );
            assert!(command.declared_confirm_time_effects.is_empty());
        }
    }

    #[test]
    fn confirm_payload_rejects_i64_min_preview_money_before_db_access() {
        let error = confirm_command_from_payload(&json!({
            "session_id": "session-money-boundary",
            "preview_updates": [{
                "id": 7,
                "amountCents": i64::MIN
            }]
        }))
        .expect_err("confirm preview patches must reject i64::MIN at the HTTP boundary");

        assert_eq!(error.status_code, 400);
    }

    #[test]
    fn confirm_payload_preserves_absent_and_explicit_empty_selection() {
        let absent = confirm_command_from_payload(&json!({"session_id": "session-1"}))
            .expect("selection may be absent");
        let empty = confirm_command_from_payload(&json!({
            "session_id": "session-1",
            "selected_ids": []
        }))
        .expect("selection may be explicitly empty");

        assert!(absent.selected_preview_ids.is_none());
        assert_eq!(empty.selected_preview_ids, Some(Vec::new()));
    }

    #[test]
    fn confirm_payload_rejects_non_positive_session_versions() {
        for version in [json!(0), json!(-1)] {
            let error = confirm_command_from_payload(&json!({
                "session_id": "session-1",
                "expected_session_version": version
            }))
            .expect_err("session versions must be positive");
            assert_eq!(error.status_code, 400);
            assert_eq!(error.body["error"], "Invalid expected session version");
        }
    }

    #[test]
    fn history_rewrite_acknowledgement_normalizes_supported_aliases() {
        for (input, expected) in [
            ("update_history", "update_history"),
            ("update_current_bill", "update_history"),
            ("merge_transfer_history", "merge_transfer_history"),
            ("merge_current_bill_transfer", "merge_transfer_history"),
            ("merge_transfer", "merge_transfer_history"),
        ] {
            let payload = json!({"historyRewriteAcknowledgement": acknowledgement_payload(input)});
            let acknowledgement = history_rewrite_acknowledgement_from_payload(
                payload.as_object().expect("acknowledgement object"),
            )
            .expect("supported history rewrite operation")
            .expect("history rewrite acknowledgement");

            assert_eq!(acknowledgement.operations[0].planned_operation, expected);
        }
    }

    #[test]
    fn confirm_payload_rejects_unknown_operations_and_undeclared_effect_types() {
        let payload = json!({"historyRewriteAck": acknowledgement_payload("replace_history")});
        let error = history_rewrite_acknowledgement_from_payload(
            payload.as_object().expect("acknowledgement object"),
        )
        .expect_err("unknown operation must be rejected at the HTTP boundary");
        assert_eq!(error.status_code, 400);

        let error = confirm_command_from_payload(&json!({
            "session_id": "session-1",
            "confirmTimeEffects": [{"kind": "learning_accept"}]
        }))
        .expect_err("unsupported effects must not reach the repository");
        assert_eq!(error.status_code, 400);
        assert_eq!(error.body["error"], "Unsupported confirm-time effects");
    }

    #[test]
    fn confirm_repository_errors_keep_existing_not_found_and_category_statuses() {
        for (message, expected_status, expected_error) in [
            (
                "import session not found",
                404,
                "Session not found or expired",
            ),
            ("preview bill not found: 7", 404, "Preview bill not found"),
            (
                "preview bill not found in import session",
                404,
                "Preview bill not found",
            ),
            ("invalid category", 400, "Invalid category"),
            ("history bill CAS mismatch", 409, "Import confirmation changed, please review again"),
            ("history bill confirm CAS mismatch", 409, "Import confirmation changed, please review again"),
            ("history materialization CAS mismatch", 409, "Import confirmation changed, please review again"),
            (
                "import session version conflict: expected 2, current 3",
                409,
                "import session version conflict: expected 2, current 3",
            ),
        ] {
            let response = confirm_invalid_operation_response(message);
            assert_eq!(response.status_code, expected_status);
            assert_eq!(response.body["error"], expected_error);
        }
    }

    #[test]
    fn confirm_handler_has_one_transaction_command_call_and_no_direct_mutation_calls() {
        let source = include_str!("confirm_handler.rs");
        let handler = source
            .split("pub async fn import_confirm_runtime_handler")
            .nth(1)
            .expect("confirm handler source")
            .split("fn confirm_command_from_payload")
            .next()
            .expect("confirm handler boundary");

        assert_eq!(
            handler
                .matches("confirm_reviewed_import_command_with_receipt_read_source(")
                .count(),
            1
        );
        for forbidden in [
            "get_import_session(",
            "get_preview_bill_by_id(",
            "apply_preview_patches_preserving_selection(",
            "replace_preview_selection_with_patches(",
            "reset_session_preview_selection(",
            "update_preview_selection(",
            "confirm_preview_to_bills_with_ack(",
            "clear_session_data(",
            "init_global_learning_runtime_schema(",
        ] {
            assert!(
                !handler.contains(forbidden),
                "direct DB boundary call remains in confirm handler: {forbidden}"
            );
        }
    }
}
