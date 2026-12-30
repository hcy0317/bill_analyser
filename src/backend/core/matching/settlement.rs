use super::allocation::{AllocatedMember, AllocationLeg, AllocationRole};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferFxEvidence {
    /// Destination currency units per source currency unit; never a floating-point amount.
    pub rate: String,
    pub source: String,
    pub effective_date: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransferSettlementEvidence {
    #[serde(default)]
    pub included_fee_minor_units: i64,
    #[serde(default)]
    pub fee_source: String,
    #[serde(default)]
    pub fx: Option<TransferFxEvidence>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidatedTransferSettlement {
    pub source_currency: String,
    pub target_currency: String,
    pub source_amount_minor_units: i64,
    pub target_amount_minor_units: i64,
    pub included_fee_minor_units: i64,
    pub fee_source: String,
    pub fx: Option<TransferFxEvidence>,
    pub members: Vec<AllocatedMember>,
    pub fees: Vec<AllocatedMember>,
    /// Actual gross outgoing cash plus separately posted fees, kept in their native currencies.
    pub total_paid_by_currency: BTreeMap<String, i64>,
}

fn valid_source(source: &str) -> bool {
    !source.trim().is_empty() && source.len() <= 500 && !source.chars().any(char::is_control)
}

fn member(leg: &AllocationLeg) -> Result<AllocatedMember, &'static str> {
    if leg.bill_id <= 0
        || leg.account_id <= 0
        || leg.capacity_minor_units <= 0
        || leg.reserved_minor_units < 0
        || leg.amount_minor_units <= 0
        || leg.currency.len() != 3
        || !leg.currency.bytes().all(|byte| byte.is_ascii_uppercase())
    {
        return Err("Invalid settlement identity, currency or minor-unit amount");
    }
    let remaining = leg
        .capacity_minor_units
        .checked_sub(leg.reserved_minor_units)
        .and_then(|amount| amount.checked_sub(leg.amount_minor_units))
        .filter(|amount| *amount >= 0)
        .ok_or("Settlement exceeds remaining capacity")?;
    Ok(AllocatedMember {
        bill_id: leg.bill_id,
        account_id: leg.account_id,
        role: leg.role,
        amount_minor_units: leg.amount_minor_units,
        remaining_minor_units: remaining,
    })
}

/// Exact decimal FX arithmetic over Bill Analyser's fixed 1/100 major-unit (`amount_cents`) ledger.
/// Returns `(min_expected, max_expected)`: exact `(q, q)` when evenly divisible, or
/// `(floor, ceil)` when fractional so institution truncation and half-up rounding both reconcile.
fn converted_minor_units(
    amount: i64,
    proof: &TransferFxEvidence,
) -> Result<(i64, i64), &'static str> {
    if !valid_source(&proof.source)
        || NaiveDate::parse_from_str(&proof.effective_date, "%Y-%m-%d")
            .ok()
            .is_none_or(|date| date.to_string() != proof.effective_date)
    {
        return Err("FX requires an explicit source and canonical historical evidence date");
    }
    let rate = proof.rate.trim();
    let (whole, fraction) = rate.split_once('.').unwrap_or((rate, ""));
    if rate.len() > 32
        || whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || fraction.len() > 12
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("FX rate must be a positive decimal with at most twelve fractional digits");
    }
    let denominator = 10_i128.pow(fraction.len() as u32);
    let whole = whole.parse::<i128>().map_err(|_| "FX rate overflow")?;
    let fraction = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<i128>().map_err(|_| "Invalid FX rate")?
    };
    let numerator = whole
        .checked_mul(denominator)
        .and_then(|value| value.checked_add(fraction))
        .filter(|value| *value > 0)
        .ok_or("FX rate must be positive and bounded")?;
    let product = i128::from(amount)
        .checked_mul(numerator)
        .ok_or("FX amount overflow")?;
    let quotient = product / denominator;
    let remainder = product % denominator;
    let min_expected = i64::try_from(quotient).map_err(|_| "Converted amount overflow")?;
    let max_expected = if remainder == 0 {
        min_expected
    } else {
        i64::try_from(quotient.checked_add(1).ok_or("Converted amount overflow")?)
            .map_err(|_| "Converted amount overflow")?
    };
    Ok((min_expected, max_expected))
}

/// Describes already recorded cash and explicit fee/FX evidence. It never posts another fee.
pub fn validate_transfer_settlement(
    principal: &[AllocationLeg],
    external_fees: &[AllocationLeg],
    evidence: &TransferSettlementEvidence,
) -> Result<ValidatedTransferSettlement, &'static str> {
    if principal.len() < 2
        || principal.len() + external_fees.len() > 20
        || evidence.included_fee_minor_units < 0
    {
        return Err("Settlement requires two to twenty legs and nonnegative included fees");
    }
    if (evidence.included_fee_minor_units > 0 || !external_fees.is_empty())
        && !valid_source(&evidence.fee_source)
    {
        return Err("Actual fees require an explicit statement or user evidence source");
    }
    let mut identities = BTreeSet::new();
    let mut principal_bills = BTreeSet::new();
    let mut accounts = [BTreeSet::new(), BTreeSet::new()];
    let mut currencies = [None, None];
    let mut counts = [0, 0];
    let mut totals = [0_i64, 0];
    let mut members = Vec::new();
    for leg in principal {
        let side = usize::from(leg.role == AllocationRole::Incoming);
        if !identities.insert((leg.bill_id, side)) {
            return Err("Duplicate settlement ledger leg");
        }
        principal_bills.insert(leg.bill_id);
        accounts[side].insert(leg.account_id);
        counts[side] += 1;
        members.push(member(leg)?);
        if currencies[side].is_some_and(|currency| currency != &leg.currency) {
            return Err("Each settlement side must use one explicit currency");
        }
        currencies[side] = Some(&leg.currency);
        totals[side] = totals[side]
            .checked_add(leg.amount_minor_units)
            .ok_or("Settlement total overflow")?;
    }
    if counts[0] == 0
        || counts[1] == 0
        || (counts[0] > 1 && counts[1] > 1)
        || !accounts[0].is_disjoint(&accounts[1])
    {
        return Err("Settlement must be one-to-one, split or merge between different accounts");
    }
    let source_currency = currencies[0].ok_or("Missing source currency")?;
    let target_currency = currencies[1].ok_or("Missing target currency")?;
    let net = totals[0]
        .checked_sub(evidence.included_fee_minor_units)
        .filter(|amount| *amount > 0)
        .ok_or("Included fees must be less than the actual outgoing amount")?;
    let (min_expected, max_expected) = if source_currency == target_currency {
        if evidence.fx.is_some() {
            return Err("Same-currency transfers do not use FX evidence");
        }
        (net, net)
    } else {
        converted_minor_units(
            net,
            evidence
                .fx
                .as_ref()
                .ok_or("Cross-currency settlement requires historical FX evidence")?,
        )?
    };
    if !(min_expected..=max_expected).contains(&totals[1]) {
        return Err("Recorded incoming amount does not agree with explicit fee and FX evidence");
    }
    let mut total_paid_by_currency = BTreeMap::from([(source_currency.clone(), totals[0])]);
    let mut fees = Vec::new();
    let mut fee_bills = BTreeSet::new();
    for fee in external_fees {
        if fee.role != AllocationRole::Outgoing
            || principal_bills.contains(&fee.bill_id)
            || !fee_bills.insert(fee.bill_id)
        {
            return Err("Separate fees require distinct expense bills, not principal legs");
        }
        fees.push(member(fee)?);
        let paid = total_paid_by_currency
            .entry(fee.currency.clone())
            .or_default();
        *paid = paid
            .checked_add(fee.amount_minor_units)
            .ok_or("Total paid amount overflow")?;
    }
    Ok(ValidatedTransferSettlement {
        source_currency: source_currency.clone(),
        target_currency: target_currency.clone(),
        source_amount_minor_units: totals[0],
        target_amount_minor_units: totals[1],
        included_fee_minor_units: evidence.included_fee_minor_units,
        fee_source: evidence.fee_source.trim().into(),
        fx: evidence.fx.clone(),
        members,
        fees,
        total_paid_by_currency,
    })
}
