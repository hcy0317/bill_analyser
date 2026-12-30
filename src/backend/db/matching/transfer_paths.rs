use super::transfer_allocation_capacity::reservations_on_tx;
use super::transfer_allocations::read_group_on_tx;
use super::transfer_path_evidence::{
    conflict, evidence_on_tx, projection_hop, TransferPathSelection,
};
use super::transfer_relation_commands::record_pair_event_on_tx;
use super::transfer_relations::load_ledger_members_on_tx;
use super::{MatchingResult, MatchingRuntimeError};
use crate::{DbError, PostgresPool};
use bill_analyser_core::{
    matching::transfer_path::{project_transfer_path, TransferPathHopKind},
    UserId,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferPathCommand {
    pub operation_id: String,
    pub hops: Vec<TransferPathSelection>,
}

pub async fn accept_postgres_transfer_path(
    pool: &PostgresPool,
    user: UserId,
    command: &TransferPathCommand,
) -> MatchingResult<Value> {
    let user = i64::try_from(user.get()).map_err(|_| conflict("Invalid user"))?;
    let mut command = command.clone();
    command.operation_id = command.operation_id.trim().into();
    if command.operation_id.is_empty()
        || command.operation_id.len() > 128
        || !(2..=20).contains(&command.hops.len())
        || command.hops.iter().any(|hop| {
            hop.id <= 0
                || hop.expected_evidence["members"]
                    .as_array()
                    .is_none_or(|m| !(2..=20).contains(&m.len()))
        })
    {
        return Err(MatchingRuntimeError::BadRequest(
            "Invalid transfer path request".into(),
        ));
    }
    let request = json!(command);
    let key = format!("path:{}", command.operation_id);
    let ids: Vec<i64> = command
        .hops
        .iter()
        .flat_map(|h| {
            h.expected_evidence["members"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .filter_map(|m| m["billId"].as_i64())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut tx = pool.begin().await.map_err(DbError::from)?;
    // All relation writers use ascending bill locks before group locks.
    sqlx::query("SELECT id FROM bills WHERE user_id=$1 AND id=ANY($2) ORDER BY id FOR UPDATE")
        .bind(user)
        .bind(&ids)
        .fetch_all(&mut *tx)
        .await
        .map_err(DbError::from)?;
    let prior=sqlx::query("SELECT id,signal_payload FROM import_decision_groups WHERE user_id=$1 AND group_type='ledger_transfer' AND group_key=$2 FOR UPDATE")
        .bind(user).bind(&key).fetch_optional(&mut *tx).await.map_err(DbError::from)?;
    if let Some(prior) = prior {
        let payload: Value = prior.try_get("signal_payload").map_err(DbError::from)?;
        if payload["schemaVersion"] != 3
            || payload["kind"] != "path"
            || payload["request"] != request
        {
            return Err(conflict(
                "Path operation already used for different evidence",
            ));
        }
        return Ok(
            json!({"group":read_group_on_tx(&mut tx,user,prior.try_get("id").map_err(DbError::from)?).await?,"replayed":true}),
        );
    }
    let group_ids: Vec<_> = command
        .hops
        .iter()
        .filter(|h| h.kind == TransferPathHopKind::Group)
        .map(|h| h.id)
        .collect();
    sqlx::query("SELECT id FROM import_decision_groups WHERE user_id=$1 AND id=ANY($2) ORDER BY id FOR UPDATE")
        .bind(user).bind(&group_ids).fetch_all(&mut *tx).await.map_err(DbError::from)?;
    let claimed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM import_decision_groups g JOIN import_decision_group_members m ON m.group_id=g.id WHERE g.user_id=$1 AND g.group_type='ledger_transfer' AND g.decision_status='accepted' AND g.signal_payload->>'kind'='path' AND m.metadata->>'path_group_id'=ANY($2))")
        .bind(user).bind(group_ids.iter().map(i64::to_string).collect::<Vec<_>>()).fetch_one(&mut *tx).await.map_err(DbError::from)?;
    if claimed {
        return Err(conflict(
            "A confirmed hop is already used by an active path",
        ));
    }
    let current = load_ledger_members_on_tx(&mut tx, user, &ids).await?;
    let reservations = reservations_on_tx(&mut tx, user, &ids, &current).await?;
    let mut hops = Vec::new();
    let mut snapshots = Vec::new();
    for selected in &command.hops {
        let actual = evidence_on_tx(&mut tx, user, selected.kind, selected.id).await?;
        if actual != selected.expected_evidence {
            return Err(conflict("Path evidence changed; refresh required"));
        }
        let hop = projection_hop(selected)?;
        for member in actual["members"]
            .as_array()
            .ok_or_else(|| conflict("Missing path members"))?
        {
            // Preserve original member ordering and fee provenance; principal/fee projections
            // are separate vectors and cannot be zipped against the mixed source snapshot.
            let leg = hop
                .legs
                .iter()
                .chain(&hop.fees)
                .find(|leg| {
                    member["billId"] == leg.bill_id
                        && member["accountId"] == leg.account_id
                        && member["role"] == json!(leg.role)
                })
                .ok_or_else(|| conflict("Missing projected path member"))?;
            if selected.kind == TransferPathHopKind::Bill
                && reservations.for_leg(
                    leg.bill_id,
                    leg.account_id,
                    member["role"].as_str().unwrap_or(""),
                    leg.capacity_minor_units,
                ) > 0
            {
                return Err(conflict(
                    "A direct path bill already has allocated capacity",
                ));
            }
            let mut snapshot = member.clone();
            snapshot["allocatedMinorUnits"] = json!(leg.amount_minor_units);
            snapshot["capacityMinorUnits"] = json!(leg.capacity_minor_units);
            snapshot["pathGroupId"] = if selected.kind == TransferPathHopKind::Group {
                json!(selected.id)
            } else {
                Value::Null
            };
            snapshot["pathGroupVersion"] = if selected.kind == TransferPathHopKind::Group {
                actual["version"].clone()
            } else {
                Value::Null
            };
            snapshots.push(snapshot);
        }
        hops.push(hop);
    }
    let projection = project_transfer_path(&hops).map_err(conflict)?;
    let payload = json!({"schemaVersion":3,"kind":"path","currency":projection.currency,"projection":projection,"members":snapshots,"request":request});
    let group:Option<i64>=sqlx::query_scalar("INSERT INTO import_decision_groups(user_id,session_id,group_type,group_key,decision_status,signal_payload) VALUES($1,NULL,'ledger_transfer',$2,'accepted',$3) ON CONFLICT(user_id,group_key) WHERE group_type='ledger_transfer' DO NOTHING RETURNING id")
        .bind(user).bind(key).bind(&payload).fetch_optional(&mut *tx).await.map_err(DbError::from)?;
    let group = group.ok_or_else(|| conflict("Path operation changed concurrently"))?;
    for m in &snapshots {
        sqlx::query("INSERT INTO import_decision_group_members(group_id,history_bill_id,member_role,metadata) VALUES($1,$2,$3,$4)")
            .bind(group).bind(m["billId"].as_i64()).bind(m["role"].as_str()).bind(json!({"bill_version":m["billVersion"],"account_id":m["accountId"],"account_version":m["accountVersion"],"currency":m["currency"],"path_group_id":m["pathGroupId"],"path_group_version":m["pathGroupVersion"]}))
            .execute(&mut *tx).await.map_err(DbError::from)?;
    }
    let group = read_group_on_tx(&mut tx, user, group).await?;
    record_pair_event_on_tx(
        &mut tx,
        user,
        None,
        "accept",
        json!({"memberBillIds":ids,"group":group}),
    )
    .await?;
    tx.commit().await.map_err(DbError::from)?;
    Ok(json!({"group":group,"replayed":false}))
}
