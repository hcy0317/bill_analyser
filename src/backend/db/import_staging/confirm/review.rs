/// A read-only snapshot of what the user is about to confirm, independent of preview paging.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportConfirmReview {
    pub session_version: i64,
    pub selected_count: usize,
    pub history_operations: Vec<ImportHistoryRewriteAcknowledgementOperation>,
    pub plan_token: String,
}

/// The review route never stages edits or writes bills/receipts. Its view comes from a single
/// PostgreSQL snapshot, even if another window edits the session while the plan is being read.
pub fn prepare_import_confirm_review(
    pool: &PostgresPool,
    user_id: UserId,
    command: &ConfirmCommand,
) -> DbResult<ImportConfirmReview> {
    block_on_db(async move {
        let user_id = user_id_i64(user_id)?;
        let mut tx = pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
        let (session_id, version, status): (i64, i64, String) = sqlx::query_as(
            "SELECT id, version, status FROM import_sessions WHERE session_key = $1 AND user_id = $2",
        )
        .bind(&command.session_id)
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| DbError::InvalidOperation("import session not found".to_string()))?;
        if status == "confirmed" {
            return Err(DbError::InvalidOperation(
                "confirmed import session is terminal".to_string(),
            ));
        }
        let review = build_confirm_review_on_tx(&mut tx, user_id, session_id, version, command, false).await?;
        tx.commit().await?;
        Ok(review)
    })
}

async fn build_confirm_review_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    session_db_id: i64,
    session_version: i64,
    command: &ConfirmCommand,
    lock_rows: bool,
) -> DbResult<ImportConfirmReview> {
    let mut patches = BTreeMap::new();
    for patch in &command.preview_patches {
        if patches.insert(patch.preview_id, patch).is_some() {
            return Err(DbError::InvalidOperation("duplicate confirm preview patch".to_string()));
        }
    }
    let explicit = command.selected_preview_ids.as_ref().map(|ids| {
        ids.iter().copied().collect::<BTreeSet<_>>()
    });
    let preserve = explicit.is_none()
        && (command.preview_patches.is_empty() || command.preserve_unpatched_selection);
    let requested = patches.keys().copied().chain(explicit.iter().flatten().copied())
        .collect::<BTreeSet<_>>();
    let projection = r#"SELECT p.*, s.session_key
          FROM import_preview_rows p JOIN import_sessions s ON s.id = p.session_id
          WHERE p.user_id = $1 AND p.session_id = $2 AND (p.id = ANY($3) OR ($4 AND p.selected))
          ORDER BY p.id"#;
    let sql = if lock_rows { format!("{projection} FOR UPDATE OF p") } else { projection.to_string() };
    let rows = sqlx::query(&sql)
    .bind(user_id)
    .bind(session_db_id)
    .bind(requested.iter().copied().collect::<Vec<_>>())
    .bind(preserve)
    .fetch_all(&mut **tx)
    .await?;
    let identity_maps = if patches.is_empty() {
        None
    } else {
        Some(load_import_identity_maps_on_tx(tx, user_id).await?)
    };
    let mut seen = BTreeSet::new();
    let mut hasher = Sha256::new();
    let mut canonical_command = command.clone();
    canonical_command.history_acknowledgement = None;
    hash_confirm_review_part(&mut hasher, &json!({
        "schema": "import-confirm-review-v1",
        "user_id": user_id,
        "session_id": session_db_id,
        "version": session_version,
        "command": confirm_command_fingerprint(&canonical_command, session_version)?,
    }))?;
    let mut history_operations = Vec::new();
    let mut selected_count = 0;
    for row in &rows {
        let mut preview = preview_from_pg_row(row)?;
        let version = preview.version;
        let id = preview.id;
        seen.insert(id);
        let original_selected = preview.preview_selected;
        preview.preview_selected &= preserve;
        if let Some(patch) = patches.get(&id) {
            let expected = patch.expected_row_version.ok_or_else(|| {
                DbError::InvalidOperation("expected_row_version is required".to_string())
            })?;
            if expected != version {
                return Err(DbError::preview_version_conflict(id, expected, version));
            }
            let payload = row.try_get::<Value, _>("preview_payload")?;
            let normalized = canonicalize_confirm_category_patch(tx, user_id, patch).await?;
            let maps = identity_maps.as_ref().expect("identity maps loaded for draft projections");
            preview = project_preview_patch(preview, payload, &normalized, maps)?.preview;
        }
        if let Some(explicit) = &explicit {
            preview.preview_selected = explicit.contains(&id);
        }
        // Bind original row versions for the whole effective selection and all draft writes,
        // not just the visible page or the rows for which the user supplied edits.
        hash_confirm_review_part(&mut hasher, &json!([
            id, version, original_selected && preserve, preview.preview_selected
        ]))?;
        if !preview.preview_selected {
            continue;
        }
        selected_count += 1;
        if let Some(plan) = history_confirm_plan_from_preview(&command.session_id, &preview)? {
            history_operations.push(ImportHistoryRewriteAcknowledgementOperation {
                preview_id: id,
                operation_id: plan.operation_id,
                planned_operation: plan.operation.as_str().to_string(),
                history_bill_id: plan.history_bill_id,
                history_bill_version: plan.history_bill_version,
                acknowledgement_token: plan.acknowledgement_token,
            });
        }
    }
    if !requested.is_subset(&seen) {
        return Err(DbError::InvalidOperation("preview bill not found in import session".to_string()));
    }
    verify_confirm_review_history(tx, user_id, &history_operations).await?;
    hash_confirm_review_part(&mut hasher, &history_operations)?;
    Ok(ImportConfirmReview {
        session_version,
        selected_count,
        history_operations,
        plan_token: hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect(),
    })
}

async fn verify_confirm_review_history(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    history: &[ImportHistoryRewriteAcknowledgementOperation],
) -> DbResult<()> {
    if history.is_empty() {
        return Ok(());
    }
    let target_ids: Vec<_> = history.iter().map(|operation| operation.history_bill_id).collect();
    let current: BTreeMap<_, _> = sqlx::query_as::<_, (i64, i64)>(
        "SELECT id, version FROM bills WHERE user_id = $1 AND id = ANY($2) AND NOT is_deleted",
    )
    .bind(user_id)
    .bind(target_ids)
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .collect();
    for operation in history {
        if current.get(&operation.history_bill_id) != Some(&operation.history_bill_version) {
            return Err(DbError::InvalidOperation("history bill confirm CAS mismatch".to_string()));
        }
    }
    Ok(())
}

fn reviewed_confirm_fingerprint(
    command: &ConfirmCommand,
    legacy_fingerprint: &str,
    token: &str,
) -> DbResult<String> {
    let mut versions: Vec<_> = command.preview_patches.iter()
        .map(|patch| (patch.preview_id, patch.expected_row_version)).collect();
    versions.sort_unstable();
    let mut hasher = Sha256::new();
    hash_confirm_review_part(&mut hasher, &(
        "import-confirm-reviewed-command-v1", legacy_fingerprint, token, versions,
    ))?;
    Ok(hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn hash_confirm_review_part(hasher: &mut Sha256, value: &impl Serialize) -> DbResult<()> {
    let bytes = serde_json::to_vec(value)
        .map_err(|_| DbError::InvalidOperation("invalid confirm review facts".to_string()))?;
    hasher.update((bytes.len() as u64).to_be_bytes());
    hasher.update(bytes);
    Ok(())
}
