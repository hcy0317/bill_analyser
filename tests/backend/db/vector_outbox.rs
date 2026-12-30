use std::error::Error;

use bill_analyser_db::{
    claim_pending_vector_outbox_events, enqueue_vector_outbox_event,
    has_import_learning_feature_vector_sources, load_import_learning_feature_vector_sources,
    load_import_learning_vector_recall_availability, mark_vector_outbox_event_failed,
    mark_vector_outbox_event_succeeded, VectorOutboxEventDraft, VECTOR_OUTBOX_STATUS_COMPLETED,
    VECTOR_OUTBOX_STATUS_PENDING, VECTOR_OUTBOX_STATUS_PROCESSING,
};
use serde_json::json;
use sqlx::Row;

mod postgres_test_support;

#[tokio::test]
async fn vector_outbox_round_trips_and_feature_sources_load_when_postgres_available(
) -> Result<(), Box<dyn Error>> {
    let Some(test_db) = postgres_test_support::isolated_postgres_database("vector_outbox").await?
    else {
        return Ok(());
    };
    let pool = &test_db.pool;

    let unique = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let user_id: i64 =
        sqlx::query("INSERT INTO users (username, email) VALUES ($1, $2) RETURNING id")
            .bind(format!("vector-outbox-{unique}"))
            .bind(format!("vector-outbox-{unique}@example.test"))
            .fetch_one(pool)
            .await?
            .try_get("id")?;

    let event_id = enqueue_vector_outbox_event(
        pool,
        &VectorOutboxEventDraft {
            user_id: Some(user_id),
            aggregate_type: "import_learning_feature".to_string(),
            aggregate_id: "feature-1".to_string(),
            event_type: "upsert".to_string(),
            payload: json!({
                "class": "BillDevCounterpartyFeature",
                "postgresSourceId": "feature-1"
            }),
            available_at: None,
        },
    )
    .await?;

    let claimed = claim_pending_vector_outbox_events(pool, 10).await?;
    let event = claimed
        .iter()
        .find(|event| event.id == event_id)
        .expect("new event is claimed");
    assert_eq!(event.status, VECTOR_OUTBOX_STATUS_PROCESSING);
    assert_eq!(event.attempts, 1);
    assert_eq!(event.payload["postgresSourceId"], "feature-1");

    mark_vector_outbox_event_failed(pool, event_id, "temporary unavailable", 0, 3).await?;
    let failed_status: String =
        sqlx::query("SELECT status FROM vector_outbox_events WHERE id = $1")
            .bind(event_id)
            .fetch_one(pool)
            .await?
            .try_get("status")?;
    assert_eq!(failed_status, VECTOR_OUTBOX_STATUS_PENDING);

    let reclaimed = claim_pending_vector_outbox_events(pool, 10).await?;
    assert!(reclaimed.iter().any(|event| event.id == event_id));
    mark_vector_outbox_event_succeeded(pool, event_id).await?;
    let completed_status: String =
        sqlx::query("SELECT status FROM vector_outbox_events WHERE id = $1")
            .bind(event_id)
            .fetch_one(pool)
            .await?
            .try_get("status")?;
    assert_eq!(completed_status, VECTOR_OUTBOX_STATUS_COMPLETED);
    assert!(
        !has_import_learning_feature_vector_sources(pool, user_id).await?,
        "fresh user has no vector recall source rows"
    );

    let sample_id: i64 = sqlx::query(
        r#"
        INSERT INTO import_learning_samples (
            user_id, sample_key, normalized_features, target_payload, source_payload
        )
        VALUES ($1, $2, $3, $4, $5)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(format!("sample-{unique}"))
    .bind(json!({"counterparty": "coffee"}))
    .bind(json!({"type": "expense"}))
    .bind(json!({"parser_id": "wechat"}))
    .fetch_one(pool)
    .await?
    .try_get("id")?;
    sqlx::query(
        r#"
        INSERT INTO import_learning_features (
            user_id, sample_id, feature_key, feature_hash, feature_payload
        )
        VALUES ($1, $2, $3, $4, $5)
        "#,
    )
    .bind(user_id)
    .bind(sample_id)
    .bind("counterparty")
    .bind("hash-1")
    .bind(json!({"counterparty": "coffee"}))
    .execute(pool)
    .await?;

    let sources = load_import_learning_feature_vector_sources(pool, Some(user_id), 10).await?;
    assert!(
        sources.is_empty(),
        "unverified historical samples are quarantined"
    );
    assert!(!has_import_learning_feature_vector_sources(pool, user_id).await?);
    sqlx::query("INSERT INTO import_learning_lifecycle(user_id,recommendation_key,recommendation_type) VALUES($1,'trusted-vector-fixture','import_preview')").bind(user_id).execute(pool).await?;
    sqlx::query("UPDATE import_learning_samples SET source_payload=source_payload || '{\"actor\":\"user\",\"producer\":\"preview_review\",\"action\":\"accept\",\"evidence_state\":\"active\",\"recommendation_key\":\"trusted-vector-fixture\"}'::jsonb WHERE id=$1").bind(sample_id).execute(pool).await?;
    let sources = load_import_learning_feature_vector_sources(pool, Some(user_id), 10).await?;
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].user_id, user_id);
    assert_eq!(sources[0].feature_key, "counterparty");
    assert_eq!(sources[0].feature_payload["counterparty"], "coffee");
    assert!(
        has_import_learning_feature_vector_sources(pool, user_id).await?,
        "vector recall source existence follows authoritative feature rows"
    );
    let availability = load_import_learning_vector_recall_availability(pool, user_id).await?;
    assert_eq!(availability.feature_keys, vec!["counterparty".to_string()]);
    assert_eq!(availability.transaction_types, vec!["expense".to_string()]);
    sqlx::query("UPDATE import_learning_samples SET target_payload = '{\"type\":\"收入\"}'::jsonb WHERE id = $1")
        .bind(sample_id)
        .execute(pool)
        .await?;
    let availability = load_import_learning_vector_recall_availability(pool, user_id).await?;
    assert_eq!(availability.feature_keys, vec!["counterparty".to_string()]);
    assert_eq!(availability.transaction_types, vec!["income".to_string()]);
    sqlx::query("UPDATE import_learning_samples SET target_payload = '{}'::jsonb WHERE id = $1")
        .bind(sample_id)
        .execute(pool)
        .await?;
    let availability = load_import_learning_vector_recall_availability(pool, user_id).await?;
    assert!(availability.transaction_types.is_empty());
    // Expired suppression does not block active sources; active suppression does.
    sqlx::query("UPDATE import_learning_lifecycle SET suppressed_until = now() - interval '1 hour' WHERE user_id = $1")
        .bind(user_id)
        .execute(pool)
        .await?;
    assert_eq!(
        load_import_learning_vector_recall_availability(pool, user_id)
            .await?
            .feature_keys,
        vec!["counterparty".to_string()]
    );
    sqlx::query("UPDATE import_learning_lifecycle SET suppressed_until = now() + interval '1 hour' WHERE user_id = $1")
        .bind(user_id)
        .execute(pool)
        .await?;
    assert!(
        load_import_learning_vector_recall_availability(pool, user_id)
            .await?
            .feature_keys
            .is_empty()
    );

    // Stale 'processing' lease is reclaimed while a fresh 'processing' lease is not.
    let stale_id = enqueue_vector_outbox_event(
        pool,
        &VectorOutboxEventDraft {
            user_id: Some(user_id),
            aggregate_type: "import_learning_feature".to_string(),
            aggregate_id: format!("stale-{unique}"),
            event_type: "reconcile".to_string(),
            payload: json!({"feature_id": 1}),
            available_at: None,
        },
    )
    .await?;
    let fresh_id = enqueue_vector_outbox_event(
        pool,
        &VectorOutboxEventDraft {
            user_id: Some(user_id),
            aggregate_type: "import_learning_feature".to_string(),
            aggregate_id: format!("fresh-{unique}"),
            event_type: "reconcile".to_string(),
            payload: json!({"feature_id": 2}),
            available_at: None,
        },
    )
    .await?;
    let claimed_two = claim_pending_vector_outbox_events(pool, 10).await?;
    assert_eq!(claimed_two.len(), 2);
    // Fresh leases cannot be reclaimed immediately.
    assert!(claim_pending_vector_outbox_events(pool, 10)
        .await?
        .is_empty());
    sqlx::query(
        "UPDATE vector_outbox_events SET locked_at = now() - interval '10 minutes' WHERE id = $1",
    )
    .bind(stale_id)
    .execute(pool)
    .await?;
    let reclaimed = claim_pending_vector_outbox_events(pool, 10).await?;
    assert_eq!(reclaimed.len(), 1);
    assert_eq!(reclaimed[0].id, stale_id);
    assert_ne!(reclaimed[0].id, fresh_id);
    mark_vector_outbox_event_succeeded(pool, stale_id).await?;
    mark_vector_outbox_event_succeeded(pool, fresh_id).await?;

    test_db.cleanup().await?;
    Ok(())
}
