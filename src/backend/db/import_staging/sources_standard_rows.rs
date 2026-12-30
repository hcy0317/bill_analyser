#[tracing::instrument(level = "debug", skip_all)]
pub fn get_import_sources_by_session(
    pool: &PostgresPool,
    session_id: &str,
    user_id: UserId,
) -> DbResult<Vec<ImportSourceRow>> {
    block_on_db(async move {
        let session_db_id = session_db_id(pool, session_id, user_id).await?;
        let rows = sqlx::query(
            r#"
            SELECT src.id, s.session_key, src.user_id, src.source_index, src.original_file_name,
                   src.parser_id, src.parser_name, src.parser_signal,
                   src.parser_confidence::double precision AS parser_confidence,
                   src.feature_signature, src.metadata, src.created_at, src.updated_at
            FROM import_sources src
            JOIN import_sessions s ON s.id = src.session_id
            WHERE src.session_id = $1 AND src.user_id = $2
            ORDER BY src.source_index ASC, src.id ASC
            "#,
        )
        .bind(session_db_id)
        .bind(user_id_i64(user_id)?)
        .fetch_all(pool)
        .await?;
        rows.iter().map(import_source_from_pg_row).collect()
    })
}

pub(crate) mod preview_source_directory {
    pub use super::preview_source_summary::ImportPreviewSourceSummary;
    use super::{block_on_db, user_id_i64};
    use crate::{DbResult, PostgresPool};
    use bill_analyser_core::UserId;
    use sqlx::Row;

    /// Reads the staged source directory and its physical preview links in one snapshot.
    /// Returns None for a missing or foreign session, and an empty list for an owned
    /// session with no sources. The result does not imply that any preview is writable.
    #[tracing::instrument(level = "debug", skip_all)]
    pub fn get_import_preview_sources_by_session(
        pool: &PostgresPool,
        session_id: &str,
        user_id: UserId,
    ) -> DbResult<Option<Vec<ImportPreviewSourceSummary>>> {
        block_on_db(async move {
            let rows = sqlx::query(
                r#"
                SELECT src.id AS source_id, src.source_index::bigint AS source_index,
                       src.version AS source_version, src.original_file_name, src.parser_id,
                       COUNT(p.id) AS linked_preview_count
                FROM import_sessions s
                LEFT JOIN import_sources src
                  ON src.session_id = s.id AND src.user_id = s.user_id
                LEFT JOIN import_standard_rows r
                  ON r.source_id = src.id AND r.session_id = s.id AND r.user_id = s.user_id
                LEFT JOIN import_preview_rows p
                  ON p.base_standard_row_id = r.id AND p.session_id = s.id AND p.user_id = s.user_id
                WHERE s.session_key = $1 AND s.user_id = $2
                GROUP BY src.id
                ORDER BY src.source_index ASC, src.id ASC
                "#,
            )
            .bind(session_id)
            .bind(user_id_i64(user_id)?)
            .fetch_all(pool)
            .await?;

            if rows.is_empty() {
                return Ok(None);
            }
            let mut sources = Vec::with_capacity(rows.len());
            for row in rows {
                // The outer join leaves one null source row for an owned empty session.
                let Some(source_id) = row.try_get::<Option<i64>, _>("source_id")? else {
                    continue;
                };
                let original_file_name: Option<&str> = row.try_get("original_file_name")?;
                sources.push(ImportPreviewSourceSummary {
                    source_id,
                    source_index: row.try_get("source_index")?,
                    source_version: row.try_get("source_version")?,
                    filename: preview_source_filename(original_file_name.unwrap_or_default())
                        .to_owned(),
                    parser_id: row.try_get("parser_id")?,
                    linked_preview_count: row.try_get("linked_preview_count")?,
                });
            }
            Ok(Some(sources))
        })
    }

    fn preview_source_filename(name: &str) -> &str {
        // Multipart names may contain paths from either OS, independent of the server OS.
        let name = match name.as_bytes() {
            [drive, b':', ..] if drive.is_ascii_alphabetic() => &name[2..],
            _ => name,
        };
        match name.rsplit(['/', '\\']).next().unwrap_or_default() {
            "." | ".." => "",
            filename => filename,
        }
    }

    #[cfg(test)]
    #[test]
    fn preview_source_filename_returns_only_a_filename() {
        for (name, expected) in [
            ("账单.csv", "账单.csv"),
            ("/somewhere/账单.csv", "账单.csv"),
            (r"C:\somewhere\账单.csv", "账单.csv"),
            (r"C:账单.csv", "账单.csv"),
            (r"\\server\share\账单.csv", "账单.csv"),
            ("/somewhere/", ""),
            ("/somewhere/..", ""),
            ("", ""),
        ] {
            assert_eq!(preview_source_filename(name), expected);
        }
    }
}

#[tracing::instrument(level = "debug", skip_all)]
pub fn get_import_standard_rows_by_session(
    pool: &PostgresPool,
    session_id: &str,
    user_id: UserId,
) -> DbResult<Vec<ImportStandardRow>> {
    block_on_db(async move {
        let session_db_id = session_db_id(pool, session_id, user_id).await?;
        let rows = sqlx::query(
            r#"
            SELECT r.*, s.session_key, src.source_index, src.parser_id
            FROM import_standard_rows r
            JOIN import_sessions s ON s.id = r.session_id
            JOIN import_sources src ON src.id = r.source_id
                AND src.session_id = r.session_id AND src.user_id = r.user_id
            WHERE r.session_id = $1 AND r.user_id = $2
            ORDER BY src.source_index ASC, r.source_row_index ASC, r.id ASC
            "#,
        )
        .bind(session_db_id)
        .bind(user_id_i64(user_id)?)
        .fetch_all(pool)
        .await?;
        rows.iter().map(import_standard_row_from_pg_row).collect()
    })
}

struct StagedImportSource {
    id: i64,
    version: i64,
}

fn standard_row_batch_values_from_standard_row_drafts(
    parser_drafts: &[ImportParserTemplateDraft],
    standard_row_drafts: &[ImportStandardRowDraft],
    sources: &BTreeMap<i64, StagedImportSource>,
) -> DbResult<Vec<StandardRowBatchValue>> {
    standard_row_drafts
        .iter()
        .enumerate()
        .map(|(index, draft)| {
            let indexed_source = sources.get(&draft.source_index);
            let source = indexed_source
                .or_else(|| sources.values().next())
                .ok_or_else(|| DbError::InvalidOperation("import source missing".to_string()))?;
            let parser_draft = parser_drafts.get(index);
            // The compatibility source fallback is not evidence of the row's origin.
            let observed_source_version = indexed_source.map(|source| source.version);
            Ok(standard_row_batch_value_from_standard_row(
                source.id,
                draft,
                parser_draft,
                observed_source_version,
            ))
        })
        .collect()
}

struct StandardRowBatchValue {
    source_id: i64,
    source_row_index: i64,
    occurred_at: String,
    amount_cents: i64,
    direction: String,
    transaction_type: String,
    merchant: String,
    payment_method: String,
    description: String,
    parser_payload: String,
    standard_payload: String,
}

fn standard_row_batch_value_from_standard_row(
    source_id: i64,
    draft: &ImportStandardRowDraft,
    parser_draft: Option<&ImportParserTemplateDraft>,
    observed_source_version: Option<i64>,
) -> StandardRowBatchValue {
    StandardRowBatchValue {
        source_id,
        source_row_index: draft.source_row_index,
        occurred_at: normalize_bill_date_text(&draft.occurred_at),
        amount_cents: draft.amount_cents,
        direction: draft.direction.clone(),
        transaction_type: draft.transaction_type.clone(),
        merchant: draft.merchant.clone(),
        payment_method: draft.payment_method.clone(),
        description: draft.description.clone(),
        parser_payload: parser_payload_from_standard_row(
            draft,
            parser_draft,
            observed_source_version,
        )
        .to_string(),
        standard_payload: draft.standard_payload.to_string(),
    }
}

fn standard_row_batch_value_from_parser_template(
    source_id: i64,
    source_row_index: i64,
    draft: &ImportParserTemplateDraft,
) -> StandardRowBatchValue {
    let row = ImportStandardRowDraft {
        source_index: 0,
        source_row_index,
        occurred_at: draft.parser_date.clone(),
        amount_cents: draft.parser_amount_cents.checked_abs().unwrap_or(0),
        direction: if draft.parser_type == "收入" || draft.parser_type == "income" {
            "income".to_string()
        } else {
            "expense".to_string()
        },
        transaction_type: draft.parser_type.clone(),
        merchant: draft.parser_counterparty.clone(),
        payment_method: draft.parser_payment_method.clone(),
        description: draft.parser_description.clone(),
        parser_payload: parser_payload_from_parser_template(draft),
        standard_payload: json!({
            "parser_original_type": draft.parser_original_type,
            "parser_original_category": draft.parser_original_category,
            "parser_account_id": draft.parser_account_id,
        }),
    };
    standard_row_batch_value_from_standard_row(source_id, &row, Some(draft), None)
}

fn build_standard_rows_insert_query<'a>(
    session_db_id: i64,
    user_id: i64,
    rows: &'a [StandardRowBatchValue],
) -> QueryBuilder<'a, Postgres> {
    let mut query = QueryBuilder::<Postgres>::new(
        r#"
        INSERT INTO import_standard_rows (
            session_id, source_id, user_id, source_row_index, occurred_at,
            amount_cents, direction, transaction_type, merchant, payment_method,
            description, parser_payload, standard_payload, created_at, updated_at
        )
        "#,
    );
    query.push_values(rows, |mut row, value| {
        row.push_bind(session_db_id)
            .push_bind(value.source_id)
            .push_bind(user_id)
            .push_bind(value.source_row_index)
            .push_bind(&value.occurred_at)
            .push_unseparated("::timestamptz")
            .push_bind(value.amount_cents)
            .push_bind(&value.direction)
            .push_bind(&value.transaction_type)
            .push_bind(&value.merchant)
            .push_bind(&value.payment_method)
            .push_bind(&value.description)
            .push_bind(&value.parser_payload)
            .push_unseparated("::jsonb")
            .push_bind(&value.standard_payload)
            .push_unseparated("::jsonb")
            .push("now()")
            .push("now()");
    });
    query.push(
        r#"
        ON CONFLICT (source_id, source_row_index) DO UPDATE SET
            occurred_at = excluded.occurred_at,
            amount_cents = excluded.amount_cents,
            direction = excluded.direction,
            transaction_type = excluded.transaction_type,
            merchant = excluded.merchant,
            payment_method = excluded.payment_method,
            description = excluded.description,
            parser_payload = excluded.parser_payload,
            standard_payload = excluded.standard_payload,
            updated_at = now(),
            version = import_standard_rows.version + 1
        "#,
    );
    query
}

fn parser_payload_from_standard_row(
    draft: &ImportStandardRowDraft,
    parser_draft: Option<&ImportParserTemplateDraft>,
    observed_source_version: Option<i64>,
) -> Value {
    let mut payload = if let Some(parser_draft) = parser_draft {
        parser_payload_from_parser_template(parser_draft)
    } else {
        json!({
            "parser_date": draft.occurred_at,
            "parser_amount": draft.amount_cents as f64 / 100.0,
            "parser_type": draft.transaction_type,
            "parser_description": draft.description,
            "parser_id": draft.parser_payload.get("parser_id").and_then(Value::as_str).unwrap_or("auto"),
            "parser_tags": draft.parser_payload.get("parser_tags").cloned().unwrap_or_else(|| json!([])),
            "parser_counterparty": draft.merchant,
            "parser_payment_method": draft.payment_method,
            "parser_original_type": draft.parser_payload.get("original_type").and_then(Value::as_str).unwrap_or(""),
            "parser_original_category": draft.parser_payload.get("original_category").and_then(Value::as_str).unwrap_or(""),
            "parser_account_id": draft.parser_payload.get("source_account_id").and_then(Value::as_str).unwrap_or(""),
            "parser_is_processed": false
        })
    };
    // This is server-generated parse provenance for the row, not mutable source metadata
    // or evidence supplied through the JSON import route.
    let source = &draft.parser_payload;
    let decision = &source["parser_decision"];
    if let Some(parser_id) = source["parser_id"].as_str().filter(|id| {
        !id.is_empty()
            && decision["status"].as_str() == Some("matched")
            && decision["selected_parser_id"].as_str() == Some(*id)
    }) {
        if let Some(version) = observed_source_version.filter(|_| {
            payload["parser_id"].as_str() == Some(parser_id)
                && bill_analyser_parsers::find_dedicated_parser_info(parser_id).is_some()
        }) {
            payload[OBSERVED_DEDICATED_PARSER_ID] = Value::String(parser_id.to_owned());
            payload[OBSERVED_DEDICATED_SOURCE_VERSION] = json!(version);
            if let Some(status) = source["status"]
                .as_str()
                .filter(|status| !status.trim().is_empty())
            {
                payload[OBSERVED_NATIVE_STATUS] = Value::String(status.to_owned());
            }
            if let Some(observation) =
                normalized_native_product_remark(&source["native_product_remark"])
            {
                payload[OBSERVED_NATIVE_PRODUCT_REMARK] = json!(observation);
            }
        }
        if parser_id == "alipay" {
            payload[OBSERVED_ALIPAY_STATEMENT] = Value::Bool(true);
        }
        if source[OBSERVED_DATE_ONLY].as_bool() == Some(true) {
            payload[OBSERVED_DATE_ONLY] = Value::Bool(true);
        }
    }
    payload
}

fn parser_payload_from_parser_template(draft: &ImportParserTemplateDraft) -> Value {
    let parser_tags = resolve_parser_tags(
        draft.parser_tags.as_ref(),
        &draft.parser_id,
        &draft.parser_payment_method,
        "",
    );
    // Preserve the legacy numeric yuan payload, including decimal-to-f64 rounding.
    let parser_amount_yuan = Money::from_cents(draft.parser_amount_cents)
        .to_yuan_string()
        .parse::<f64>()
        .unwrap_or_default();
    json!({
        "parser_date": draft.parser_date,
        "parser_amount": parser_amount_yuan,
        "parser_type": draft.parser_type,
        "parser_description": draft.parser_description,
        "parser_id": draft.parser_id,
        "parser_tags": parser_tags,
        "parser_counterparty": draft.parser_counterparty,
        "parser_payment_method": draft.parser_payment_method,
        "parser_original_type": draft.parser_original_type,
        "parser_original_category": draft.parser_original_category,
        "parser_account_id": draft.parser_account_id,
        "parser_is_processed": false
    })
}

fn finite_float_text(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
}

fn standard_bill_parser_tags_value(bill: &StandardBill) -> Option<Value> {
    if bill.parser_tags.is_empty() {
        None
    } else {
        serde_json::to_value(&bill.parser_tags).ok()
    }
}

fn dedup_bill_parser_tags_value(bill: &DedupBill) -> Option<Value> {
    let mut tags = bill.parser_tags.clone();
    if !bill.destination_parser_id.trim().is_empty() {
        tags.push(format!("parser:{}", bill.destination_parser_id.trim()));
    }
    if tags.is_empty() {
        None
    } else {
        serde_json::to_value(tags).ok()
    }
}

fn parser_template_type(transaction_type: &str, amount: Money) -> String {
    let transaction_type = transaction_type.trim();
    if !transaction_type.is_empty() {
        return transaction_type.to_string();
    }

    if amount.is_positive() {
        "收入".to_string()
    } else if amount.is_negative() {
        "支出".to_string()
    } else {
        "其他".to_string()
    }
}

fn preview_destination_amount_cents_for_bill(bill: &DedupBill, amount_cents: i64) -> i64 {
    if is_investment_type(&bill.transaction_type) || is_transfer_type(&bill.transaction_type) {
        amount_cents.abs()
    } else {
        0
    }
}
