use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllocationRole {
    Outgoing,
    Incoming,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocationLeg {
    pub bill_id: i64,
    pub account_id: i64,
    pub role: AllocationRole,
    pub currency: String,
    pub capacity_minor_units: i64,
    pub reserved_minor_units: i64,
    pub amount_minor_units: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AllocatedMember {
    pub bill_id: i64,
    pub account_id: i64,
    pub role: AllocationRole,
    pub amount_minor_units: i64,
    pub remaining_minor_units: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidatedAllocation {
    pub kind: &'static str,
    pub currency: String,
    pub total_minor_units: i64,
    pub members: Vec<AllocatedMember>,
}

/// Allocations describe existing cash movements; this policy creates no ledger effects.
pub fn validate_allocation(legs: &[AllocationLeg]) -> Result<ValidatedAllocation, &'static str> {
    if !(2..=20).contains(&legs.len()) {
        return Err("An allocation requires between 2 and 20 distinct bills");
    }
    let currency = &legs[0].currency;
    if currency.len() != 3 || !currency.bytes().all(|byte| byte.is_ascii_uppercase()) {
        return Err("An explicit canonical currency is required");
    }
    let mut bills = BTreeSet::new();
    let mut outgoing_accounts = BTreeSet::new();
    let mut incoming_accounts = BTreeSet::new();
    let mut totals = [0_i64; 2];
    let mut counts = [0_usize; 2];
    let mut members = Vec::with_capacity(legs.len());
    for leg in legs {
        if leg.bill_id <= 0 || leg.account_id <= 0 || !bills.insert(leg.bill_id) {
            return Err("Allocation identities must be positive and bills must be distinct");
        }
        if &leg.currency != currency {
            return Err("Cross-currency allocations require separate exchange evidence");
        }
        if leg.capacity_minor_units <= 0
            || leg.reserved_minor_units < 0
            || leg.amount_minor_units <= 0
        {
            return Err("Allocation amounts and capacities must be positive minor units");
        }
        let remaining = leg
            .capacity_minor_units
            .checked_sub(leg.reserved_minor_units)
            .and_then(|available| available.checked_sub(leg.amount_minor_units))
            .filter(|remaining| *remaining >= 0)
            .ok_or("Allocation exceeds the remaining capacity")?;
        let side = match leg.role {
            AllocationRole::Outgoing => {
                outgoing_accounts.insert(leg.account_id);
                0
            }
            AllocationRole::Incoming => {
                incoming_accounts.insert(leg.account_id);
                1
            }
        };
        totals[side] = totals[side]
            .checked_add(leg.amount_minor_units)
            .ok_or("Allocation total overflow")?;
        counts[side] += 1;
        members.push(AllocatedMember {
            bill_id: leg.bill_id,
            account_id: leg.account_id,
            role: leg.role,
            amount_minor_units: leg.amount_minor_units,
            remaining_minor_units: remaining,
        });
    }
    if counts[0] == 0 || counts[1] == 0 || (counts[0] > 1 && counts[1] > 1) {
        return Err("Only one-to-one, split or merge allocations are supported");
    }
    if !outgoing_accounts.is_disjoint(&incoming_accounts) {
        return Err("A transfer allocation must move money between different accounts");
    }
    if totals[0] != totals[1] {
        return Err("Outgoing and incoming allocated amounts must balance exactly");
    }
    members.sort_by_key(|member| member.bill_id);
    Ok(ValidatedAllocation {
        kind: if counts[0] > 1 {
            "merge"
        } else if counts[1] > 1 {
            "split"
        } else {
            "one_to_one"
        },
        currency: currency.clone(),
        total_minor_units: totals[0],
        members,
    })
}
