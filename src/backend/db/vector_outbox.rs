// 中文导读：PostgreSQL 向量派生 outbox，负责把权威业务变更投递给 Weaviate 消费器。
// 维护重点：outbox 状态在 PostgreSQL 中可审计；Weaviate 写入失败只能重试/降级，不能改变权威业务表。
// 不变式：claim 使用短事务和 SKIP LOCKED，避免多个消费者重复处理同一批事件。

use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::Row;

use crate::{DbResult, PostgresPool};

pub const VECTOR_OUTBOX_STATUS_PENDING: &str = "pending";
pub const VECTOR_OUTBOX_STATUS_PROCESSING: &str = "processing";
pub const VECTOR_OUTBOX_STATUS_COMPLETED: &str = "completed";
pub const VECTOR_OUTBOX_STATUS_FAILED: &str = "failed";

#[derive(Debug, Clone, PartialEq)]
pub struct VectorOutboxEventDraft {
    pub user_id: Option<i64>,
    pub aggregate_type: String,
    pub aggregate_id: String,
    pub event_type: String,
    pub payload: Value,
    pub available_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VectorOutboxEvent {
    pub id: i64,
    pub user_id: Option<i64>,
    pub aggregate_type: String,
    pub aggregate_id: String,
    pub event_type: String,
    pub payload: Value,
    pub status: String,
    pub attempts: i32,
    pub available_at: DateTime<Utc>,
    pub locked_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportLearningFeatureVectorSource {
    pub feature_id: i64,
    pub user_id: i64,
    pub sample_id: i64,
    pub sample_key: String,
    pub feature_key: String,
    pub feature_hash: String,
    pub feature_payload: Value,
    pub normalized_features: Value,
    pub target_payload: Value,
    pub source_payload: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportLearningVectorRecallAvailability {
    pub feature_keys: Vec<String>,
    pub transaction_types: Vec<String>,
}

pub async fn import_learning_feature_owner(
    pool: &PostgresPool,
    feature_id: i64,
) -> DbResult<Option<i64>> {
    sqlx::query_scalar("SELECT user_id FROM import_learning_features WHERE id=$1")
        .bind(feature_id)
        .fetch_optional(pool)
        .await
        .map_err(Into::into)
}

/// 写入向量派生 outbox 事件，后续由 Weaviate 消费器异步处理。
pub async fn enqueue_vector_outbox_event(
    pool: &PostgresPool,
    draft: &VectorOutboxEventDraft,
) -> DbResult<i64> {
    let row = sqlx::query(
        r#"
        INSERT INTO vector_outbox_events (
            user_id, aggregate_type, aggregate_id, event_type, payload, available_at
        )
        VALUES ($1, $2, $3, $4, $5, COALESCE($6, now()))
        RETURNING id
        "#,
    )
    .bind(draft.user_id)
    .bind(&draft.aggregate_type)
    .bind(&draft.aggregate_id)
    .bind(&draft.event_type)
    .bind(&draft.payload)
    .bind(draft.available_at)
    .fetch_one(pool)
    .await?;
    Ok(row.try_get("id")?)
}

/// 批量 claim 可处理的 pending outbox 事件，使用事务和 SKIP LOCKED 避免并发重复。
pub async fn claim_pending_vector_outbox_events(
    pool: &PostgresPool,
    limit: usize,
) -> DbResult<Vec<VectorOutboxEvent>> {
    if limit == 0 {
        return Ok(Vec::new());
    }

    let mut transaction = pool.begin().await?;
    let rows = sqlx::query(
        r#"
        WITH candidate AS (
            SELECT id
            FROM vector_outbox_events
            WHERE (status = 'pending' AND available_at <= now())
               OR (status = 'processing' AND locked_at < now() - interval '5 minutes')
            ORDER BY available_at ASC, id ASC
            LIMIT $1
            FOR UPDATE SKIP LOCKED
        )
        UPDATE vector_outbox_events AS event
        SET status = 'processing',
            locked_at = now(),
            attempts = event.attempts + 1,
            updated_at = now()
        FROM candidate
        WHERE event.id = candidate.id
        RETURNING event.id, event.user_id, event.aggregate_type, event.aggregate_id,
            event.event_type, event.payload, event.status, event.attempts, event.available_at,
            event.locked_at, event.last_error, event.created_at, event.updated_at
        "#,
    )
    .bind(limit as i64)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;
    rows.into_iter().map(vector_outbox_event_from_row).collect()
}

/// 标记 outbox 事件处理成功，并清理锁与错误信息。
pub async fn mark_vector_outbox_event_succeeded(
    pool: &PostgresPool,
    event_id: i64,
) -> DbResult<()> {
    sqlx::query(
        r#"
        UPDATE vector_outbox_events
        SET status = 'completed',
            locked_at = NULL,
            last_error = NULL,
            updated_at = now()
        WHERE id = $1
        "#,
    )
    .bind(event_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// 标记 outbox 事件处理失败；未达最大次数时延迟重试，超过后进入 failed。
pub async fn mark_vector_outbox_event_failed(
    pool: &PostgresPool,
    event_id: i64,
    error: &str,
    retry_delay_seconds: i64,
    max_attempts: i32,
) -> DbResult<()> {
    sqlx::query(
        r#"
        UPDATE vector_outbox_events
        SET status = CASE
                WHEN attempts >= $4 THEN 'failed'
                ELSE 'pending'
            END,
            locked_at = NULL,
            last_error = $2,
            available_at = CASE
                WHEN attempts >= $4 THEN available_at
                ELSE now() + ($3::double precision * interval '1 second')
            END,
            updated_at = now()
        WHERE id = $1
        "#,
    )
    .bind(event_id)
    .bind(error)
    .bind(retry_delay_seconds.max(0) as f64)
    .bind(max_attempts.max(1))
    .execute(pool)
    .await?;
    Ok(())
}

/// 加载导入学习特征向量来源，供 Weaviate rebuild 或补偿索引使用。
pub async fn load_import_learning_feature_vector_sources(
    pool: &PostgresPool,
    user_id: Option<i64>,
    limit: usize,
) -> DbResult<Vec<ImportLearningFeatureVectorSource>> {
    load_trusted_learning_sources(pool, user_id, None, 0, limit).await
}

pub async fn load_import_learning_feature_vector_sources_by_ids(
    pool: &PostgresPool,
    user_id: i64,
    ids: &[i64],
) -> DbResult<Vec<ImportLearningFeatureVectorSource>> {
    load_trusted_learning_sources(pool, Some(user_id), Some(ids), 0, ids.len()).await
}

pub async fn load_import_learning_feature_vector_sources_after(
    pool: &PostgresPool,
    user_id: Option<i64>,
    after_id: i64,
    limit: usize,
) -> DbResult<Vec<ImportLearningFeatureVectorSource>> {
    load_trusted_learning_sources(pool, user_id, None, after_id, limit).await
}

async fn load_trusted_learning_sources(
    pool: &PostgresPool,
    user_id: Option<i64>,
    ids: Option<&[i64]>,
    after_id: i64,
    limit: usize,
) -> DbResult<Vec<ImportLearningFeatureVectorSource>> {
    if limit == 0 {
        return Ok(Vec::new());
    }

    let rows = sqlx::query(
        r#"
        SELECT
            feature.id AS feature_id,
            feature.user_id AS user_id,
            feature.sample_id AS sample_id,
            sample.sample_key AS sample_key,
            feature.feature_key AS feature_key,
            feature.feature_hash AS feature_hash,
            feature.feature_payload AS feature_payload,
            sample.normalized_features AS normalized_features,
            sample.target_payload AS target_payload,
            sample.source_payload AS source_payload
        FROM import_learning_features AS feature
        JOIN import_learning_samples AS sample
            ON sample.id = feature.sample_id
            AND sample.user_id = feature.user_id
        JOIN import_learning_lifecycle lifecycle ON lifecycle.user_id=sample.user_id
            AND lifecycle.recommendation_key=sample.source_payload->>'recommendation_key'
        WHERE ($1::BIGINT IS NULL OR feature.user_id = $1)
        AND ($3::BIGINT[] IS NULL OR feature.id=ANY($3)) AND feature.id>$4
        AND sample.source_payload @> '{"actor":"user","action":"accept","evidence_state":"active"}'::jsonb
        AND sample.source_payload->>'producer' IN ('preview_review','learning_review','manual_edit')
        AND lifecycle.status NOT IN ('disabled','suppressed')
        AND (lifecycle.suppressed_until IS NULL OR lifecycle.suppressed_until <= now())
        AND NOT EXISTS(SELECT 1 FROM import_learning_suppressions s WHERE s.user_id=sample.user_id AND s.recommendation_key=lifecycle.recommendation_key AND (s.suppressed_until IS NULL OR s.suppressed_until > now()))
        AND (sample.target_payload->>'category_id' IS NULL OR EXISTS(SELECT 1 FROM categories c WHERE c.user_id=sample.user_id AND c.id::text=sample.target_payload->>'category_id' AND c.is_active))
        AND (sample.target_payload->>'source_account_id' IS NULL OR EXISTS(SELECT 1 FROM accounts a WHERE a.user_id=sample.user_id AND a.id::text=sample.target_payload->>'source_account_id' AND a.is_active))
        AND (sample.target_payload->>'destination_account_id' IS NULL OR EXISTS(SELECT 1 FROM accounts a WHERE a.user_id=sample.user_id AND a.id::text=sample.target_payload->>'destination_account_id' AND a.is_active))
        AND (lifecycle.metadata->>'learned_category_id' IS NULL OR lifecycle.metadata->>'learned_category_id'=sample.target_payload->>'category_id')
        ORDER BY feature.id ASC
        LIMIT $2
        "#,
    )
    .bind(user_id)
    .bind(limit as i64)
    .bind(ids)
    .bind(after_id)
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            Ok(ImportLearningFeatureVectorSource {
                feature_id: row.try_get("feature_id")?,
                user_id: row.try_get("user_id")?,
                sample_id: row.try_get("sample_id")?,
                sample_key: row.try_get("sample_key")?,
                feature_key: row.try_get("feature_key")?,
                feature_hash: row.try_get("feature_hash")?,
                feature_payload: row.try_get("feature_payload")?,
                normalized_features: row.try_get("normalized_features")?,
                target_payload: row.try_get("target_payload")?,
                source_payload: row.try_get("source_payload")?,
            })
        })
        .collect()
}

/// 判断指定用户是否存在可派生的导入学习特征向量来源。
pub async fn has_import_learning_feature_vector_sources(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<bool> {
    Ok(
        !load_import_learning_feature_vector_sources(pool, Some(user_id), 1)
            .await?
            .is_empty(),
    )
}

/// 查询当前用户活跃可召回的特征类别与目标交易类型，避免向空集合和无样本类型放大 HTTP 请求。
pub async fn load_import_learning_vector_recall_availability(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<ImportLearningVectorRecallAvailability> {
    let rows = sqlx::query(
        r#"
        SELECT DISTINCT
            feature.feature_key AS feature_key,
            COALESCE(sample.target_payload->>'type', sample.target_payload->>'transaction_type', '') AS target_type
        FROM import_learning_features AS feature
        JOIN import_learning_samples AS sample
            ON sample.id = feature.sample_id
            AND sample.user_id = feature.user_id
        JOIN import_learning_lifecycle lifecycle ON lifecycle.user_id = sample.user_id
            AND lifecycle.recommendation_key = sample.source_payload->>'recommendation_key'
        WHERE feature.user_id = $1
        AND sample.source_payload @> '{"actor":"user","action":"accept","evidence_state":"active"}'::jsonb
        AND sample.source_payload->>'producer' IN ('preview_review','learning_review','manual_edit')
        AND lifecycle.status NOT IN ('disabled','suppressed')
        AND (lifecycle.suppressed_until IS NULL OR lifecycle.suppressed_until <= now())
        AND NOT EXISTS(SELECT 1 FROM import_learning_suppressions s WHERE s.user_id=sample.user_id AND s.recommendation_key=lifecycle.recommendation_key AND (s.suppressed_until IS NULL OR s.suppressed_until > now()))
        AND (sample.target_payload->>'category_id' IS NULL OR EXISTS(SELECT 1 FROM categories c WHERE c.user_id=sample.user_id AND c.id::text=sample.target_payload->>'category_id' AND c.is_active))
        AND (sample.target_payload->>'source_account_id' IS NULL OR EXISTS(SELECT 1 FROM accounts a WHERE a.user_id=sample.user_id AND a.id::text=sample.target_payload->>'source_account_id' AND a.is_active))
        AND (sample.target_payload->>'destination_account_id' IS NULL OR EXISTS(SELECT 1 FROM accounts a WHERE a.user_id=sample.user_id AND a.id::text=sample.target_payload->>'destination_account_id' AND a.is_active))
        AND (lifecycle.metadata->>'learned_category_id' IS NULL OR lifecycle.metadata->>'learned_category_id'=sample.target_payload->>'category_id')
        "#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    let mut feature_keys = std::collections::BTreeSet::new();
    let mut transaction_types = std::collections::BTreeSet::new();
    for row in rows {
        let fk: String = row.try_get("feature_key")?;
        let tt: String = row.try_get("target_type")?;
        if !fk.trim().is_empty() {
            feature_keys.insert(fk.trim().to_string());
        }
        if !tt.trim().is_empty() {
            transaction_types
                .insert(bill_analyser_core::normalize_weaviate_transaction_type_scope(&tt));
        }
    }
    Ok(ImportLearningVectorRecallAvailability {
        feature_keys: feature_keys.into_iter().collect(),
        transaction_types: transaction_types.into_iter().collect(),
    })
}

fn vector_outbox_event_from_row(row: sqlx::postgres::PgRow) -> DbResult<VectorOutboxEvent> {
    Ok(VectorOutboxEvent {
        id: row.try_get("id")?,
        user_id: row.try_get("user_id")?,
        aggregate_type: row.try_get("aggregate_type")?,
        aggregate_id: row.try_get("aggregate_id")?,
        event_type: row.try_get("event_type")?,
        payload: row.try_get("payload")?,
        status: row.try_get("status")?,
        attempts: row.try_get("attempts")?,
        available_at: row.try_get("available_at")?,
        locked_at: row.try_get("locked_at")?,
        last_error: row.try_get("last_error")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}
