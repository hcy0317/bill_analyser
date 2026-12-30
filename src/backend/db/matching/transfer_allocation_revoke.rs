use super::transfer_allocations::read_group_on_tx;
use super::transfer_relation_commands::record_pair_event_on_tx;
use super::{MatchingResult, MatchingRuntimeError};
use crate::{DbError, PostgresPool};
use bill_analyser_core::UserId;
use serde_json::{json, Value};
use sqlx::Row;

pub async fn revoke_postgres_transfer_allocation(
    pool: &PostgresPool,
    user: UserId,
    group_id: i64,
    expected_version: i64,
) -> MatchingResult<Value> {
    revoke_relation(pool, user, group_id, expected_version, 2, "allocation").await
}

pub async fn revoke_postgres_transfer_path(
    pool: &PostgresPool,
    user: UserId,
    group_id: i64,
    expected_version: i64,
) -> MatchingResult<Value> {
    revoke_relation(pool, user, group_id, expected_version, 3, "path").await
}

async fn revoke_relation(
    pool: &PostgresPool,
    user: UserId,
    group_id: i64,
    expected_version: i64,
    schema: i64,
    kind: &str,
) -> MatchingResult<Value> {
    if group_id <= 0 || expected_version <= 0 {
        return Err(MatchingRuntimeError::BadRequest(
            "Invalid allocation version".into(),
        ));
    }
    let user = i64::try_from(user.get())
        .map_err(|_| MatchingRuntimeError::BadRequest("Invalid user".into()))?;
    let mut tx = pool.begin().await.map_err(DbError::from)?;
    let first = read_group_on_tx(&mut tx, user, group_id).await?;
    let (schema, kind) =
        if schema == 2 && first["schemaVersion"] == 4 && first["kind"] == "settlement" {
            (4, "settlement")
        } else {
            (schema, kind)
        };
    if first["schemaVersion"] != schema || first["kind"] != kind {
        return Err(MatchingRuntimeError::Conflict(
            "Unsupported allocation schema".into(),
        ));
    }
    let ids: Vec<i64> = first["members"]
        .as_array()
        .ok_or_else(|| MatchingRuntimeError::Conflict("Invalid allocation members".into()))?
        .iter()
        .filter_map(|member| member["billId"].as_i64())
        .collect();
    // Deleted source bills do not prevent releasing a historical allocation.
    sqlx::query("SELECT id FROM bills WHERE user_id=$1 AND id=ANY($2) ORDER BY id FOR UPDATE")
        .bind(user)
        .bind(&ids)
        .fetch_all(&mut *tx)
        .await
        .map_err(DbError::from)?;
    let row=sqlx::query("SELECT version,decision_status,signal_payload FROM import_decision_groups WHERE user_id=$1 AND id=$2 AND group_type='ledger_transfer' FOR UPDATE")
        .bind(user).bind(group_id).fetch_optional(&mut *tx).await.map_err(DbError::from)?
        .ok_or_else(||MatchingRuntimeError::NotFound("Allocation not found".into()))?;
    let version: i64 = row.try_get("version").map_err(DbError::from)?;
    let status: String = row.try_get("decision_status").map_err(DbError::from)?;
    let payload: Value = row.try_get("signal_payload").map_err(DbError::from)?;
    if payload["schemaVersion"] != schema
        || payload["kind"] != kind
        || payload["members"] != first["members"]
    {
        return Err(MatchingRuntimeError::Conflict(
            "Allocation evidence changed".into(),
        ));
    }
    if status == "rejected"
        && expected_version.checked_add(1) == Some(version)
        && payload["lastClearExpectedVersion"] == expected_version
    {
        return Ok(json!({"group":read_group_on_tx(&mut tx,user,group_id).await?,"replayed":true}));
    }
    if status != "accepted" || version != expected_version || version == i64::MAX {
        return Err(MatchingRuntimeError::Conflict(
            "Allocation version changed; refresh required".into(),
        ));
    }
    sqlx::query("UPDATE import_decision_groups SET decision_status='rejected',version=version+1,updated_at=now(),signal_payload=signal_payload || jsonb_build_object('lastClearExpectedVersion',$3::bigint) WHERE user_id=$1 AND id=$2")
        .bind(user).bind(group_id).bind(expected_version).execute(&mut *tx).await.map_err(DbError::from)?;
    let group = read_group_on_tx(&mut tx, user, group_id).await?;
    record_pair_event_on_tx(
        &mut tx,
        user,
        None,
        "clear",
        json!({"memberBillIds":ids,"group":group,"expectedGroupVersion":expected_version}),
    )
    .await?;
    tx.commit().await.map_err(DbError::from)?;
    Ok(json!({"group":group,"replayed":false}))
}
