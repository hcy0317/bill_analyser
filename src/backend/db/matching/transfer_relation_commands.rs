use super::postgres_reads::{postgres_pair_summary_from_row, timestamp_string};
use super::transfer_relations::RELATION_JSON;
use super::{MatchingPairExpectedState, MatchingResult, MatchingRuntimeError};
use crate::{DbError, PostgresPool};
use serde_json::{json, Value};
use sqlx::{Postgres, Row, Transaction};

pub(super) async fn record_pair_event_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    pair_id: Option<i64>,
    action: &str,
    payload: Value,
) -> MatchingResult<()> {
    sqlx::query("INSERT INTO matching_feedback_events(user_id,matching_pair_id,event_type,actor,payload) VALUES($1,$2,$3,$4,$5)")
        .bind(user_id).bind(pair_id).bind(action).bind(if action=="mapped" {"system"} else {"user"}).bind(payload)
        .execute(&mut **tx).await.map_err(DbError::from)?;
    Ok(())
}

pub(super) async fn revoke_manual_pair(
    pool: &PostgresPool,
    user_id: i64,
    pair_id: i64,
    expected: Option<&MatchingPairExpectedState>,
) -> MatchingResult<Value> {
    let expected = expected.ok_or_else(|| {
        MatchingRuntimeError::Precondition("Matching pair version is required".into())
    })?;
    if expected.pair_version <= 0 || expected.group_version.is_some_and(|version| version <= 0) {
        return Err(MatchingRuntimeError::BadRequest(
            "Invalid matching pair versions".into(),
        ));
    }
    let mut tx = pool.begin().await.map_err(DbError::from)?;
    let endpoints=sqlx::query("SELECT left_bill_id,right_bill_id FROM matching_pairs WHERE id=$1 AND user_id=$2 AND COALESCE(NULLIF(metadata->>'source',''),'manual')='manual'")
        .bind(pair_id).bind(user_id).fetch_optional(&mut *tx).await.map_err(DbError::from)?
        .ok_or_else(||MatchingRuntimeError::NotFound("Pair not found".into()))?;
    let left: i64 = endpoints.try_get("left_bill_id").map_err(DbError::from)?;
    let right: i64 = endpoints.try_get("right_bill_id").map_err(DbError::from)?;
    // Same bill -> pair -> group lock order as creation. Soft-deleted sources can still be released.
    let locked =
        sqlx::query("SELECT id FROM bills WHERE user_id=$1 AND id=ANY($2) ORDER BY id FOR UPDATE")
            .bind(user_id)
            .bind(vec![left, right])
            .fetch_all(&mut *tx)
            .await
            .map_err(DbError::from)?;
    if locked.len() != 2 {
        return Err(MatchingRuntimeError::NotFound(
            "Pair member not found".into(),
        ));
    }
    let row=sqlx::query(&format!("SELECT p.*,{} AS relation FROM matching_pairs p LEFT JOIN import_decision_groups g ON g.id=p.decision_group_id AND g.user_id=p.user_id AND g.group_type='ledger_transfer' WHERE p.id=$1 AND p.user_id=$2 FOR UPDATE OF p",RELATION_JSON))
        .bind(pair_id).bind(user_id).fetch_one(&mut *tx).await.map_err(DbError::from)?;
    let group_id: Option<i64> = row.try_get("decision_group_id").map_err(DbError::from)?;
    let group = if let Some(id) = group_id {
        Some(sqlx::query("SELECT version,decision_status,signal_payload FROM import_decision_groups WHERE id=$1 AND user_id=$2 AND group_type='ledger_transfer' FOR UPDATE")
            .bind(id).bind(user_id).fetch_optional(&mut *tx).await.map_err(DbError::from)?
            .ok_or_else(||MatchingRuntimeError::Conflict("Relation binding changed".into()))?)
    } else {
        None
    };
    let version: i64 = row.try_get("version").map_err(DbError::from)?;
    let status: String = row.try_get("status").map_err(DbError::from)?;
    let metadata: Value = row.try_get("metadata").map_err(DbError::from)?;
    let group_version = group
        .as_ref()
        .map(|group| group.try_get::<i64, _>("version").map_err(DbError::from))
        .transpose()?;
    if let Some(group) = &group {
        let payload: Value = group.try_get("signal_payload").map_err(DbError::from)?;
        if payload["schemaVersion"] != 1
            || !matches!(
                payload["kind"].as_str(),
                Some("one_to_one" | "legacy_evidence")
            )
        {
            return Err(MatchingRuntimeError::Conflict(
                "Relation schema is not supported by this writer".into(),
            ));
        }
    }
    let mut pair = postgres_pair_summary_from_row(&row, None)?;
    if status == "deleted"
        && metadata["last_clear"]["expectedPairVersion"].as_i64() == Some(expected.pair_version)
        && metadata["last_clear"]["expectedGroupVersion"].as_i64() == expected.group_version
        && version == expected.pair_version.checked_add(1).unwrap_or(0)
        && group_version
            == expected
                .group_version
                .and_then(|value| value.checked_add(1))
    {
        return Ok(json!({"pair":pair,"deleted":true,"replayed":true}));
    }
    if status != "active" || version != expected.pair_version {
        return Err(MatchingRuntimeError::Conflict(
            "Matching pair changed; refresh before clearing".into(),
        ));
    }
    if group_version.is_some() && expected.group_version.is_none() {
        return Err(MatchingRuntimeError::Precondition(
            "Relation group version is required".into(),
        ));
    }
    if group_version != expected.group_version
        || group.as_ref().is_some_and(|group| {
            group
                .try_get::<String, _>("decision_status")
                .ok()
                .as_deref()
                != Some("accepted")
        })
    {
        return Err(MatchingRuntimeError::Conflict(
            "Relation group changed; refresh before clearing".into(),
        ));
    }
    let next_version = version
        .checked_add(1)
        .ok_or_else(|| MatchingRuntimeError::Conflict("Pair version exhausted".into()))?;
    let next_group = group_version
        .map(|version| {
            version
                .checked_add(1)
                .ok_or_else(|| MatchingRuntimeError::Conflict("Relation version exhausted".into()))
        })
        .transpose()?;
    let previous = pair.clone();
    let updated_at=sqlx::query_scalar("UPDATE matching_pairs SET status='deleted',version=version+1,updated_at=now(),metadata=metadata || jsonb_build_object('last_clear',$3::jsonb) WHERE id=$1 AND user_id=$2 RETURNING updated_at")
        .bind(pair_id).bind(user_id).bind(json!(expected)).fetch_one(&mut *tx).await.map_err(DbError::from)?;
    if let Some(group_id) = group_id {
        sqlx::query("UPDATE import_decision_groups SET decision_status='rejected',version=version+1,updated_at=now() WHERE id=$1 AND user_id=$2")
            .bind(group_id).bind(user_id).execute(&mut *tx).await.map_err(DbError::from)?;
        pair["relation"]["status"] = json!("rejected");
        pair["relation"]["groupVersion"] = json!(next_group);
    }
    pair["version"] = json!(next_version);
    pair["updatedAt"] = json!(timestamp_string(updated_at));
    record_pair_event_on_tx(&mut tx,user_id,Some(pair_id),"clear",json!({"billId":left,"candidateBillId":right,"pair":pair,"previousPair":previous,"expectedState":expected})).await?;
    tx.commit().await.map_err(DbError::from)?;
    Ok(json!({"pair":pair,"deleted":true,"replayed":false}))
}
