use super::transfer_allocation_capacity::{reservations_on_tx, Reservations};
use super::transfer_relation_commands::record_pair_event_on_tx;
use super::transfer_relations::{load_ledger_members_on_tx, RELATION_JSON};
use super::transfer_settlements::{accept_settlement, TransferSettlementCommand};
use super::{MatchingResult, MatchingRuntimeError};
use crate::{DbError, PostgresPool};
use bill_analyser_core::{
    matching::allocation::{validate_allocation, AllocationLeg, AllocationRole},
    UserId,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Postgres, Row, Transaction};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferAllocationMemberCommand {
    pub bill_id: i64,
    pub account_id: i64,
    pub role: AllocationRole,
    pub amount_minor_units: i64,
    pub expected_bill_version: i64,
    pub expected_account_version: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferAllocationCommand {
    pub operation_id: String,
    pub members: Vec<TransferAllocationMemberCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settlement: Option<TransferSettlementCommand>,
}

pub(super) fn role_name(role: AllocationRole) -> &'static str {
    match role {
        AllocationRole::Outgoing => "outgoing",
        AllocationRole::Incoming => "incoming",
    }
}

pub(super) async fn read_group_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    user: i64,
    id: i64,
) -> MatchingResult<Value> {
    sqlx::query_scalar(&format!("SELECT {RELATION_JSON} FROM import_decision_groups g WHERE g.id=$1 AND g.user_id=$2 AND g.group_type='ledger_transfer'"))
        .bind(id).bind(user).fetch_optional(&mut **tx).await.map_err(DbError::from)?
        .ok_or_else(||MatchingRuntimeError::NotFound("Transfer allocation not found".into()))
}

pub async fn accept_postgres_transfer_allocation(
    pool: &PostgresPool,
    user: UserId,
    command: &TransferAllocationCommand,
) -> MatchingResult<Value> {
    if let Some(settlement) = &command.settlement {
        return accept_settlement(pool, user, command, settlement).await;
    }
    let user = i64::try_from(user.get())
        .map_err(|_| MatchingRuntimeError::BadRequest("Invalid user".into()))?;
    let mut command = command.clone();
    command.operation_id = command.operation_id.trim().to_string();
    command.members.sort_by_key(|member| member.bill_id);
    if command.operation_id.is_empty()
        || command.operation_id.len() > 128
        || !(2..=20).contains(&command.members.len())
        || command.members.iter().any(|member| {
            member.bill_id <= 0
                || member.account_id <= 0
                || member.amount_minor_units <= 0
                || member.expected_bill_version <= 0
                || member.expected_account_version <= 0
        })
        || command
            .members
            .windows(2)
            .any(|pair| pair[0].bill_id == pair[1].bill_id)
    {
        return Err(MatchingRuntimeError::BadRequest(
            "Invalid transfer allocation request".into(),
        ));
    }
    let ids: Vec<i64> = command
        .members
        .iter()
        .map(|member| member.bill_id)
        .collect();
    let request = json!(command);
    let key = format!("allocation:{}", command.operation_id);
    let mut tx = pool.begin().await.map_err(DbError::from)?;
    let locked =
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
        if payload["schemaVersion"] != 2
            || payload["kind"] != "allocation"
            || payload["request"] != request
        {
            return Err(MatchingRuntimeError::Conflict(
                "Allocation operation was already used for different evidence".into(),
            ));
        }
        let group =
            read_group_on_tx(&mut tx, user, prior.try_get("id").map_err(DbError::from)?).await?;
        return Ok(json!({"group":group,"replayed":true}));
    }
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM bills WHERE user_id=$1 AND id=ANY($2) AND NOT is_deleted",
    )
    .bind(user)
    .bind(&ids)
    .fetch_one(&mut *tx)
    .await
    .map_err(DbError::from)?;
    if locked.len() != ids.len() || usize::try_from(active).ok() != Some(ids.len()) {
        return Err(MatchingRuntimeError::NotFound(
            "Allocation bill not found".into(),
        ));
    }
    let evidence = load_ledger_members_on_tx(&mut tx, user, &ids).await?;
    let reservations = reservations_on_tx(&mut tx, user, &ids, &evidence).await?;
    let mut legs = Vec::new();
    let mut snapshots = Vec::new();
    for member in &command.members {
        let (leg, snapshot) = build_member_snapshot(member, &evidence, &reservations)?;
        legs.push(leg);
        snapshots.push(snapshot);
    }
    let validated = validate_allocation(&legs)
        .map_err(|message| MatchingRuntimeError::Conflict(message.into()))?;
    for (snapshot, member) in snapshots.iter_mut().zip(&validated.members) {
        snapshot["remainingMinorUnits"] = json!(member.remaining_minor_units);
    }
    let payload = json!({"schemaVersion":2,"kind":"allocation","allocationKind":validated.kind,"currency":validated.currency,"totalMinorUnits":validated.total_minor_units,"members":snapshots,"request":request});
    let relation = insert_allocation_on_tx(&mut tx, user, &key, &payload, &ids, &snapshots).await?;
    tx.commit().await.map_err(DbError::from)?;
    Ok(json!({"group":relation,"replayed":false}))
}

pub(super) fn build_member_snapshot(
    member: &TransferAllocationMemberCommand,
    evidence: &[Value],
    reservations: &Reservations,
) -> MatchingResult<(AllocationLeg, Value)> {
    let role = role_name(member.role);
    let actual = evidence
        .iter()
        .find(|actual| {
            actual["billId"] == member.bill_id
                && actual["accountId"] == member.account_id
                && actual["role"] == role
        })
        .ok_or_else(|| {
            MatchingRuntimeError::Conflict("Requested ledger leg is unavailable".into())
        })?;
    if actual["billVersion"] != member.expected_bill_version
        || actual["accountVersion"] != member.expected_account_version
        || actual["accountActive"] != true
        || actual["currencyConsistent"] != true
    {
        return Err(MatchingRuntimeError::Conflict(
            "Allocation evidence changed; refresh required".into(),
        ));
    }
    let capacity = actual["amountMinorUnits"]
        .as_i64()
        .and_then(i64::checked_abs)
        .filter(|amount| *amount > 0)
        .ok_or_else(|| {
            MatchingRuntimeError::Conflict("Allocation capacity is unavailable".into())
        })?;
    let currency = actual["currency"].as_str().ok_or_else(|| {
        MatchingRuntimeError::Conflict("Allocation currency is unavailable".into())
    })?;
    let leg = AllocationLeg {
        bill_id: member.bill_id,
        account_id: member.account_id,
        role: member.role,
        currency: currency.into(),
        capacity_minor_units: capacity,
        reserved_minor_units: reservations.for_leg(
            member.bill_id,
            member.account_id,
            role,
            capacity,
        ),
        amount_minor_units: member.amount_minor_units,
    };
    let mut snapshot = actual.clone();
    snapshot["capacityMinorUnits"] = json!(capacity);
    snapshot["allocatedMinorUnits"] = json!(member.amount_minor_units);
    snapshot["amountMinorUnits"] = json!(if member.role == AllocationRole::Outgoing {
        -member.amount_minor_units
    } else {
        member.amount_minor_units
    });
    Ok((leg, snapshot))
}

/// Caller owns the bill/account locks and policy validation; all relation members and audit share its transaction.
pub(super) async fn insert_allocation_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    user: i64,
    key: &str,
    payload: &Value,
    ids: &[i64],
    snapshots: &[Value],
) -> MatchingResult<Value> {
    let group:Option<i64>=sqlx::query_scalar("INSERT INTO import_decision_groups(user_id,session_id,group_type,group_key,decision_status,signal_payload) VALUES($1,NULL,'ledger_transfer',$2,'accepted',$3) ON CONFLICT(user_id,group_key) WHERE group_type='ledger_transfer' DO NOTHING RETURNING id")
        .bind(user).bind(key).bind(payload).fetch_optional(&mut **tx).await.map_err(DbError::from)?;
    let group = group.ok_or_else(|| {
        MatchingRuntimeError::Conflict("Allocation operation changed concurrently".into())
    })?;
    for snapshot in snapshots {
        sqlx::query("INSERT INTO import_decision_group_members(group_id,history_bill_id,member_role,metadata) VALUES($1,$2,$3,$4)")
            .bind(group).bind(snapshot["billId"].as_i64()).bind(snapshot["role"].as_str())
            .bind(json!({"bill_version":snapshot["billVersion"],"account_id":snapshot["accountId"],"account_version":snapshot["accountVersion"],"currency":snapshot["currency"],"allocated_minor_units":snapshot["allocatedMinorUnits"]}))
            .execute(&mut **tx).await.map_err(DbError::from)?;
    }
    let relation = read_group_on_tx(tx, user, group).await?;
    record_pair_event_on_tx(
        tx,
        user,
        None,
        "accept",
        json!({"memberBillIds":ids,"group":relation}),
    )
    .await?;
    Ok(relation)
}
