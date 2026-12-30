// Explicit reviews share one current sample per transaction, not one vote per import copy.
// Unknown/legacy samples remain auditable but never acquire provenance implicitly.
pub(crate) async fn lock_trusted_learning_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
) -> DbResult<()> {
    // Serialize the per-user evidence aggregate, including revoke/count/outbox writes.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('trusted-learning',$1))")
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

fn preview_learning_source_key(row: &ImportPreviewRow) -> String {
    json!([
        normalize_bill_date_text(&row.preview_date),
        row.preview_amount_cents,
        row.preview_counterparty.trim().to_lowercase(),
        row.preview_description.trim().to_lowercase()
    ])
    .to_string()
}

fn preview_learning_target(row: &ImportPreviewRow) -> Value {
    json!({"type":row.preview_type,"category_id":row.category_id,
        "source_account_id":row.preview_source_account_id,"destination_account_id":row.preview_destination_account_id})
}

fn preview_learning_snapshot(row: &ImportPreviewRow) -> Value {
    json!([
        preview_learning_source_key(row),
        preview_learning_target(row),
        row.preview_payment_method,
        row.preview_destination_amount_cents
    ])
}

async fn record_trusted_preview_evidence_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    before: &ImportPreviewRow,
    after: &ImportPreviewRow,
    producer: &str,
    decision: &str,
) -> DbResult<()> {
    let user_id = after.user_id;
    lock_trusted_learning_on_tx(tx, user_id).await?;
    let source_key = preview_learning_source_key(before);
    let mut outcome = after.clone();
    if producer == "manual_edit" {
        // Correcting one identity does not endorse other prefilled identities.
        if before.category_id == after.category_id {
            outcome.category_id = None;
        }
        if before.preview_source_account_id == after.preview_source_account_id {
            outcome.preview_source_account_id = None;
        }
        if before.preview_destination_account_id == after.preview_destination_account_id {
            outcome.preview_destination_account_id = None;
        }
    }
    if decision == "reject" && producer == "preview_review" {
        if let Some(suggestion) = before.preview_matching_feedback.get("llm") {
            outcome.category_id = suggestion
                .get("requested_category_id")
                .or_else(|| suggestion.get("suggested_category_id"))
                .and_then(Value::as_i64);
            outcome.preview_source_account_id = suggestion
                .get("resolved_source_account_id")
                .and_then(Value::as_i64);
            outcome.preview_destination_account_id = suggestion
                .get("resolved_destination_account_id")
                .and_then(Value::as_i64);
            if let Some(kind) = suggestion
                .get("suggested_type")
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
            {
                outcome.preview_type = preview_category_type_code(kind)
                    .and_then(preview_type_label_from_code)
                    .unwrap_or(kind)
                    .to_string();
            }
        }
    }
    let match_features = bill_analyser_core::build_composite_match_features(
        &before.preview_parser_id,
        &before.preview_counterparty,
        &before.preview_description,
        &before.preview_payment_method,
    )
    .unwrap_or_default();
    let match_value = bill_analyser_core::composite_hash_from_features(&match_features);
    let features = json!(match_features);
    let key = (producer == "learning_review")
        .then(|| before.preview_matching_feedback.get("learning"))
        .flatten()
        .and_then(|v| v.get("recommendation_key"))
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            bill_analyser_core::build_import_learning_recommendation_key(
                &bill_analyser_core::ImportLearningRecommendationKeyInput {
                    user_id,
                    recommended_type: outcome.preview_type.clone(),
                    recommended_category_id: outcome.category_id,
                    recommended_source_account_id: outcome.preview_source_account_id,
                    recommended_destination_account_id: outcome.preview_destination_account_id,
                    transaction_type_scope: before.preview_type.clone(),
                    parser_bucket: before.preview_parser_id.clone(),
                    counterparty_bucket: before.preview_counterparty.clone(),
                    payment_bucket: before.preview_payment_method.clone(),
                    description_bucket: before.preview_description.clone(),
                    amount_bucket: Some(
                        bill_analyser_core::import_learning::amount_cents_bucket(Some(&json!(
                            before.preview_amount_cents
                        )))
                        .into(),
                    ),
                    transfer_protected: preview_has_authorized_transfer_feedback(before),
                    ..Default::default()
                },
            )
        });
    let previous_key: Option<String> = sqlx::query_scalar("SELECT source_payload->>'recommendation_key' FROM import_learning_samples WHERE user_id=$1 AND sample_key=$2")
        .bind(user_id).bind(&source_key).fetch_optional(&mut **tx).await?.flatten();
    let source = json!({"producer":producer,"actor":"user","action":decision,"evidence_state":"active",
        "session_id":after.session_id,"preview_id":after.id,"row_version":after.version,
        "recommendation_key":key,"source_key":source_key});
    let id: i64 = sqlx::query_scalar("INSERT INTO import_learning_samples(user_id,preview_row_id,sample_key,normalized_features,target_payload,source_payload) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(user_id,sample_key) DO UPDATE SET preview_row_id=excluded.preview_row_id,normalized_features=excluded.normalized_features,target_payload=excluded.target_payload,source_payload=excluded.source_payload,updated_at=now(),version=import_learning_samples.version+1 RETURNING id")
        .bind(user_id).bind(after.id).bind(&source_key).bind(&features).bind(preview_learning_target(&outcome)).bind(source).fetch_one(&mut **tx).await?;
    let metadata = json!({"evidence_managed":true,"match_type":"composite","match_features":features,
        "parser_id":before.preview_parser_id,"composite_hash":match_value,"match_value":match_value,
        "learned_type":outcome.preview_type,"learned_category_id":outcome.category_id,
        "learned_source_account_id":outcome.preview_source_account_id,"learned_destination_account_id":outcome.preview_destination_account_id});
    sqlx::query("INSERT INTO import_learning_lifecycle(user_id,recommendation_key,recommendation_type,metadata) VALUES($1,$2,'import_preview',$3) ON CONFLICT(user_id,recommendation_key) DO UPDATE SET metadata=(CASE WHEN $4 = 'reject' THEN import_learning_lifecycle.metadata ELSE import_learning_lifecycle.metadata || excluded.metadata END) || CASE WHEN NOT (import_learning_lifecycle.metadata ? 'evidence_managed') AND import_learning_lifecycle.auto_apply_enabled AND import_learning_lifecycle.status IN ('green','auto_applied','accepted') THEN '{\"existing_auto_apply_policy\":true}'::jsonb ELSE '{}'::jsonb END")
        .bind(user_id).bind(&key).bind(metadata).bind(decision).execute(&mut **tx).await?;
    if decision == "accept" {
        sqlx::query("INSERT INTO import_learning_features(user_id,sample_id,feature_key,feature_hash,feature_payload) VALUES($1,$2,'sample',$3,$4) ON CONFLICT(user_id,sample_id,feature_key) DO UPDATE SET feature_payload=excluded.feature_payload,updated_at=now(),version=import_learning_features.version+1")
            .bind(user_id).bind(id).bind(&source_key).bind(features).execute(&mut **tx).await?;
    }
    enqueue_learning_sample_reconcile_on_tx(tx, user_id, &[id]).await?;
    refresh_trusted_learning_counts_on_tx(tx, user_id, &key).await?;
    if let Some(previous_key) = previous_key.filter(|v| *v != key) {
        refresh_trusted_learning_counts_on_tx(tx, user_id, &previous_key).await?;
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportLearningPromoteSummary {
    pub saved_samples: i64,
    pub rules_total: i64,
    pub created: i64,
    pub updated: i64,
}

/// 将用户在导入预览中确认选中的行提升为长期学习样本、规则与 Weaviate outbox 同步任务。
pub async fn promote_import_preview_rows_to_learning(
    pool: &PostgresPool,
    user_id: i64,
    session_id: &str,
    preview_ids: &[i64],
) -> DbResult<ImportLearningPromoteSummary> {
    if preview_ids.is_empty() {
        return Ok(ImportLearningPromoteSummary::default());
    }
    let mut tx = pool.begin().await?;
    lock_trusted_learning_on_tx(&mut tx, user_id).await?;
    let rows = sqlx::query(
        r#"
        SELECT p.*, s.session_key
        FROM import_preview_rows p
        JOIN import_sessions s ON s.id = p.session_id
        WHERE p.user_id = $1 AND s.session_key = $2 AND p.id = ANY($3)
        ORDER BY p.id ASC
        "#,
    )
    .bind(user_id)
    .bind(session_id)
    .bind(preview_ids)
    .fetch_all(&mut *tx)
    .await?;

    let mut summary = ImportLearningPromoteSummary::default();
    let mut touched_keys = BTreeSet::new();
    for pg_row in rows {
        let preview = preview_from_pg_row(&pg_row)?;
        if preview.category_id.is_none()
            && preview.preview_source_account_id.is_none()
            && preview.preview_destination_account_id.is_none()
        {
            continue;
        }
        let (match_type, match_value, composite_hash, match_features) =
            if let Some(features) = bill_analyser_core::build_composite_match_features(
                &preview.preview_parser_id,
                &preview.preview_counterparty,
                &preview.preview_description,
                &preview.preview_payment_method,
            ) {
                let hash = bill_analyser_core::composite_hash_from_features(&features);
                ("composite", hash.clone(), hash, features)
            } else {
                let cp = bill_analyser_core::normalize_import_learning_text(Some(&Value::String(
                    preview.preview_counterparty.clone(),
                )));
                let desc = bill_analyser_core::normalize_import_learning_text(Some(&Value::String(
                    preview.preview_description.clone(),
                )));
                if !cp.is_empty() {
                    let mut features = std::collections::BTreeMap::new();
                    features.insert("counterparty".to_string(), cp.clone());
                    ("counterparty", cp, String::new(), features)
                } else if !desc.is_empty() {
                    let mut features = std::collections::BTreeMap::new();
                    features.insert("description".to_string(), desc.clone());
                    ("keyword", desc, String::new(), features)
                } else {
                    continue;
                }
            };
        let key = reusable_learning_key_for_promote(&preview)
            .unwrap_or_else(|| {
                bill_analyser_core::build_import_learning_recommendation_key(
                    &bill_analyser_core::ImportLearningRecommendationKeyInput {
                        user_id,
                        recommended_type: preview.preview_type.clone(),
                        recommended_category_id: preview.category_id,
                        recommended_source_account_id: preview.preview_source_account_id,
                        recommended_destination_account_id: preview.preview_destination_account_id,
                        transaction_type_scope: preview.preview_type.clone(),
                        parser_bucket: preview.preview_parser_id.clone(),
                        counterparty_bucket: preview.preview_counterparty.clone(),
                        payment_bucket: preview.preview_payment_method.clone(),
                        description_bucket: preview.preview_description.clone(),
                        amount_bucket: Some(
                            bill_analyser_core::import_learning::amount_cents_bucket(Some(&json!(
                                preview.preview_amount_cents
                            )))
                            .into(),
                        ),
                        transfer_protected: preview_has_authorized_transfer_feedback(&preview),
                        ..Default::default()
                    },
                )
            });
        let existed: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM import_learning_lifecycle WHERE user_id = $1 AND recommendation_key = $2)",
        )
        .bind(user_id)
        .bind(&key)
        .fetch_one(&mut *tx)
        .await?;
        let source_key = preview_learning_source_key(&preview);
        let previous_key: Option<String> = sqlx::query_scalar(
            "SELECT source_payload->>'recommendation_key' FROM import_learning_samples WHERE user_id=$1 AND sample_key=$2",
        )
        .bind(user_id)
        .bind(&source_key)
        .fetch_optional(&mut *tx)
        .await?
        .flatten();
        let features = json!(match_features);
        let source = json!({
            "producer": "learning_review",
            "actor": "user",
            "action": "accept",
            "evidence_state": "active",
            "session_id": preview.session_id,
            "preview_id": preview.id,
            "row_version": preview.version,
            "recommendation_key": key,
            "source_key": source_key
        });
        let sample_id: i64 = sqlx::query_scalar(
            "INSERT INTO import_learning_samples(user_id,preview_row_id,sample_key,normalized_features,target_payload,source_payload) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(user_id,sample_key) DO UPDATE SET preview_row_id=excluded.preview_row_id,normalized_features=excluded.normalized_features,target_payload=excluded.target_payload,source_payload=excluded.source_payload,updated_at=now(),version=import_learning_samples.version+1 RETURNING id",
        )
        .bind(user_id)
        .bind(preview.id)
        .bind(&source_key)
        .bind(&features)
        .bind(preview_learning_target(&preview))
        .bind(source)
        .fetch_one(&mut *tx)
        .await?;
        let metadata = json!({
            "evidence_managed": true,
            "match_type": match_type,
            "match_features": features,
            "parser_id": preview.preview_parser_id,
            "composite_hash": composite_hash,
            "match_value": match_value,
            "learned_type": preview.preview_type,
            "learned_category_id": preview.category_id,
            "learned_source_account_id": preview.preview_source_account_id,
            "learned_destination_account_id": preview.preview_destination_account_id
        });
        sqlx::query(
            "INSERT INTO import_learning_lifecycle(user_id,recommendation_key,recommendation_type,metadata) VALUES($1,$2,'import_preview',$3) ON CONFLICT(user_id,recommendation_key) DO UPDATE SET metadata=import_learning_lifecycle.metadata || excluded.metadata, suppressed_until=NULL, status=CASE WHEN import_learning_lifecycle.status IN ('disabled','suppressed') THEN 'yellow' ELSE import_learning_lifecycle.status END, updated_at=now(), version=import_learning_lifecycle.version+1",
        )
        .bind(user_id)
        .bind(&key)
        .bind(metadata)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM import_learning_suppressions WHERE user_id = $1 AND recommendation_key = $2",
        )
        .bind(user_id)
        .bind(&key)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO import_learning_features(user_id,sample_id,feature_key,feature_hash,feature_payload) VALUES($1,$2,'sample',$3,$4) ON CONFLICT(user_id,sample_id,feature_key) DO UPDATE SET feature_payload=excluded.feature_payload,updated_at=now(),version=import_learning_features.version+1",
        )
        .bind(user_id)
        .bind(sample_id)
        .bind(&source_key)
        .bind(&features)
        .execute(&mut *tx)
        .await?;
        enqueue_learning_sample_reconcile_on_tx(&mut tx, user_id, &[sample_id]).await?;
        refresh_trusted_learning_counts_on_tx(&mut tx, user_id, &key).await?;
        if let Some(prev_key) = previous_key.filter(|v| *v != key) {
            refresh_trusted_learning_counts_on_tx(&mut tx, user_id, &prev_key).await?;
        }
        summary.saved_samples += 1;
        if touched_keys.insert(key) {
            if existed {
                summary.updated += 1;
            } else {
                summary.created += 1;
            }
        }
    }
    summary.rules_total = touched_keys.len() as i64;
    tx.commit().await?;
    Ok(summary)
}

#[derive(Debug, Clone)]
pub struct FormalBillLearningInput {
    pub user_id: i64,
    pub bill_id: i64,
    pub transaction_date: String,
    pub amount_cents: i64,
    pub transaction_type: String,
    pub parser_id: String,
    pub counterparty: String,
    pub description: String,
    pub payment_method: String,
    pub category_id: Option<i64>,
    pub source_account_id: Option<i64>,
    pub destination_account_id: Option<i64>,
}

/// 正式账单手动纠偏（分类或账户变更）回流长期学习、向量 outbox 与 LLM 记忆。
pub async fn record_formal_bill_learning_feedback(
    pool: &PostgresPool,
    input: &FormalBillLearningInput,
) -> DbResult<bool> {
    if input.category_id.is_none()
        && input.source_account_id.is_none()
        && input.destination_account_id.is_none()
    {
        return Ok(false);
    }
    let Some(match_features) = bill_analyser_core::build_composite_match_features(
        &input.parser_id,
        &input.counterparty,
        &input.description,
        &input.payment_method,
    ) else {
        return Ok(false);
    };
    let match_value = bill_analyser_core::composite_hash_from_features(&match_features);
    let features = json!(match_features);
    let normalized_type = normalize_formal_bill_transaction_type(&input.transaction_type);
    let normalized_date = normalize_bill_date_text(&input.transaction_date);
    let source_key = json!([
        normalized_date,
        input.amount_cents,
        input.counterparty.trim().to_lowercase(),
        input.description.trim().to_lowercase()
    ])
    .to_string();
    let key = bill_analyser_core::build_import_learning_recommendation_key(
        &bill_analyser_core::ImportLearningRecommendationKeyInput {
            user_id: input.user_id,
            recommended_type: normalized_type.clone(),
            recommended_category_id: input.category_id,
            recommended_source_account_id: input.source_account_id,
            recommended_destination_account_id: input.destination_account_id,
            transaction_type_scope: normalized_type.clone(),
            parser_bucket: input.parser_id.clone(),
            counterparty_bucket: input.counterparty.clone(),
            payment_bucket: input.payment_method.clone(),
            description_bucket: input.description.clone(),
            amount_bucket: Some(
                bill_analyser_core::import_learning::amount_cents_bucket(Some(&json!(
                    input.amount_cents
                )))
                .into(),
            ),
            ..Default::default()
        },
    );
    let target = json!({
        "type": normalized_type,
        "category_id": input.category_id,
        "source_account_id": input.source_account_id,
        "destination_account_id": input.destination_account_id
    });
    let source = json!({
        "producer": "manual_edit",
        "actor": "user",
        "action": "accept",
        "evidence_state": "active",
        "bill_id": input.bill_id,
        "recommendation_key": key,
        "source_key": source_key
    });
    let metadata = json!({
        "evidence_managed": true,
        "match_type": "composite",
        "match_features": features,
        "parser_id": input.parser_id,
        "composite_hash": match_value,
        "match_value": match_value,
        "learned_type": normalized_type,
        "learned_category_id": input.category_id,
        "learned_source_account_id": input.source_account_id,
        "learned_destination_account_id": input.destination_account_id
    });
    let mut tx = pool.begin().await?;
    lock_trusted_learning_on_tx(&mut tx, input.user_id).await?;
    let previous_key: Option<String> = sqlx::query_scalar(
        "SELECT source_payload->>'recommendation_key' FROM import_learning_samples WHERE user_id=$1 AND sample_key=$2",
    )
    .bind(input.user_id)
    .bind(&source_key)
    .fetch_optional(&mut *tx)
    .await?
    .flatten();
    let sample_id: i64 = sqlx::query_scalar(
        "INSERT INTO import_learning_samples(user_id,bill_id,sample_key,normalized_features,target_payload,source_payload) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(user_id,sample_key) DO UPDATE SET bill_id=excluded.bill_id,normalized_features=excluded.normalized_features,target_payload=excluded.target_payload,source_payload=excluded.source_payload,updated_at=now(),version=import_learning_samples.version+1 RETURNING id",
    )
    .bind(input.user_id)
    .bind(input.bill_id)
    .bind(&source_key)
    .bind(&features)
    .bind(target)
    .bind(source)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO import_learning_lifecycle(user_id,recommendation_key,recommendation_type,metadata) VALUES($1,$2,'import_preview',$3) ON CONFLICT(user_id,recommendation_key) DO UPDATE SET metadata=import_learning_lifecycle.metadata || excluded.metadata, updated_at=now(), version=import_learning_lifecycle.version+1",
    )
    .bind(input.user_id)
    .bind(&key)
    .bind(metadata)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO import_learning_features(user_id,sample_id,feature_key,feature_hash,feature_payload) VALUES($1,$2,'sample',$3,$4) ON CONFLICT(user_id,sample_id,feature_key) DO UPDATE SET feature_payload=excluded.feature_payload,updated_at=now(),version=import_learning_features.version+1",
    )
    .bind(input.user_id)
    .bind(sample_id)
    .bind(&source_key)
    .bind(&features)
    .execute(&mut *tx)
    .await?;
    enqueue_learning_sample_reconcile_on_tx(&mut tx, input.user_id, &[sample_id]).await?;
    refresh_trusted_learning_counts_on_tx(&mut tx, input.user_id, &key).await?;
    if let Some(previous_key) = previous_key.filter(|v| *v != key) {
        refresh_trusted_learning_counts_on_tx(&mut tx, input.user_id, &previous_key).await?;
    }
    tx.commit().await?;
    Ok(true)
}

async fn refresh_trusted_learning_counts_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    key: &str,
) -> DbResult<()> {
    sqlx::query(r#"WITH counts AS (
        SELECT COUNT(*) FILTER(WHERE source_payload->>'action'='accept')::int AS accepts,
               COUNT(*) FILTER(WHERE source_payload->>'action'='reject')::int AS rejects
        FROM import_learning_samples WHERE user_id=$1 AND source_payload->>'recommendation_key'=$2
        AND source_payload @> '{"actor":"user","evidence_state":"active"}'::jsonb
    ) UPDATE import_learning_lifecycle l SET accepted_count=counts.accepts,rejected_count=counts.rejects,
        metadata=CASE WHEN counts.rejects>0 THEN l.metadata - 'user_promoted' ELSE l.metadata END,
        status=CASE WHEN l.status IN ('disabled','suppressed') THEN l.status
            WHEN counts.rejects>=3 THEN 'suppressed' WHEN (counts.accepts>=3 OR l.metadata @> '{"existing_auto_apply_policy":true}'::jsonb OR l.metadata @> '{"user_promoted":true}'::jsonb) AND counts.rejects=0 THEN 'green' ELSE 'yellow' END,
        auto_apply_enabled=(l.status NOT IN ('disabled','suppressed') AND (counts.accepts>=3 OR l.metadata @> '{"existing_auto_apply_policy":true}'::jsonb OR l.metadata @> '{"user_promoted":true}'::jsonb) AND counts.rejects=0),
        updated_at=now(),version=version+1 FROM counts WHERE l.user_id=$1 AND l.recommendation_key=$2
        AND l.metadata @> '{"evidence_managed":true}'::jsonb"#)
        .bind(user_id).bind(key).execute(&mut **tx).await?;
    Ok(())
}

fn normalize_formal_bill_transaction_type(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "expense" | "支出" | "3" => "支出".to_string(),
        "income" | "收入" | "2" => "收入".to_string(),
        "transfer" | "转账" | "4" => "转账".to_string(),
        "investment" | "投资" | "5" => "投资".to_string(),
        _ => raw.trim().to_string(),
    }
}

fn reusable_learning_key_for_promote(preview: &ImportPreviewRow) -> Option<String> {
    let learning = preview.preview_matching_feedback.get("learning")?.as_object()?;
    let status = learning.get("review_status").and_then(Value::as_str).unwrap_or("");
    if !matches!(status, "accepted" | "auto_applied") {
        return None;
    }
    if let Some(applied) = learning.get("applied_preview").and_then(Value::as_object) {
        if let Some(t) = applied.get("preview_type").and_then(Value::as_str) {
            if t != preview.preview_type {
                return None;
            }
        }
        if applied.contains_key("category_id") && applied.get("category_id").and_then(Value::as_i64) != preview.category_id {
            return None;
        }
        if applied.contains_key("preview_source_account_id")
            && applied.get("preview_source_account_id").and_then(Value::as_i64)
                != preview.preview_source_account_id
        {
            return None;
        }
        if applied.contains_key("preview_destination_account_id")
            && applied.get("preview_destination_account_id").and_then(Value::as_i64)
                != preview.preview_destination_account_id
        {
            return None;
        }
    }
    learning
        .get("recommendation_key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

pub(crate) async fn enqueue_learning_sample_reconcile_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    ids: &[i64],
) -> DbResult<()> {
    sqlx::query("INSERT INTO vector_outbox_events(user_id,aggregate_type,aggregate_id,event_type,payload) SELECT user_id,'import_learning_feature',id::text,'reconcile',jsonb_build_object('feature_id',id) FROM import_learning_features WHERE user_id=$1 AND sample_id=ANY($2)")
        .bind(user_id).bind(ids).execute(&mut **tx).await?;
    Ok(())
}

async fn invalidate_preview_learning_evidence_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    row: &ImportPreviewRow,
) -> DbResult<()> {
    lock_trusted_learning_on_tx(tx, row.user_id).await?;
    let source_key = preview_learning_source_key(row);
    sqlx::query("UPDATE llm_memory_events SET metadata=metadata || '{\"evidence_state\":\"invalidated\"}'::jsonb WHERE user_id=$1 AND ((session_id=$2 AND preview_id=$3) OR metadata->>'source_key'=$4) AND metadata->>'evidence_state'='active'")
        .bind(row.user_id).bind(&row.session_id).bind(row.id).bind(&source_key).execute(&mut **tx).await?;
    let samples = sqlx::query("UPDATE import_learning_samples SET source_payload=source_payload || '{\"evidence_state\":\"invalidated\"}'::jsonb,updated_at=now(),version=version+1 WHERE user_id=$1 AND (preview_row_id=$2 OR sample_key=$3) AND source_payload->>'evidence_state'='active' RETURNING id,source_payload->>'recommendation_key' AS key")
        .bind(row.user_id).bind(row.id).bind(source_key).fetch_all(&mut **tx).await?;
    let ids = samples
        .iter()
        .map(|r| r.try_get("id"))
        .collect::<Result<Vec<i64>, _>>()?;
    enqueue_learning_sample_reconcile_on_tx(tx, row.user_id, &ids).await?;
    for sample in samples {
        if let Some(key) = sample.try_get::<Option<String>, _>("key")? {
            refresh_trusted_learning_counts_on_tx(tx, row.user_id, &key).await?;
        }
    }
    Ok(())
}

async fn reconcile_preview_learning_patch_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    before: &ImportPreviewRow,
    after: &ImportPreviewRow,
    patch: &ImportPreviewPatch,
) -> DbResult<()> {
    let changed = preview_learning_snapshot(before) != preview_learning_snapshot(after);
    if changed
        || patch.clear_llm_decision
        || patch.clear_learning_decision
        || patch.invalidate_learning_evidence
    {
        invalidate_preview_learning_evidence_on_tx(tx, before).await?;
    }
    // Only explicit canonical identity corrections teach; routine reclassification/confirm do not.
    let manual = patch.changes.contains(&(
        ImportPreviewPatchField::ManualAnnotation,
        ImportPreviewPatchValue::Bool(true),
    ));
    if manual
        && preview_learning_target(before) != preview_learning_target(after)
        && (after.category_id.is_some() || after.preview_source_account_id.is_some())
    {
        record_trusted_preview_evidence_on_tx(tx, before, after, "manual_edit", "accept").await?;
        insert_llm_memory_event_on_connection(tx, &LlmMemoryEventDraft {
            user_id:UserId::new(after.user_id as u64).map_err(|e| DbError::InvalidOperation(e.to_string()))?,
            session_id:Some(after.session_id.clone()),preview_id:Some(after.id),event_type:"preview_review".into(),decision:Some("accept".into()),
            prompt_text:None,llm_response_raw:None,llm_provider:None,llm_model:None,
            suggested_main_category:(before.category_id != after.category_id).then(|| after.preview_main_category.clone()),suggested_sub_category:(before.category_id != after.category_id).then(|| after.preview_sub_category.clone()),
            suggested_source_account:None,suggested_destination_account:None,confidence:0.0,
            user_correction_category:after.category_id.map(|v| v.to_string()),user_correction_account:after.preview_source_account_id.map(|v| v.to_string()),
            snapshot_before:Some(json!(before)),snapshot_after:Some(json!(after)),
            metadata:Some(json!({"producer":"manual_edit","actor":"user","action":"correct","evidence_state":"active","source_key":preview_learning_source_key(before),"description":after.preview_description})),
        }).await?;
    }
    Ok(())
}
