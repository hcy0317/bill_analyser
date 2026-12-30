fn confirm_transaction_type(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "income" | "收入" | "2" => "income",
        "transfer" | "转账" | "4" => "transfer",
        "investment" | "投资" | "5" => "investment",
        _ => "expense",
    }
    .to_string()
}


async fn apply_confirm_balance_delta_difference(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    old_deltas: &[(i64, i64)],
    new_deltas: &[(i64, i64)],
) -> DbResult<()> {
    let mut combined = BTreeMap::<i64, i128>::new();
    for (account_id, delta) in old_deltas {
        *combined.entry(*account_id).or_default() -= i128::from(*delta);
    }
    for (account_id, delta) in new_deltas {
        *combined.entry(*account_id).or_default() += i128::from(*delta);
    }
    for (account_id, delta) in combined {
        if delta == 0 {
            continue;
        }
        let delta = i64::try_from(delta).map_err(|_| {
            DbError::InvalidOperation("History balance adjustment exceeds integer cents".to_string())
        })?;
        let changed = sqlx::query(
            r#"
            UPDATE accounts
            SET balance_cents = balance_cents + $3,
                updated_at = now(),
                version = version + 1
            WHERE user_id = $1 AND id = $2 AND is_active = true
            "#,
        )
        .bind(user_id)
        .bind(account_id)
        .bind(delta)
        .execute(&mut **tx)
        .await?
        .rows_affected();
        if changed != 1 {
            return Err(DbError::InvalidOperation(format!(
                "history account CAS mismatch: {account_id}"
            )));
        }
    }
    Ok(())
}

async fn persist_confirm_receipt(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    session_db_id: i64,
    user_id: i64,
    receipt: &StoredConfirmReceipt,
    confirmed_count: usize,
) -> DbResult<()> {
    let receipt_json = serde_json::to_value(receipt).map_err(|error| {
        DbError::InvalidOperation(format!("failed to serialize confirm receipt: {error}"))
    })?;
    let changed = sqlx::query(
        r#"
        UPDATE import_sessions
        SET status = 'confirmed',
            total_confirmed = $4,
            metadata = jsonb_set(metadata, '{confirm_receipt}', $5::jsonb, true),
            updated_at = now(),
            version = version + 1
        WHERE id = $1 AND user_id = $2 AND version = $3 AND status <> 'confirmed'
        "#,
    )
    .bind(session_db_id)
    .bind(user_id)
    .bind(receipt.request_session_version)
    .bind(i64::try_from(confirmed_count).unwrap_or(i64::MAX))
    .bind(receipt_json.to_string())
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(DbError::InvalidOperation(
            "import session confirm CAS mismatch".to_string(),
        ));
    }
    insert_confirm_receipt_projection(tx, session_db_id, user_id, receipt, None).await
}

async fn insert_confirm_receipt_projection(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    session_db_id: i64,
    user_id: i64,
    receipt: &StoredConfirmReceipt,
    created_at: Option<DateTime<Utc>>,
) -> DbResult<()> {
    sqlx::query(
        r#"
        INSERT INTO import_confirm_receipts (
            session_id,
            user_id,
            receipt_schema_version,
            command_fingerprint,
            request_session_version,
            response_schema_version,
            http_status,
            success_envelope,
            created_at
        )
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, COALESCE($9, now()))
        "#,
    )
    .bind(session_db_id)
    .bind(user_id)
    .bind(receipt.receipt_schema_version)
    .bind(&receipt.command_fingerprint)
    .bind(receipt.request_session_version)
    .bind(receipt.response_schema_version)
    .bind(receipt.http_status)
    .bind(&receipt.success_envelope)
    .bind(created_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn load_selected_preview_rows_for_confirm(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    session_db_id: i64,
    user_id: i64,
) -> DbResult<Vec<ImportPreviewRow>> {
    let rows = sqlx::query(
        r#"
        SELECT p.*, s.session_key
        FROM import_preview_rows p
        JOIN import_sessions s ON s.id = p.session_id
        WHERE p.session_id = $1 AND p.user_id = $2 AND p.selected = true
        ORDER BY p.occurred_at ASC, p.id ASC
        FOR UPDATE OF p
        "#,
    )
    .bind(session_db_id)
    .bind(user_id)
    .fetch_all(&mut **tx)
    .await?;
    rows.iter().map(preview_from_pg_row).collect()
}

fn effective_confirm_destination_amount_cents(
    transaction_type: &str,
    amount_cents: i64,
    preview_destination_amount_cents: i64,
    same_verified_currency: Option<bool>,
) -> DbResult<i64> {
    let canonical_type = confirm_transaction_type(transaction_type);
    if !matches!(canonical_type.as_str(), "transfer" | "investment") {
        return Ok(0);
    }
    if preview_destination_amount_cents == 0 && amount_cents > 0 {
        if same_verified_currency == Some(false) {
            return Err(DbError::InvalidOperation(
                "cross-currency transfer or investment requires explicit positive destination_amount_cents".to_string(),
            ));
        }
        Ok(amount_cents)
    } else {
        Ok(preview_destination_amount_cents)
    }
}

fn bill_create_fields_from_preview(preview: &ImportPreviewRow) -> DbResult<BillRecord> {
    let mut fields = Map::new();
    fields.insert("date".to_string(), json!(preview.preview_date));
    fields.insert("type".to_string(), json!(preview.preview_type));
    fields.insert(
        "amount_cents".to_string(),
        json!(preview.preview_amount_cents),
    );
    let amount_cents = preview.preview_amount_cents.checked_abs().ok_or_else(|| {
        DbError::InvalidOperation("invalid preview amount_cents".to_string())
    })?;
    let raw_destination_amount_cents = preview
        .preview_destination_amount_cents
        .checked_abs()
        .ok_or_else(|| {
            DbError::InvalidOperation("invalid preview destination_amount_cents".to_string())
        })?;
    let canonical_type = confirm_transaction_type(preview.preview_type.as_str());
    if !matches!(canonical_type.as_str(), "transfer" | "investment") {
        fields.insert("destination_amount_cents".to_string(), json!(0));
    } else if raw_destination_amount_cents > 0 || amount_cents == 0 {
        fields.insert(
            "destination_amount_cents".to_string(),
            json!(raw_destination_amount_cents),
        );
    }
    fields.insert(
        "counterparty".to_string(),
        json!(preview.preview_counterparty),
    );
    fields.insert(
        "description".to_string(),
        json!(preview.preview_description),
    );
    fields.insert(
        "payment_method".to_string(),
        json!(preview.preview_payment_method),
    );
    if let Some(value) = preview.category_id {
        fields.insert("category_id".to_string(), json!(value));
    }
    if let Some(value) = preview.preview_source_account_id {
        fields.insert("source_account_id".to_string(), json!(value));
    }
    if let Some(value) = preview.preview_destination_account_id {
        fields.insert("destination_account_id".to_string(), json!(value));
    }
    if confirm_transaction_type(preview.preview_type.as_str()) == "transfer" {
        let sources = preview.preview_matching_feedback
            .pointer("/transfer/source_chain")
            .and_then(Value::as_array)
            .filter(|sources| sources.iter().all(Value::is_object))
            .cloned().unwrap_or_default();
        fields.insert("transfer_source_evidence".to_string(), json!({
            "schema_version":1,
            "source_state":if sources.is_empty() {"unknown"} else {"captured"},
            "sources":sources
        }));
    }
    Ok(fields)
}
