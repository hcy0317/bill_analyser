use super::transfer_relations::RELATION_JSON;
use super::{MatchingResult, MatchingRuntimeError};
use crate::DbError;
use serde_json::Value;
use sqlx::{Postgres, Row, Transaction};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Reservations {
    fully_reserved_bills: BTreeSet<i64>,
    amounts: BTreeMap<(i64, i64, String), i64>,
}

impl Reservations {
    pub(super) fn for_leg(&self, bill: i64, account: i64, role: &str, capacity: i64) -> i64 {
        if self.fully_reserved_bills.contains(&bill) {
            capacity
        } else {
            self.amounts
                .get(&(bill, account, role.to_string()))
                .copied()
                .unwrap_or(0)
        }
    }
}

pub(super) async fn reservations_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    user: i64,
    bills: &[i64],
    current_members: &[Value],
) -> MatchingResult<Reservations> {
    let pairs=sqlx::query("SELECT left_bill_id,right_bill_id FROM matching_pairs WHERE user_id=$1 AND status='active' AND (left_bill_id=ANY($2) OR right_bill_id=ANY($2))")
        .bind(user).bind(bills).fetch_all(&mut **tx).await.map_err(DbError::from)?;
    let mut result = Reservations {
        fully_reserved_bills: BTreeSet::new(),
        amounts: BTreeMap::new(),
    };
    for pair in pairs {
        result
            .fully_reserved_bills
            .insert(pair.try_get("left_bill_id").map_err(DbError::from)?);
        result
            .fully_reserved_bills
            .insert(pair.try_get("right_bill_id").map_err(DbError::from)?);
    }
    let groups:Vec<Value>=sqlx::query_scalar(&format!("SELECT {RELATION_JSON} FROM import_decision_groups g WHERE g.user_id=$1 AND g.group_type='ledger_transfer' AND g.decision_status='accepted' AND EXISTS(SELECT 1 FROM import_decision_group_members m WHERE m.group_id=g.id AND m.history_bill_id=ANY($2))"))
        .bind(user).bind(bills).fetch_all(&mut **tx).await.map_err(DbError::from)?;
    for group in groups {
        if group["schemaVersion"] == 1 {
            continue;
        } // Its active compatibility pair reserves full capacity.
        let path = group["schemaVersion"] == 3 && group["kind"] == "path";
        let settlement = group["schemaVersion"] == 4 && group["kind"] == "settlement";
        if !path && !settlement && (group["schemaVersion"] != 2 || group["kind"] != "allocation") {
            return Err(MatchingRuntimeError::Conflict(
                "An existing relation requires a newer writer".into(),
            ));
        }
        let members = group["members"]
            .as_array()
            .ok_or_else(|| MatchingRuntimeError::Conflict("Invalid existing allocation".into()))?;
        for member in members {
            // Child groups already own their allocation. Referencing them is not a second claim.
            if path && member["pathGroupId"].as_i64().is_some() {
                continue;
            }
            let invalid =
                || MatchingRuntimeError::Conflict("Invalid existing allocation member".into());
            let bill = member["billId"]
                .as_i64()
                .filter(|id| *id > 0)
                .ok_or_else(invalid)?;
            let account = member["accountId"]
                .as_i64()
                .filter(|id| *id > 0)
                .ok_or_else(invalid)?;
            let role = member["role"]
                .as_str()
                .filter(|role| matches!(*role, "outgoing" | "incoming"))
                .ok_or_else(invalid)?;
            let amount = member["allocatedMinorUnits"]
                .as_i64()
                .filter(|amount| *amount > 0)
                .ok_or_else(invalid)?;
            // A changed currency, direction, amount or account invalidates remaining capacity,
            // but context reads still expose the stale group so it can be explicitly released.
            if bills.contains(&bill)
                && (group["stale"] == true
                    || !current_members.iter().any(|current| {
                        current["billId"] == bill
                            && current["accountId"] == account
                            && current["role"] == role
                            && current["billVersion"] == member["billVersion"]
                            && current["accountVersion"] == member["accountVersion"]
                            && current["currency"] == member["currency"]
                            && current["accountActive"] == true
                            && current["amountMinorUnits"]
                                .as_i64()
                                .and_then(i64::checked_abs)
                                == member["capacityMinorUnits"].as_i64()
                    }))
            {
                result.fully_reserved_bills.insert(bill);
            }
            let reserved = result
                .amounts
                .entry((bill, account, role.to_string()))
                .or_default();
            *reserved = reserved.checked_add(amount).ok_or_else(invalid)?;
        }
    }
    Ok(result)
}

pub(super) async fn ensure_no_allocations_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    user: i64,
    bills: &[i64],
) -> MatchingResult<()> {
    let occupied:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM import_decision_groups g JOIN import_decision_group_members m ON m.group_id=g.id WHERE g.user_id=$1 AND g.group_type='ledger_transfer' AND g.decision_status='accepted' AND g.signal_payload->>'schemaVersion' IS DISTINCT FROM '1' AND m.history_bill_id=ANY($2))")
        .bind(user).bind(bills).fetch_one(&mut **tx).await.map_err(DbError::from)?;
    if occupied {
        return Err(MatchingRuntimeError::Conflict(
            "A bill already has transfer allocations".into(),
        ));
    }
    Ok(())
}
