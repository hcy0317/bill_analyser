use super::allocation::{validate_allocation, AllocationLeg, AllocationRole};
use super::settlement::{validate_transfer_settlement, TransferSettlementEvidence};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferPathHopKind {
    Bill,
    Group,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferPathLeg {
    pub bill_id: i64,
    pub account_id: i64,
    pub role: AllocationRole,
    pub amount_minor_units: i64,
    pub capacity_minor_units: i64,
    pub currency: String,
    pub occurred_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferPathHop {
    pub kind: TransferPathHopKind,
    pub id: i64,
    pub legs: Vec<TransferPathLeg>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settlement: Option<TransferSettlementEvidence>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fees: Vec<TransferPathLeg>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferPathAccount {
    pub account_id: i64,
    pub currency: String,
    /// Cash in this selected path that has not been linked onward, not an account balance.
    pub unlinked_minor_units: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferPathProjection {
    pub currency: Option<String>,
    pub root_amount_minor_units: Option<i64>,
    pub hops: Vec<TransferPathHop>,
    pub accounts: Vec<TransferPathAccount>,
}

/// Validates a manually selected path without inventing ledger movements or unique lineage.
pub fn project_transfer_path(
    hops: &[TransferPathHop],
) -> Result<TransferPathProjection, &'static str> {
    if !(2..=20).contains(&hops.len()) {
        return Err("A path requires between 2 and 20 hops");
    }
    let mut identities = BTreeSet::new();
    let mut usage = BTreeMap::<(i64, i64, bool), (i64, i64, i64)>::new();
    let mut currencies = BTreeSet::new();
    let mut account_currencies = BTreeMap::new();
    let mut root_amount = 0;
    for (index, hop) in hops.iter().enumerate() {
        if hop.id <= 0 || !identities.insert((hop.kind, hop.id)) {
            return Err("Path hop identities must be positive and distinct");
        }
        if hop.kind == TransferPathHopKind::Bill
            && (hop.legs.len() != 2
                || hop.legs.iter().any(|leg| leg.bill_id != hop.id)
                || hop.settlement.is_some()
                || !hop.fees.is_empty())
        {
            return Err("A direct bill hop requires its own two ledger legs");
        }
        let legs: Vec<_> = hop
            .legs
            .iter()
            .enumerate()
            .map(|(position, leg)| AllocationLeg {
                // A direct Transfer bill owns two legs, whereas an allocation owns distinct bills.
                bill_id: if hop.kind == TransferPathHopKind::Bill {
                    position as i64 + 1
                } else {
                    leg.bill_id
                },
                account_id: leg.account_id,
                role: leg.role,
                currency: leg.currency.clone(),
                capacity_minor_units: leg.capacity_minor_units,
                reserved_minor_units: 0,
                amount_minor_units: leg.amount_minor_units,
            })
            .collect();
        let total = if let Some(evidence) = &hop.settlement {
            let fees: Vec<_> = hop
                .fees
                .iter()
                .map(|leg| AllocationLeg {
                    bill_id: leg.bill_id,
                    account_id: leg.account_id,
                    role: leg.role,
                    currency: leg.currency.clone(),
                    capacity_minor_units: leg.capacity_minor_units,
                    reserved_minor_units: 0,
                    amount_minor_units: leg.amount_minor_units,
                })
                .collect();
            validate_transfer_settlement(&legs, &fees, evidence)?.source_amount_minor_units
        } else {
            if !hop.fees.is_empty() {
                return Err("Separate fees require settlement evidence");
            }
            validate_allocation(&legs)?.total_minor_units
        };
        if index == 0 {
            root_amount = total;
        }
        let latest_outgoing = hop
            .legs
            .iter()
            .filter(|leg| leg.role == AllocationRole::Outgoing)
            .map(|leg| leg.occurred_at)
            .max()
            .ok_or("Missing outgoing leg")?;
        if hop
            .legs
            .iter()
            .any(|leg| leg.role == AllocationRole::Incoming && leg.occurred_at < latest_outgoing)
        {
            return Err("A receipt cannot precede its outgoing evidence");
        }
        for leg in hop.legs.iter().chain(&hop.fees) {
            currencies.insert(leg.currency.clone());
            if account_currencies
                .insert(leg.account_id, leg.currency.clone())
                .is_some_and(|prior| prior != leg.currency)
            {
                return Err("Path account currencies must agree");
            }
            let key = (
                leg.bill_id,
                leg.account_id,
                leg.role == AllocationRole::Incoming,
            );
            let entry = usage
                .entry(key)
                .or_insert((0, leg.capacity_minor_units, leg.occurred_at));
            if entry.1 != leg.capacity_minor_units || entry.2 != leg.occurred_at {
                return Err("Repeated ledger leg has inconsistent capacity or time");
            }
            entry.0 = entry
                .0
                .checked_add(leg.amount_minor_units)
                .filter(|amount| *amount <= entry.1)
                .ok_or("Path exceeds ledger leg capacity")?;
        }
    }
    // Receipts become spendable only at their actual time and only after their preceding hop.
    let mut receipts = BTreeMap::<i64, Vec<(i64, i64)>>::new();
    for (index, hop) in hops.iter().enumerate() {
        for leg in hop
            .legs
            .iter()
            .filter(|leg| leg.role == AllocationRole::Outgoing)
        {
            let available = receipts.entry(leg.account_id).or_default();
            if index == 0 {
                continue;
            }
            let mut remaining = leg.amount_minor_units;
            available.sort_by_key(|(time, _)| *time);
            for (_, amount) in available
                .iter_mut()
                .filter(|(time, _)| *time <= leg.occurred_at)
            {
                let consumed = remaining.min(*amount);
                *amount -= consumed;
                remaining -= consumed;
            }
            if remaining != 0 {
                return Err("Missing or insufficient preceding cash receipt");
            }
        }
        for leg in hop
            .legs
            .iter()
            .filter(|leg| leg.role == AllocationRole::Incoming)
        {
            receipts
                .entry(leg.account_id)
                .or_default()
                .push((leg.occurred_at, leg.amount_minor_units));
        }
    }
    let accounts = receipts
        .into_iter()
        .map(|(account_id, receipts)| {
            let unlinked_minor_units = receipts
                .into_iter()
                .try_fold(0_i64, |sum, (_, amount)| sum.checked_add(amount))
                .ok_or("Path residual overflow")?;
            Ok(TransferPathAccount {
                account_id,
                currency: account_currencies[&account_id].clone(),
                unlinked_minor_units,
            })
        })
        .collect::<Result<Vec<_>, &'static str>>()?;
    Ok(TransferPathProjection {
        currency: (currencies.len() == 1).then(|| currencies.into_iter().next().unwrap()),
        root_amount_minor_units: (account_currencies.values().collect::<BTreeSet<_>>().len() == 1)
            .then_some(root_amount),
        hops: hops.to_vec(),
        accounts,
    })
}
