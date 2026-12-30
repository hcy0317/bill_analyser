use sha2::{Digest as _, Sha256};

const CONFIRM_RECEIPT_SCHEMA_VERSION: i16 = 1;
const CONFIRM_RESPONSE_SCHEMA_VERSION: i16 = 1;
const CONFIRM_HTTP_SUCCESS_STATUS: i16 = 200;

#[derive(Debug)]
struct LockedImportSession {
    id: i64,
    status: String,
    metadata: Value,
    version: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct StoredConfirmReceipt {
    receipt_schema_version: i16,
    command_fingerprint: String,
    request_session_version: i64,
    response_schema_version: i16,
    http_status: i16,
    success_envelope: Value,
}

/// 兼容无历史改写 ack 的 confirm 入口，实际写入委托给带 ack 的事务实现。
pub fn confirm_preview_to_bills(
    pool: &PostgresPool,
    session_id: &str,
    user_id: UserId,
) -> DbResult<ConfirmPreviewResult> {
    confirm_preview_to_bills_with_ack(pool, session_id, user_id, None)
}

/// 锁定 user-scoped session 后，在同一事务内执行 ack/CAS、正式写入、回执和子表清理。
#[tracing::instrument(level = "debug", skip_all, fields(session_id = session_id))]
pub fn confirm_preview_to_bills_with_ack(
    pool: &PostgresPool,
    session_id: &str,
    user_id: UserId,
    history_acknowledgement: Option<&ImportHistoryRewriteAcknowledgement>,
) -> DbResult<ConfirmPreviewResult> {
    let outcome = confirm_import_command(
        pool,
        user_id,
        &ConfirmCommand {
            session_id: session_id.to_string(),
            expected_session_version: None,
            preview_patches: Vec::new(),
            selected_preview_ids: None,
            preserve_unpatched_selection: true,
            history_acknowledgement: history_acknowledgement.cloned(),
            declared_confirm_time_effects: Vec::new(),
        },
    )?;
    Ok(outcome.result)
}

/// Canonical HTTP-to-repository confirm entrypoint. The command is consumed by the locked
/// transaction; unsupported effect variants are rejected before any mutation.
#[tracing::instrument(
    level = "debug",
    skip_all,
    fields(session_key = %command.session_id)
)]
pub fn confirm_import_command(
    pool: &PostgresPool,
    user_id: UserId,
    command: &ConfirmCommand,
) -> DbResult<ConfirmOutcome> {
    confirm_import_command_with_receipt_read_source(
        pool,
        user_id,
        command,
        ConfirmReceiptReadSource::Metadata,
    )
}

/// Canonical confirm entrypoint with an explicit terminal receipt authority.
///
/// New confirmations always keep the existing metadata + typed projection write contract. The
/// selector affects terminal replay reads only, so operators can stage and roll back the cutover
/// without introducing a second confirm writer.
#[tracing::instrument(
    level = "debug",
    skip_all,
    fields(session_key = %command.session_id, receipt_read_source = read_source.as_str())
)]
pub fn confirm_import_command_with_receipt_read_source(
    pool: &PostgresPool,
    user_id: UserId,
    command: &ConfirmCommand,
    read_source: ConfirmReceiptReadSource,
) -> DbResult<ConfirmOutcome> {
    confirm_import_command_with_version_requirement(
        pool,
        user_id,
        command,
        read_source,
        false,
        ConfirmReviewRequirement::Legacy,
    )
}

pub fn confirm_versioned_import_command_with_receipt_read_source(
    pool: &PostgresPool,
    user_id: UserId,
    command: &ConfirmCommand,
    read_source: ConfirmReceiptReadSource,
) -> DbResult<ConfirmOutcome> {
    confirm_import_command_with_version_requirement(
        pool, user_id, command, read_source, true, ConfirmReviewRequirement::Legacy,
    )
}

#[derive(Clone, Copy)]
enum ConfirmReviewRequirement<'a> {
    Legacy,
    Required(Option<&'a str>),
}

/// An active session can only commit a reviewed command. Existing v1 terminal receipts
/// remain replayable with their original fingerprint and no review token.
pub fn confirm_reviewed_import_command_with_receipt_read_source(
    pool: &PostgresPool,
    user_id: UserId,
    command: &ConfirmCommand,
    plan_token: Option<&str>,
    read_source: ConfirmReceiptReadSource,
) -> DbResult<ConfirmOutcome> {
    confirm_import_command_with_version_requirement(
        pool, user_id, command, read_source, true, ConfirmReviewRequirement::Required(plan_token),
    )
}

fn confirm_import_command_with_version_requirement(
    pool: &PostgresPool,
    user_id: UserId,
    command: &ConfirmCommand,
    read_source: ConfirmReceiptReadSource,
    require_session_version: bool,
    review_requirement: ConfirmReviewRequirement<'_>,
) -> DbResult<ConfirmOutcome> {
    tracing::info!(
        domain = "import_confirm",
        operation = "confirm",
        outcome = "started",
        session_key = %command.session_id,
        receipt_read_source = read_source.as_str(),
        request_session_version = ?command.expected_session_version,
        response_schema_version = CONFIRM_RESPONSE_SCHEMA_VERSION,
        "import confirmation started"
    );
    let result = confirm_import_command_in_transaction(
        pool,
        user_id,
        command,
        read_source,
        require_session_version,
        review_requirement,
    );
    match &result {
        Ok(outcome) => tracing::info!(
            domain = "import_confirm",
            operation = "confirm",
            outcome = if outcome.replayed { "replayed" } else { "committed" },
            session_key = %command.session_id,
            receipt_read_source = read_source.as_str(),
            request_session_version = ?command.expected_session_version,
            response_schema_version = CONFIRM_RESPONSE_SCHEMA_VERSION,
            http_status = CONFIRM_HTTP_SUCCESS_STATUS,
            "import confirmation transaction completed"
        ),
        Err(error) => tracing::warn!(
            domain = "import_confirm",
            operation = "confirm",
            outcome = "rolled_back",
            session_key = %command.session_id,
            receipt_read_source = read_source.as_str(),
            request_session_version = ?command.expected_session_version,
            rollback_reason = confirm_rollback_reason(error),
            "import confirmation transaction rolled back"
        ),
    }
    result
}

fn confirm_plan_validation_error(
    error: ConfirmPlanBuildError,
    command: &ConfirmCommand,
    session: &LockedImportSession,
    request_session_version: i64,
) -> DbError {
    if let Some(validation_error_count) = error.validation_error_count() {
        tracing::warn!(
            domain = "import_confirm",
            operation = "validation",
            outcome = "failed",
            validation_kind = error.validation_kind(),
            session_key = %command.session_id,
            request_session_version,
            session_version = session.version,
            validation_error_count,
            "import confirmation validation failed"
        );
    } else {
        tracing::warn!(
            domain = "import_confirm",
            operation = "validation",
            outcome = "failed",
            validation_kind = error.validation_kind(),
            session_key = %command.session_id,
            request_session_version,
            session_version = session.version,
            "import confirmation validation failed"
        );
    }
    error.into_db_error()
}

fn confirm_import_command_in_transaction(
    pool: &PostgresPool,
    user_id: UserId,
    command: &ConfirmCommand,
    read_source: ConfirmReceiptReadSource,
    require_session_version: bool,
    review_requirement: ConfirmReviewRequirement<'_>,
) -> DbResult<ConfirmOutcome> {
    block_on_db(async move {
        let user_id = user_id_i64(user_id)?;
        let mut tx = pool.begin().await?;
        let session =
            lock_import_session_for_confirm(&mut tx, &command.session_id, user_id).await?;
        let receipt = if session.status == "confirmed" {
            Some(
                stored_confirm_receipt_from_source(
                    &mut tx,
                    &session,
                    user_id,
                    read_source,
                )
                .await?,
            )
        } else {
            None
        };
        let request_session_version = command.expected_session_version.unwrap_or_else(|| {
            receipt
                .as_ref()
                .map(|receipt| receipt.request_session_version)
                .unwrap_or(session.version)
        });
        let legacy_fingerprint = confirm_command_fingerprint(command, request_session_version)?;
        let command_fingerprint = match review_requirement {
            ConfirmReviewRequirement::Required(Some(token)) => {
                reviewed_confirm_fingerprint(command, &legacy_fingerprint, token)?
            }
            ConfirmReviewRequirement::Legacy | ConfirmReviewRequirement::Required(None) => {
                legacy_fingerprint
            }
        };
        tracing::debug!(
            domain = "import_confirm",
            operation = "fingerprint_classification",
            outcome = if receipt.is_some() { "terminal" } else { "new" },
            session_key = %command.session_id,
            request_session_version,
            session_version = session.version,
            "import confirmation fingerprint classified"
        );

        if let Some(receipt) = receipt {
            if receipt.command_fingerprint != command_fingerprint {
                tracing::warn!(
                    domain = "import_confirm",
                    operation = "fingerprint_classification",
                    outcome = "fingerprint_conflict",
                    session_key = %command.session_id,
                    request_session_version,
                    session_version = session.version,
                    "terminal import confirmation rejected a different command"
                );
                return Err(DbError::InvalidOperation(
                    "import confirm command fingerprint conflict".to_string(),
                ));
            }
            if receipt.http_status != CONFIRM_HTTP_SUCCESS_STATUS
                || receipt.response_schema_version != CONFIRM_RESPONSE_SCHEMA_VERSION
            {
                return Err(DbError::InvalidOperation(
                    "unsupported import confirm receipt response".to_string(),
                ));
            }
            tx.commit().await?;
            tracing::info!(
                domain = "import_confirm",
                operation = "fingerprint_classification",
                outcome = "replay",
                session_key = %command.session_id,
                request_session_version,
                session_version = session.version,
                "terminal import confirmation replayed stored receipt"
            );
            let result = confirm_preview_result_from_receipt_envelope(&receipt.success_envelope)?;
            return Ok(ConfirmOutcome {
                result,
                replayed: true,
            });
        }
        let expected_session_version = match command.expected_session_version {
            Some(version) => version,
            None if require_session_version => {
                return Err(DbError::InvalidOperation(
                    "expected_session_version is required".to_string(),
                ));
            }
            None => session.version,
        };
        if expected_session_version != session.version {
            tracing::warn!(
                domain = "import_confirm",
                operation = "validation",
                outcome = "failed",
                validation_kind = "session_version",
                session_key = %command.session_id,
                request_session_version,
                session_version = session.version,
                "import confirmation validation failed"
            );
            return Err(DbError::import_session_version_conflict(
                &command.session_id,
                expected_session_version,
                session.version,
            ));
        }

        if let ConfirmReviewRequirement::Required(token) = review_requirement {
            let token = token.ok_or_else(|| {
                DbError::InvalidOperation("confirm_plan_token is required".to_string())
            })?;
            let current_review = build_confirm_review_on_tx(
                &mut tx, user_id, session.id, session.version, command, true,
            )
            .await?;
            if token != current_review.plan_token {
                return Err(DbError::InvalidOperation("confirm review snapshot changed".to_string()));
            }
        }
        apply_confirm_command_mutations(&mut tx, session.id, user_id, command).await?;
        let previews =
            load_selected_preview_rows_for_confirm(&mut tx, session.id, user_id).await?;
        let prepared_plan = prepare_confirm_plan(
            &command.session_id,
            previews,
            command.history_acknowledgement.as_ref(),
        )
        .map_err(|error| {
            confirm_plan_validation_error(error, command, &session, request_session_version)
        })?;
        let identity_maps = load_import_identity_maps_on_tx(&mut tx, user_id).await?;
        let plan = build_confirm_plan(prepared_plan, &identity_maps).map_err(|error| {
            confirm_plan_validation_error(error, command, &session, request_session_version)
        })?;

        for history_write in &plan.history_writes {
            let history_plan = &history_write.plan;
            apply_history_confirm_plan(
                &mut tx,
                user_id,
                &history_write.preview,
                history_plan,
                &identity_maps,
            )
            .await?;
            tracing::debug!(
                domain = "import_confirm",
                operation = history_plan.operation.as_str(),
                outcome = "cas_applied",
                session_key = %command.session_id,
                request_session_version,
                session_version = session.version,
                request_history_version = history_plan.history_bill_version,
                "history confirmation operation CAS completed"
            );
        }
        let created_bill_ids =
            batch_create_postgres_bills_in_transaction(
                pool,
                &mut tx,
                user_id,
                &plan.bill_drafts,
            )
            .await?;
        apply_confirm_time_effect_boundary(&mut tx, &command.declared_confirm_time_effects)
            .await?;
        let mut result = plan.result;
        result.confirmed_count = created_bill_ids.len() + plan.history_writes.len();
        let success_envelope = confirm_receipt_success_envelope(&result);
        let receipt = StoredConfirmReceipt {
            receipt_schema_version: CONFIRM_RECEIPT_SCHEMA_VERSION,
            command_fingerprint,
            request_session_version: session.version,
            response_schema_version: CONFIRM_RESPONSE_SCHEMA_VERSION,
            http_status: CONFIRM_HTTP_SUCCESS_STATUS,
            success_envelope,
        };
        persist_confirm_receipt(
            &mut tx,
            session.id,
            user_id,
            &receipt,
            result.confirmed_count,
        )
        .await?;
        tracing::debug!(
            domain = "import_confirm",
            operation = "receipt_persistence",
            outcome = "persisted",
            session_key = %command.session_id,
            request_session_version,
            session_version = session.version,
            receipt_schema_version = CONFIRM_RECEIPT_SCHEMA_VERSION,
            response_schema_version = CONFIRM_RESPONSE_SCHEMA_VERSION,
            "import confirmation receipt persisted"
        );
        clear_import_session_child_data_on_tx(
            &mut tx,
            user_id,
            session.id,
            &command.session_id,
        )
        .await?;
        tracing::debug!(
            domain = "import_confirm",
            operation = "child_cleanup",
            outcome = "completed",
            session_key = %command.session_id,
            request_session_version,
            session_version = session.version,
            "import confirmation child staging data cleared"
        );
        tx.commit().await?;
        Ok(ConfirmOutcome {
            result,
            replayed: false,
        })
    })
}

fn confirm_rollback_reason(error: &DbError) -> &'static str {
    match error {
        DbError::InvalidOperation(message) if message.contains("fingerprint conflict") => {
            "fingerprint_conflict"
        }
        DbError::InvalidOperation(message)
            if message == "expected_session_version is required" =>
        {
            "session_version_required"
        }
        DbError::ImportSessionVersionConflict { .. } => "session_version_conflict",
        DbError::InvalidOperation(message)
            if message.contains("identity validation") || message.contains("requires review") =>
        {
            "preview_validation"
        }
        DbError::InvalidOperation(message) if message.contains("history") => {
            "history_operation"
        }
        DbError::InvalidOperation(message) if message.contains("receipt") => {
            "receipt_persistence"
        }
        DbError::InvalidOperation(_) | DbError::ImportRecoveryConflict { .. } => "invalid_operation",
        DbError::PreviewVersionConflict { .. } => "preview_version_conflict",
        DbError::PreviewSourceConflict => "preview_source_conflict",
        DbError::InvalidPreviewSourceAccount => "invalid_preview_source_account",
        DbError::PreviewSelectionConflict { .. } => "preview_selection_conflict",
        DbError::PreviewSelectionTargetMismatch { .. } => "preview_selection_target_mismatch",
        DbError::Postgres(_) => "postgres",
        DbError::Io(_) => "io",
        DbError::UnsafePath(_) => "unsafe_path",
        DbError::PreviewActionLimitExceeded { .. } => "preview_action_limit",
        DbError::PreviewLlmStateConflict => "preview_llm_state_conflict",
        DbError::LlmCandidateStateConflict { .. } => "llm_candidate_state_conflict",
    }
}

#[cfg(test)]
mod rollback_reason_tests {
    use super::*;

    #[test]
    fn guarded_source_errors_have_distinct_rollback_reasons() {
        for (error, reason) in [
            (DbError::PreviewSourceConflict, "preview_source_conflict"),
            (
                DbError::InvalidPreviewSourceAccount,
                "invalid_preview_source_account",
            ),
            (
                DbError::preview_version_conflict(7, 2, 3),
                "preview_version_conflict",
            ),
            (
                DbError::InvalidOperation("invalid preview fixture".into()),
                "invalid_operation",
            ),
        ] {
            assert_eq!(confirm_rollback_reason(&error), reason);
        }
    }
}
