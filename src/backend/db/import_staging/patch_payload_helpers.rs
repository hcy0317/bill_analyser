async fn apply_preview_patch_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    session_db_id: i64,
    user_id: i64,
    patch: &ImportPreviewPatch,
    identity_maps: &ImportIdentityMaps,
) -> DbResult<bool> {
    let Some(row) = sqlx::query(
        "SELECT p.*, s.session_key FROM import_preview_rows p JOIN import_sessions s ON s.id = p.session_id WHERE p.id = $1 AND p.session_id = $2 AND p.user_id = $3 FOR UPDATE OF p",
    )
    .bind(patch.preview_id)
    .bind(session_db_id)
    .bind(user_id)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(false);
    };
    let preview = preview_from_pg_row(&row)?;
    if let Some(expected_source) = patch.expected_source {
        let expected = patch
            .expected_row_version
            .filter(|version| *version > 0)
            .ok_or_else(|| {
                DbError::InvalidOperation("positive expected row version required".into())
            })?;
        // The ordinary row CAS takes precedence over source/eligibility conflicts.
        if expected != preview.version {
            return Err(DbError::preview_version_conflict(
                patch.preview_id,
                expected,
                preview.version,
            ));
        }
        let account_id = source_account_id_for_guarded_patch(patch, expected_source)?;
        validate_preview_source_on_tx(tx, session_db_id, user_id, &row, &preview, expected_source)
            .await?;
        // The shared identity map is the same one used by projection. Lock and recheck
        // this account to serialize against concurrent deactivation until the patch commits.
        if !identity_maps.active_accounts.contains(&account_id)
            || sqlx::query_scalar::<_, i64>(
                "SELECT id FROM accounts WHERE id = $1 AND user_id = $2 AND is_active FOR SHARE",
            )
            .bind(account_id)
            .bind(user_id)
            .fetch_optional(&mut **tx)
            .await?
            .is_none()
        {
            return Err(DbError::InvalidPreviewSourceAccount);
        }
    }
    let payload = row
        .try_get::<Value, _>("preview_payload")
        .unwrap_or_else(|_| json!({}));
    let before = preview.clone();
    let mut projection = project_preview_patch(preview, payload, patch, identity_maps)?;
    let mut query = build_preview_row_update_query_for_fields(
        &projection.preview,
        projection.payload.to_string(),
        projection.signal_projection,
        patch
            .expected_source
            .is_none()
            .then_some((projection.amount_cents, projection.direction)),
        PreviewRowUpdateTarget {
            preview_id: patch.preview_id,
            session_db_id,
            user_id,
            expected_row_version: patch.expected_row_version,
        },
    );
    let changed = query.build().execute(&mut **tx).await?.rows_affected();
    if changed == 0 {
        if let Some(expected) = patch.expected_row_version {
            return Err(DbError::preview_version_conflict(
                patch.preview_id,
                expected,
                projection.preview.version,
            ));
        }
    } else {
        projection.preview.version += 1;
        reconcile_preview_learning_patch_on_tx(tx, &before, &projection.preview, patch).await?;
        observe_import_preview_signal_projection_parity(
            tx,
            &[patch.preview_id],
            "preview_patch",
        )
        .await?;
    }
    Ok(changed > 0)
}

fn source_account_id_for_guarded_patch(
    patch: &ImportPreviewPatch,
    source: ImportPreviewExpectedSource,
) -> DbResult<i64> {
    if source.source_id <= 0
        || source.source_version <= 0
        || patch.clear_transfer_decision
        || patch.clear_learning_decision
        || patch.clear_llm_decision
    {
        return Err(DbError::InvalidOperation(
            "invalid guarded source account patch".into(),
        ));
    }
    let [(ImportPreviewPatchField::SourceAccountId, value)] = patch.changes.as_slice() else {
        return Err(DbError::InvalidOperation(
            "guarded source account patch may only assign the source account".into(),
        ));
    };
    match value {
        ImportPreviewPatchValue::Integer(id) if *id > 0 => Ok(*id),
        _ => Err(DbError::InvalidPreviewSourceAccount),
    }
}

async fn validate_preview_source_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    session_db_id: i64,
    user_id: i64,
    row: &PgRow,
    preview: &ImportPreviewRow,
    expected: ImportPreviewExpectedSource,
) -> DbResult<()> {
    let base_standard_row_id: Option<i64> = row.try_get("base_standard_row_id")?;
    let Some(base_standard_row_id) = base_standard_row_id else {
        return Err(DbError::PreviewSourceConflict);
    };
    let feedback = &preview.preview_matching_feedback;
    let kind = TransactionType::from_backend_name(&preview.preview_type).ok();
    let stored_kind: String = row.try_get("transaction_type")?;
    // A physical link alone is not eligibility: later edits or historical rebuilds
    // can leave a linked row whose disposition is no longer ordinary and unmerged.
    if !matches!(kind, Some(TransactionType::Income | TransactionType::Expense))
        || TransactionType::from_backend_name(&stored_kind).ok() != kind
        || preview.dedup_type != "remaining"
        || preview.dedup_source_ids.as_slice() != [base_standard_row_id]
        || row.try_get::<Option<i64>, _>("account_id")?.is_some()
        || row
            .try_get::<Option<i64>, _>("transfer_target_account_id")?
            .is_some()
        || preview.preview_destination_amount_cents != 0
        || row.try_get::<String, _>("operation_kind")? != "insert"
        || row.try_get::<Option<i64>, _>("history_bill_id")?.is_some()
        || row.try_get::<Option<i64>, _>("history_bill_version")?.is_some()
        || row.try_get::<Value, _>("hidden_transfer_payload")? != json!({})
        || ["transfer", "transfer_review", "reconciliation"]
            .into_iter()
            .any(|key| feedback.get(key).is_some())
        || matches!(
            feedback.pointer("/annotation/type").and_then(Value::as_str),
            Some("no_income_expenditure" | "transfer_account_direction")
        )
    {
        return Err(DbError::PreviewSourceConflict);
    }

    // Source restaging and group membership mutations take the same session lock.
    let standard_kind: Option<String> = sqlx::query_scalar(
        r#"
        SELECT r.transaction_type
        FROM import_standard_rows r
        JOIN import_sources src
          ON src.id = r.source_id AND src.session_id = r.session_id AND src.user_id = r.user_id
        WHERE r.id = $1 AND r.session_id = $2 AND r.user_id = $3
          AND src.id = $4 AND src.version = $5
          AND NOT EXISTS (
            SELECT 1 FROM import_decision_groups g
            WHERE g.session_id = r.session_id AND g.user_id = r.user_id
              AND (g.base_preview_row_id = $6 OR EXISTS (
                SELECT 1 FROM import_decision_group_members m
                WHERE m.group_id = g.id AND (m.preview_row_id = $6 OR m.standard_row_id = r.id)
              ))
          )
        "#,
    )
    .bind(base_standard_row_id)
    .bind(session_db_id)
    .bind(user_id)
    .bind(expected.source_id)
    .bind(expected.source_version)
    .bind(preview.id)
    .fetch_optional(&mut **tx)
    .await?;
    if standard_kind
        .as_deref()
        .and_then(|kind| TransactionType::from_backend_name(kind).ok())
        != kind
    {
        return Err(DbError::PreviewSourceConflict);
    }
    Ok(())
}

#[cfg(test)]
mod guarded_source_patch_tests {
    use super::*;

    const SOURCE: ImportPreviewExpectedSource = ImportPreviewExpectedSource {
        source_id: 2,
        source_version: 3,
    };

    #[test]
    fn guarded_source_patch_only_accepts_one_positive_source_account() {
        use ImportPreviewPatchField::{Selected, SourceAccountId};
        use ImportPreviewPatchValue::{Bool, Integer, Null};

        let patch = ImportPreviewPatch::new(1);
        assert_eq!(patch.expected_source, None);
        let patch = patch.with_expected_source(SOURCE);
        for value in [Null, Integer(-1), Bool(true)] {
            assert!(matches!(
                source_account_id_for_guarded_patch(
                    &patch.clone().with_change(SourceAccountId, value),
                    SOURCE,
                ),
                Err(DbError::InvalidPreviewSourceAccount)
            ));
        }
        let valid = patch.with_change(SourceAccountId, Integer(4));
        assert_eq!(
            source_account_id_for_guarded_patch(&valid, SOURCE).unwrap(),
            4
        );
        for invalid in [
            valid.clone().with_change(SourceAccountId, Integer(4)),
            valid.clone().with_change(Selected, Bool(true)),
            valid.clone().with_transfer_decision_cleared(),
            valid.clone().with_learning_decision_cleared(),
            valid.clone().with_llm_decision_cleared(),
        ] {
            assert!(matches!(
                source_account_id_for_guarded_patch(&invalid, SOURCE),
                Err(DbError::InvalidOperation(_))
            ));
        }
        for invalid_source in [
            ImportPreviewExpectedSource {
                source_id: 0,
                ..SOURCE
            },
            ImportPreviewExpectedSource {
                source_version: 0,
                ..SOURCE
            },
        ] {
            assert!(matches!(
                source_account_id_for_guarded_patch(&valid, invalid_source),
                Err(DbError::InvalidOperation(_))
            ));
        }
    }

    #[test]
    fn guarded_update_only_assigns_source_and_projection_columns() {
        use sqlx::Execute;

        let row = preview_row(1);
        let payload = json!({});
        let mut builder = build_preview_row_update_query_for_fields(
            &row,
            payload.to_string(),
            import_preview_signal_projection_from_payload(&payload).unwrap(),
            None,
            PreviewRowUpdateTarget {
                preview_id: 1,
                session_db_id: 2,
                user_id: 3,
                expected_row_version: Some(4),
            },
        );
        let query = builder.build();
        let (assignments, predicate) = query.sql().split_once(" WHERE ").unwrap();
        let fields: Vec<_> = assignments
            .strip_prefix("UPDATE import_preview_rows SET ")
            .unwrap()
            .split(',')
            .map(|assignment| assignment.split_once('=').unwrap().0.trim())
            .collect();
        assert_eq!(
            fields,
            [
                "account_id",
                "preview_payload",
                "signal_parser",
                "signal_platform_duplicate",
                "signal_transfer",
                "signal_history",
                "signal_learning",
                "signal_llm",
                "signal_projection_version",
                "updated_at",
                "version",
            ]
        );
        assert!(predicate.contains("AND session_id = "));
        assert!(predicate.contains("AND user_id = "));
        assert!(predicate.contains("AND version = "));
    }

    #[test]
    fn confirm_cannot_drop_the_guard_from_a_guarded_patch() {
        let patch = ImportPreviewPatch::new(1).with_expected_source(SOURCE);
        assert!(matches!(
            canonical_confirm_patch(&patch),
            Err(DbError::InvalidOperation(_))
        ));
    }
}

#[derive(Debug, Clone, Copy)]
struct PreviewRowUpdateTarget {
    preview_id: i64,
    session_db_id: i64,
    user_id: i64,
    expected_row_version: Option<i64>,
}

fn build_preview_row_update_query(
    preview: &ImportPreviewRow,
    preview_payload: String,
    signal_projection: ImportPreviewSignalProjection,
    amount_cents: i64,
    direction: &str,
    target: PreviewRowUpdateTarget,
) -> QueryBuilder<'static, Postgres> {
    build_preview_row_update_query_for_fields(
        preview,
        preview_payload,
        signal_projection,
        Some((amount_cents, direction)),
        target,
    )
}

fn build_preview_row_update_query_for_fields(
    preview: &ImportPreviewRow,
    preview_payload: String,
    signal_projection: ImportPreviewSignalProjection,
    full_fields: Option<(i64, &str)>,
    target: PreviewRowUpdateTarget,
) -> QueryBuilder<'static, Postgres> {
    let mut query = QueryBuilder::<Postgres>::new("UPDATE import_preview_rows SET ");
    if let Some((amount_cents, direction)) = full_fields {
        query.push("selected = ");
        query.push_bind(preview.preview_selected);
        query.push(", occurred_at = ");
        query.push_bind(normalize_bill_date_text(&preview.preview_date));
        query.push("::timestamptz, amount_cents = ");
        query.push_bind(amount_cents);
        query.push(", direction = ");
        query.push_bind(direction.to_string());
        query.push(", transaction_type = ");
        query.push_bind(preview.preview_type.clone());
        query.push(", ");
    }
    query.push("account_id = ");
    query.push_bind(preview.preview_source_account_id);
    if full_fields.is_some() {
        query.push(", transfer_target_account_id = ");
        query.push_bind(preview.preview_destination_account_id);
        query.push(", category_id = ");
        query.push_bind(preview.category_id);
        query.push(", merchant = ");
        query.push_bind(preview.preview_counterparty.clone());
        query.push(", payment_method = ");
        query.push_bind(preview.preview_payment_method.clone());
        query.push(", description = ");
        query.push_bind(preview.preview_description.clone());
        if preview.preview_type != "转账" && preview.preview_type != "transfer" {
            query.push(", hidden_transfer_payload = '{}'::jsonb");
        }
    }
    query.push(", preview_payload = ");
    query.push_bind(preview_payload);
    query.push("::jsonb");
    push_import_preview_signal_projection_assignments(&mut query, signal_projection);
    query.push(
        r#",
            updated_at = now(),
            version = version + 1
        "#,
    );
    query.push(" WHERE id = ");
    query.push_bind(target.preview_id);
    query.push(" AND session_id = ");
    query.push_bind(target.session_db_id);
    query.push(" AND user_id = ");
    query.push_bind(target.user_id);
    if let Some(expected_row_version) = target.expected_row_version {
        query.push(" AND version = ");
        query.push_bind(expected_row_version);
    }
    query
}

fn set_feedback_review_status(mut feedback: Value, key: &str, status: &str) -> Value {
    if !feedback.is_object() {
        feedback = json!({});
    }
    let object = feedback.as_object_mut().expect("feedback object");
    let mut child = object.get(key).cloned().unwrap_or_else(|| json!({}));
    if !child.is_object() {
        child = json!({});
    }
    child
        .as_object_mut()
        .expect("child object")
        .insert("review_status".to_string(), json!(status));
    object.insert(key.to_string(), child);
    feedback
}

fn clear_feedback_key(feedback: &mut Value, key: &str) {
    if let Some(object) = feedback.as_object_mut() {
        object.remove(key);
    }
}

fn payload_set(payload: &mut Value, key: &str, value: Value) {
    if !payload.is_object() {
        *payload = json!({});
    }
    payload
        .as_object_mut()
        .expect("payload object")
        .insert(key.to_string(), value);
}

fn payload_text(payload: &Value, key: &str) -> Option<String> {
    payload.get(key).and_then(value_string)
}

fn payload_i64(payload: &Value, key: &str) -> Option<i64> {
    payload.get(key).and_then(Value::as_i64)
}

fn payload_f64(payload: &Value, key: &str) -> Option<f64> {
    payload.get(key).and_then(Value::as_f64)
}

fn payload_bool(payload: &Value, key: &str) -> bool {
    payload.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn payload_array_strings(payload: &Value, key: &str) -> Vec<String> {
    payload
        .get(key)
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(value_string).collect())
        .unwrap_or_default()
}

fn value_string(value: &Value) -> Option<String> {
    value.as_str().map(str::to_string)
}

fn format_pg_time(value: DateTime<Utc>) -> String {
    value.naive_utc().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn truncate_text_bytes(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let mut end = max_bytes;
    while !value.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    value[..end].to_string()
}

fn is_transfer_type(bill_type: &str) -> bool {
    matches!(
        bill_type.trim().to_ascii_lowercase().as_str(),
        "转账" | "transfer" | "4"
    )
}

fn is_investment_type(bill_type: &str) -> bool {
    matches!(
        bill_type.trim().to_ascii_lowercase().as_str(),
        "投资" | "investment" | "5"
    )
}

fn parse_positive_i64(value: &str) -> Option<i64> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    value.parse::<i64>().ok().filter(|value| *value > 0)
}

fn first_non_empty(values: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    values
        .into_iter()
        .map(|value| value.as_ref().trim().to_string())
        .find(|value| !value.is_empty())
        .unwrap_or_default()
}
