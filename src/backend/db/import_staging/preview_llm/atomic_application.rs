/// The provider has already returned. No network call occurs under these locks.
pub fn apply_preview_llm_recommendation(
    pool: &PostgresPool,
    request: &ImportPreviewLlmApplyRequest<'_>,
) -> DbResult<ImportPreviewLlmDecisionResult> {
    if request.expected_row_version <= 0 {
        return Err(DbError::InvalidOperation(
            "expected_row_version is required".into(),
        ));
    }
    block_on_db(async move {
        let user_id = user_id_i64(request.user_id)?;
        let mut tx = pool.begin().await?;
        // Same session -> row lock order as confirm and ordinary preview writers.
        let (session_db_id, status) =
            lock_import_session_on_tx(&mut tx, request.session_id, user_id)
                .await
                .map_err(|error| match error {
                    DbError::InvalidOperation(_) => DbError::PreviewLlmStateConflict,
                    error => error,
                })?;
        if matches!(status.as_str(), "confirmed" | "cancelled" | "canceled") {
            return Err(DbError::PreviewLlmStateConflict);
        }
        let row = sqlx::query("SELECT p.*, s.session_key FROM import_preview_rows p JOIN import_sessions s ON s.id=p.session_id WHERE p.session_id=$1 AND p.user_id=$2 AND p.id=$3 FOR UPDATE OF p")
            .bind(session_db_id).bind(user_id).bind(request.preview_id).fetch_optional(&mut *tx).await?;
        let Some(row) = row else {
            return Ok(empty_llm_decision_result());
        };
        let preview = preview_from_pg_row(&row)?;
        let raw = json!(request.suggestion).to_string();
        if preview.version != request.expected_row_version {
            if let Some(replay) = llm_application_replay(&mut tx, request, &preview, &raw).await? {
                tx.commit().await?;
                return Ok(replay);
            }
            return Err(DbError::preview_version_conflict(
                request.preview_id,
                request.expected_row_version,
                preview.version,
            ));
        }
        if matches!(
            preview_llm_review_status(&preview.preview_matching_feedback).as_deref(),
            Some("accepted" | "rejected")
        ) {
            return Err(DbError::PreviewLlmStateConflict);
        }
        lock_llm_application_identities(&mut tx, user_id, &preview, request.suggestion).await?;
        let category = resolve_llm_suggested_category(
            &mut tx,
            user_id,
            request.suggestion,
            preview_has_authorized_transfer_feedback(&preview),
        )
        .await?;
        let identities = load_import_identity_maps_on_tx(&mut tx, user_id).await?;
        if [
            preview.category_id,
            request.suggestion.suggested_category_id,
        ]
        .into_iter()
        .flatten()
        .any(|id| !identities.active_categories.contains_key(&id))
        {
            return Err(DbError::InvalidOperation(
                "LLM category is inactive or outside user scope".into(),
            ));
        }
        let (patch, mut applied_fields) =
            prepare_llm_preview_patch(&preview, request, category.as_ref());
        if !apply_preview_patch_on_tx(&mut tx, session_db_id, user_id, &patch, &identities).await? {
            return Err(DbError::PreviewLlmStateConflict);
        }
        let updated =
            load_preview_bill_by_id_on_tx(&mut tx, session_db_id, request.preview_id, user_id)
                .await?
                .ok_or(DbError::PreviewLlmStateConflict)?;
        applied_fields.retain(|field| llm_identity_field_changed(field, &preview, &updated));
        let resolved_main_category = if !request.suggestion.suggested_main_category.trim().is_empty() {
            request.suggestion.suggested_main_category.clone()
        } else {
            category
                .as_ref()
                .map(|c| c.main_category.clone())
                .unwrap_or_default()
        };
        let resolved_sub_category = if !request.suggestion.suggested_sub_category.trim().is_empty() {
            request.suggestion.suggested_sub_category.clone()
        } else {
            category
                .as_ref()
                .map(|c| c.sub_category.clone())
                .unwrap_or_default()
        };
        let event_id = insert_llm_memory_event_on_connection(&mut tx, &LlmMemoryEventDraft {
            user_id: request.user_id,
            session_id: Some(request.session_id.into()), preview_id: Some(request.preview_id),
            event_type: "preview_generated".into(), decision: None,
            prompt_text: request.prompt_text.map(str::to_string), llm_response_raw: Some(raw),
            llm_provider: request.llm_provider.map(str::to_string), llm_model: request.llm_model.map(str::to_string),
            suggested_main_category: Some(resolved_main_category),
            suggested_sub_category: Some(resolved_sub_category),
            suggested_source_account: Some(request.suggestion.suggested_source_account.clone()),
            suggested_destination_account: Some(request.suggestion.suggested_destination_account.clone()),
            confidence: request.suggestion.confidence, user_correction_category: None, user_correction_account: None,
            snapshot_before: Some(json!(preview)), snapshot_after: Some(json!(updated)),
            metadata: Some(json!({"producer":"llm","actor":"system","action":if applied_fields.is_empty() {"recommend"} else {"prefill"},"evidence_state":"pending",
                "request_row_version":request.expected_row_version,"result_row_version":updated.version,"applied_fields":applied_fields})),
        }).await?;
        // Generated/prefilled suggestions are not trusted learning evidence and
        // therefore do not publish a positive-evidence vector outbox entry.
        tx.commit().await?;
        Ok(ImportPreviewLlmDecisionResult {
            preview: Some(updated),
            event_id: Some(event_id),
            applied_fields,
            state_conflict: false,
        })
    })
}

async fn llm_application_replay(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    request: &ImportPreviewLlmApplyRequest<'_>,
    preview: &ImportPreviewRow,
    raw: &str,
) -> DbResult<Option<ImportPreviewLlmDecisionResult>> {
    let event = sqlx::query("SELECT * FROM llm_memory_events WHERE user_id=$1 AND session_id=$2 AND preview_id=$3 AND event_type='preview_generated' AND metadata @> $4::jsonb ORDER BY id DESC LIMIT 1")
        .bind(user_id_i64(request.user_id)?).bind(request.session_id).bind(request.preview_id)
        .bind(json!({"request_row_version":request.expected_row_version}).to_string()).fetch_optional(&mut **tx).await?;
    let Some(event) = event else {
        return Ok(None);
    };
    let event = llm_memory_event_from_pg_row(&event)?;
    let metadata = event.metadata.unwrap_or_default();
    if metadata["result_row_version"].as_i64() != Some(preview.version)
        || event.llm_response_raw.as_deref() != Some(raw)
    {
        return Ok(None);
    }
    let applied_fields = metadata["applied_fields"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    Ok(Some(ImportPreviewLlmDecisionResult {
        preview: Some(preview.clone()),
        event_id: Some(event.id),
        applied_fields,
        state_conflict: false,
    }))
}

async fn lock_llm_application_identities(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    preview: &ImportPreviewRow,
    suggestion: &ImportPreviewLlmSuggestion,
) -> DbResult<()> {
    let categories = [preview.category_id, suggestion.suggested_category_id]
        .into_iter()
        .flatten()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let ids = [
        preview.preview_source_account_id,
        preview.preview_destination_account_id,
        suggestion.resolved_source_account_id,
        suggestion.resolved_destination_account_id,
    ]
    .into_iter()
    .flatten()
    .collect::<BTreeSet<_>>()
    .into_iter()
    .collect::<Vec<_>>();
    if !ids.is_empty() {
        let active = sqlx::query_scalar::<_, i64>("SELECT id FROM accounts WHERE user_id=$1 AND id=ANY($2) AND is_active=true ORDER BY id FOR SHARE")
        .bind(user_id).bind(&ids).fetch_all(&mut **tx).await?;
        if active.len() != ids.len() {
            return Err(DbError::InvalidOperation(
                "LLM account is inactive or outside user scope".into(),
            ));
        }
    }
    if !categories.is_empty() {
        let active = sqlx::query_scalar::<_, i64>("SELECT id FROM categories WHERE user_id=$1 AND id=ANY($2) AND is_active=true ORDER BY id FOR SHARE")
            .bind(user_id).bind(&categories).fetch_all(&mut **tx).await?;
        if active.len() != categories.len() {
            return Err(DbError::InvalidOperation(
                "LLM category is inactive or outside user scope".into(),
            ));
        }
    }
    Ok(())
}

fn llm_identity_field_changed(
    field: &str,
    before: &ImportPreviewRow,
    after: &ImportPreviewRow,
) -> bool {
    match field {
        "type" => before.preview_type != after.preview_type,
        "category_id" => before.category_id != after.category_id,
        "main_category" => before.preview_main_category != after.preview_main_category,
        "sub_category" => before.preview_sub_category != after.preview_sub_category,
        "source_account_id" => before.preview_source_account_id != after.preview_source_account_id,
        "destination_account_id" => {
            before.preview_destination_account_id != after.preview_destination_account_id
        }
        _ => false,
    }
}
