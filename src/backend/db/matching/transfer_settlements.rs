use super::transfer_allocation_capacity::reservations_on_tx;
use super::transfer_allocations::{
    build_member_snapshot, insert_allocation_on_tx, read_group_on_tx, TransferAllocationCommand,
    TransferAllocationMemberCommand,
};
use super::transfer_relations::load_ledger_members_on_tx;
use super::{MatchingResult, MatchingRuntimeError};
use crate::{DbError, PostgresPool};
use bill_analyser_core::{
    matching::{
        allocation::AllocationRole,
        settlement::{validate_transfer_settlement, TransferSettlementEvidence},
    },
    UserId,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferSettlementCommand {
    pub evidence: TransferSettlementEvidence,
    #[serde(default)]
    pub external_fees: Vec<TransferAllocationMemberCommand>,
}

pub(super) async fn accept_settlement(
    pool: &PostgresPool,
    user: UserId,
    request: &TransferAllocationCommand,
    settlement: &TransferSettlementCommand,
) -> MatchingResult<Value> {
    let user = i64::try_from(user.get())
        .map_err(|_| MatchingRuntimeError::BadRequest("Invalid user".into()))?;
    let mut command = request.clone();
    let mut settlement = settlement.clone();
    command.operation_id = command.operation_id.trim().into();
    let order = |m: &TransferAllocationMemberCommand| {
        (m.bill_id, m.account_id, m.role == AllocationRole::Incoming)
    };
    command.members.sort_by_key(order);
    settlement.external_fees.sort_by_key(order);
    command.settlement = Some(settlement.clone());
    let all: Vec<_> = command
        .members
        .iter()
        .chain(&settlement.external_fees)
        .collect();
    if command.operation_id.is_empty()
        || command.operation_id.len() > 128
        || command.members.len() < 2
        || all.len() > 20
        || all.iter().any(|m| {
            m.bill_id <= 0
                || m.account_id <= 0
                || m.amount_minor_units <= 0
                || m.expected_bill_version <= 0
                || m.expected_account_version <= 0
        })
    {
        return Err(MatchingRuntimeError::BadRequest(
            "Invalid transfer settlement request".into(),
        ));
    }
    let ids: Vec<i64> = all
        .iter()
        .map(|m| m.bill_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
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
        if payload["schemaVersion"] != 4
            || payload["kind"] != "settlement"
            || payload["request"] != request
        {
            return Err(MatchingRuntimeError::Conflict(
                "Settlement operation already used for different evidence".into(),
            ));
        }
        return Ok(
            json!({"group":read_group_on_tx(&mut tx,user,prior.try_get("id").map_err(DbError::from)?).await?,"replayed":true}),
        );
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
            "Settlement bill not found".into(),
        ));
    }
    let actual = load_ledger_members_on_tx(&mut tx, user, &ids).await?;
    let reservations = reservations_on_tx(&mut tx, user, &ids, &actual).await?;
    let mut principal = Vec::new();
    let mut fees = Vec::new();
    let mut snapshots = Vec::new();
    for (index, member) in all.iter().enumerate() {
        let (leg, mut snapshot) = build_member_snapshot(member, &actual, &reservations)?;
        let fee = index >= command.members.len();
        if fee && snapshot["transactionType"] != 3 {
            return Err(MatchingRuntimeError::Conflict(
                "A separate fee must reference an actual expense bill".into(),
            ));
        }
        snapshot["fee"] = json!(fee);
        if fee {
            fees.push(leg);
        } else {
            principal.push(leg);
        }
        snapshots.push(snapshot);
    }
    let validated =
        validate_transfer_settlement(&principal, &fees, &settlement.evidence).map_err(|error| {
            if error.contains("capacity") {
                MatchingRuntimeError::Conflict(error.into())
            } else {
                MatchingRuntimeError::BadRequest(error.into())
            }
        })?;
    if validated.source_currency != validated.target_currency
        && snapshots.iter().any(|m| {
            m["fee"] == false
                && m["destinationLeg"] == true
                && m["destinationAmountExplicit"] != true
        })
    {
        return Err(MatchingRuntimeError::Conflict(
            "Cross-currency transfer requires an explicit original destination amount".into(),
        ));
    }
    for (snapshot, member) in snapshots
        .iter_mut()
        .zip(validated.members.iter().chain(&validated.fees))
    {
        snapshot["remainingMinorUnits"] = json!(member.remaining_minor_units);
    }
    let payload = json!({"schemaVersion":4,"kind":"settlement","settlement":validated,"members":snapshots,"request":request});
    let group = insert_allocation_on_tx(&mut tx, user, &key, &payload, &ids, &snapshots).await?;
    tx.commit().await.map_err(DbError::from)?;
    Ok(json!({"group":group,"replayed":false}))
}
