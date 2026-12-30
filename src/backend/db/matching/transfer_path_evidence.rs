use super::transfer_allocations::read_group_on_tx;
use super::transfer_relations::load_ledger_members_on_tx;
use super::{MatchingResult, MatchingRuntimeError};
use crate::DbError;
use bill_analyser_core::matching::{
    allocation::AllocationRole,
    transfer_path::{TransferPathHop, TransferPathHopKind, TransferPathLeg},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferPathSelection {
    pub kind: TransferPathHopKind,
    pub id: i64,
    pub expected_evidence: Value,
}

pub(super) fn conflict(message: &str) -> MatchingRuntimeError {
    MatchingRuntimeError::Conflict(message.into())
}

pub(super) async fn evidence_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    user: i64,
    kind: TransferPathHopKind,
    id: i64,
) -> MatchingResult<Value> {
    let mut settlement = None;
    let (version, mut members) = match kind {
        TransferPathHopKind::Bill => {
            let version:Option<i64>=sqlx::query_scalar("SELECT version FROM bills WHERE user_id=$1 AND id=$2 AND NOT is_deleted AND transaction_type IN ('transfer','转账')")
                .bind(user).bind(id).fetch_optional(&mut **tx).await.map_err(DbError::from)?;
            let version = version
                .ok_or_else(|| conflict("A direct path hop requires an active transfer bill"))?;
            (version, load_ledger_members_on_tx(tx, user, &[id]).await?)
        }
        TransferPathHopKind::Group => {
            let group = read_group_on_tx(tx, user, id).await?;
            if group["status"] != "accepted"
                || group["stale"] != false
                || !((group["schemaVersion"] == 1 && group["kind"] == "one_to_one")
                    || (group["schemaVersion"] == 2 && group["kind"] == "allocation")
                    || (group["schemaVersion"] == 4 && group["kind"] == "settlement"))
            {
                return Err(conflict(
                    "Path requires a current confirmed transfer relation",
                ));
            }
            if group["schemaVersion"] == 4 {
                settlement = Some(group["request"]["settlement"]["evidence"].clone());
            }
            (
                group["groupVersion"]
                    .as_i64()
                    .ok_or_else(|| conflict("Missing relation version"))?,
                group["members"]
                    .as_array()
                    .ok_or_else(|| conflict("Missing relation members"))?
                    .clone(),
            )
        }
    };
    if !(2..=20).contains(&members.len()) {
        return Err(conflict("Invalid path member count"));
    }
    let ids: Vec<i64> = members
        .iter()
        .filter_map(|m| m["billId"].as_i64())
        .collect();
    let dates=sqlx::query("SELECT id,(extract(epoch FROM occurred_at)*1000000)::bigint AS time FROM bills WHERE user_id=$1 AND id=ANY($2) AND NOT is_deleted")
        .bind(user).bind(&ids).fetch_all(&mut **tx).await.map_err(DbError::from)?;
    let mut times = BTreeMap::new();
    for row in dates {
        times.insert(
            row.try_get::<i64, _>("id").map_err(DbError::from)?,
            row.try_get::<i64, _>("time").map_err(DbError::from)?,
        );
    }
    for member in &mut members {
        let id = member["billId"]
            .as_i64()
            .ok_or_else(|| conflict("Missing ledger identity"))?;
        let time = times
            .get(&id)
            .ok_or_else(|| conflict("Missing path source bill"))?;
        if member["accountActive"] != true || member["currencyConsistent"] != true {
            return Err(conflict("Path ledger evidence is not current"));
        }
        member["occurredAt"] = json!(time);
    }
    let mut evidence = json!({"version":version,"members":members});
    if let Some(settlement) = settlement {
        evidence["settlement"] = settlement;
    }
    Ok(evidence)
}

pub(super) fn projection_hop(selection: &TransferPathSelection) -> MatchingResult<TransferPathHop> {
    let members = selection.expected_evidence["members"]
        .as_array()
        .ok_or_else(|| conflict("Missing path members"))?;
    let mut legs = Vec::new();
    let mut fees = Vec::new();
    for member in members {
        let number = |key: &str| {
            member[key]
                .as_i64()
                .ok_or_else(|| conflict("Invalid path ledger amount or identity"))
        };
        let amount = number("amountMinorUnits")?
            .checked_abs()
            .ok_or_else(|| conflict("Path amount overflow"))?;
        let leg = TransferPathLeg {
            bill_id: number("billId")?,
            account_id: number("accountId")?,
            role: match member["role"].as_str() {
                Some("outgoing") => AllocationRole::Outgoing,
                Some("incoming") => AllocationRole::Incoming,
                _ => return Err(conflict("Invalid path role")),
            },
            amount_minor_units: amount,
            capacity_minor_units: member["capacityMinorUnits"].as_i64().unwrap_or(amount),
            currency: member["currency"]
                .as_str()
                .ok_or_else(|| conflict("Missing path currency"))?
                .into(),
            occurred_at: number("occurredAt")?,
        };
        if member["fee"] == true {
            fees.push(leg);
        } else {
            legs.push(leg);
        }
    }
    Ok(TransferPathHop {
        kind: selection.kind,
        id: selection.id,
        legs,
        fees,
        settlement: selection
            .expected_evidence
            .get("settlement")
            .map(|value| {
                serde_json::from_value(value.clone())
                    .map_err(|_| conflict("Invalid path settlement evidence"))
            })
            .transpose()?,
    })
}
