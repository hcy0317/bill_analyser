/// A user-visible snapshot, not a deletion authorization by itself. Creation compares
/// every slot again while holding the owner and session locks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportRecoveryCreationPlan {
    pub sessions: Vec<ImportRecoverySlot>,
    pub evict_session_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportRecoverySlot {
    pub session_id: String,
    pub session_version: i64,
    pub status: String,
    pub updated_at: String,
    pub file_count: i64,
    pub parsed_count: i64,
    pub preview_count: i64,
    pub preview_revision: String,
    pub selected_count: i64,
    pub protected: bool,
}

pub fn import_recovery_creation_plan(
    pool: &PostgresPool,
    user_id: UserId,
) -> DbResult<ImportRecoveryCreationPlan> {
    block_on_db(async {
        let mut tx = pool.begin().await?;
        let user_id = user_id_i64(user_id)?;
        lock_import_session_retention_owner_on_tx(&mut tx, user_id).await?;
        let plan = import_recovery_plan_on_tx(&mut tx, user_id).await?;
        tx.rollback().await?;
        Ok(plan)
    })
}

pub fn create_import_session_with_consent(
    pool: &PostgresPool,
    draft: &ImportSessionDraft,
    consent: Option<&ImportRecoveryCreationPlan>,
) -> DbResult<i64> {
    block_on_db(async {
        let mut tx = pool.begin().await?;
        let id = prepare_import_session_with_consent_on_tx(&mut tx, draft, consent).await?;
        tx.commit().await?;
        Ok(id)
    })
}

async fn import_recovery_plan_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
) -> DbResult<ImportRecoveryCreationPlan> {
    // Lock in stable identity order before reading recency. This also serializes
    // with preview mutation/confirm; confirmed receipts are never candidates.
    sqlx::query("SELECT id FROM import_sessions WHERE user_id=$1 AND status <> 'confirmed' ORDER BY id FOR UPDATE")
        .bind(user_id).fetch_all(&mut **tx).await?;
    let rows = sqlx::query(r#"
        SELECT s.session_key,s.version,s.status,s.updated_at::text AS updated_at,s.file_count,
          (SELECT COUNT(*) FROM import_standard_rows r WHERE r.user_id=s.user_id AND r.session_id=s.id) AS parsed_count,
          p.preview_count,p.preview_revision,p.selected_count,
          (s.status <> 'preview'
            OR COALESCE(s.metadata->'recovery_activity','{}'::jsonb) <> '{}'::jsonb
            OR COALESCE(s.metadata#>>'{decision_group_materialization,status}','completed') <> 'completed'
            OR EXISTS(SELECT 1 FROM import_decision_groups g WHERE g.user_id=s.user_id AND g.session_id=s.id
                AND g.signal_payload#>>'{reclassification,status}'='running')
          ) AS protected
        FROM import_sessions s
        CROSS JOIN LATERAL (
          SELECT COUNT(*) AS preview_count,COUNT(*) FILTER (WHERE r.selected) AS selected_count,
            md5(COALESCE(string_agg(r.id::text||':'||r.version::text||':'||r.selected::text,',' ORDER BY r.id),'')) AS preview_revision
          FROM import_preview_rows r WHERE r.user_id=s.user_id AND r.session_id=s.id
        ) p
        WHERE s.user_id=$1 AND s.status <> 'confirmed'
        ORDER BY s.updated_at DESC,s.id DESC
        "#).bind(user_id).fetch_all(&mut **tx).await?;
    let sessions = rows
        .iter()
        .map(|row| -> DbResult<ImportRecoverySlot> {
            Ok(ImportRecoverySlot {
                session_id: row.try_get("session_key")?,
                session_version: row.try_get("version")?,
                status: row.try_get("status")?,
                updated_at: row.try_get("updated_at")?,
                file_count: row.try_get("file_count")?,
                parsed_count: row.try_get("parsed_count")?,
                preview_count: row.try_get("preview_count")?,
                preview_revision: row.try_get("preview_revision")?,
                selected_count: row.try_get("selected_count")?,
                protected: row.try_get("protected")?,
            })
        })
        .collect::<DbResult<Vec<_>>>()?;
    let evict_session_ids = sessions
        .iter()
        .skip(1)
        .map(|slot| slot.session_id.clone())
        .collect();
    Ok(ImportRecoveryCreationPlan {
        sessions,
        evict_session_ids,
    })
}

async fn prepare_import_session_with_consent_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    draft: &ImportSessionDraft,
    consent: Option<&ImportRecoveryCreationPlan>,
) -> DbResult<i64> {
    let user_id = user_id_i64(draft.user_id)?;
    lock_import_session_retention_owner_on_tx(tx, user_id).await?;
    let plan = import_recovery_plan_on_tx(tx, user_id).await?;
    if consent.is_some_and(|expected| expected != &plan) {
        return Err(DbError::ImportRecoveryConflict {
            code: "IMPORT_RECOVERY_SNAPSHOT_CHANGED",
        });
    }
    // A new import must not silently reset an existing key, including a receipt.
    let existing = sqlx::query(r#"SELECT s.id,s.status,
        (s.metadata='{}'::jsonb
         AND NOT EXISTS(SELECT 1 FROM import_sources r WHERE r.session_id=s.id AND r.user_id=s.user_id)
         AND NOT EXISTS(SELECT 1 FROM import_standard_rows r WHERE r.session_id=s.id AND r.user_id=s.user_id)
         AND NOT EXISTS(SELECT 1 FROM import_preview_rows r WHERE r.session_id=s.id AND r.user_id=s.user_id)) AS empty
        FROM import_sessions s WHERE s.user_id=$1 AND s.session_key=$2"#)
        .bind(user_id).bind(&draft.session_id).fetch_optional(&mut **tx).await?;
    if let Some(row) = existing {
        let status: String = row.try_get("status")?;
        // Older callers reserve an empty parsing slot before sending its files.
        // Reusing that slot is safe only when it has no data or in-flight marker.
        if status == "parsing" && row.try_get::<bool, _>("empty")? {
            return Ok(row.try_get("id")?);
        }
        return Err(DbError::InvalidOperation(
            if status == "confirmed" {
                "confirmed import session cannot be restaged"
            } else {
                "import session key already exists"
            }
            .into(),
        ));
    }
    if !plan.evict_session_ids.is_empty() {
        if consent.is_none() {
            return Err(DbError::ImportRecoveryConflict {
                code: "IMPORT_RECOVERY_CONSENT_REQUIRED",
            });
        }
        if plan.sessions.iter().skip(1).any(|slot| slot.protected) {
            return Err(DbError::ImportRecoveryConflict {
                code: "IMPORT_RECOVERY_PROTECTED",
            });
        }
        for slot in plan.sessions.iter().skip(1) {
            let id = sqlx::query_scalar::<_, i64>(
                "SELECT id FROM import_sessions WHERE user_id=$1 AND session_key=$2",
            )
            .bind(user_id)
            .bind(&slot.session_id)
            .fetch_one(&mut **tx)
            .await?;
            clear_import_session_child_data_on_tx(tx, user_id, id, &slot.session_id).await?;
            sqlx::query(
                "DELETE FROM import_sessions WHERE user_id=$1 AND id=$2 AND status <> 'confirmed'",
            )
            .bind(user_id)
            .bind(id)
            .execute(&mut **tx)
            .await?;
        }
    }
    prepare_import_session_for_staging_on_tx(tx, draft, false)
        .await?
        .ok_or_else(|| DbError::InvalidOperation("import session not found".into()))
}
