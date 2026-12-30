//! Account-group investment reporting; never creates or changes ledger entries.
//! All amounts are integer minor units. Cash flow is not evidence of profit.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{CurrencyCode, ErrorCode, RuntimeError, TransactionType};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InvestmentScope {
    pub account_ids: Vec<i64>,
    pub currency: String,
}

impl InvestmentScope {
    pub fn normalized(&self) -> Result<Self, RuntimeError> {
        if self.account_ids.is_empty()
            || self.account_ids.len() > 100
            || self.account_ids.iter().any(|id| *id <= 0)
        {
            return Err(invalid(
                "select between 1 and 100 valid investment accounts",
            ));
        }
        Ok(Self {
            account_ids: self
                .account_ids
                .iter()
                .copied()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            currency: CurrencyCode::parse(&self.currency)?.as_str().to_owned(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvestmentBill {
    pub id: i64,
    pub transaction_type: TransactionType,
    pub source_account_id: Option<i64>,
    pub destination_account_id: Option<i64>,
    pub amount_minor_units: i64,
    pub destination_amount_minor_units: Option<i64>,
    pub source_currency: Option<String>,
    pub destination_currency: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfitEvidence {
    Open,
    Period {
        opening_total_assets_minor_units: Option<i64>,
        closing_total_assets_minor_units: Option<i64>,
    },
    Closed {
        cash_flows_complete: bool,
        no_remaining_assets: bool,
        evidence_current: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvestmentFee {
    pub bill_id: i64,
    pub amount_minor_units: i64,
    pub currency: String,
    pub already_included: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InvestmentCashflowReport {
    pub currency: String,
    pub cash_flows_complete: bool,
    pub issues: Vec<InvestmentIssue>,
    pub contributions_minor_units: i64,
    pub withdrawals_minor_units: i64,
    pub internal_transfers_minor_units: i64,
    pub investment_income_minor_units: i64,
    pub investment_expenses_minor_units: i64,
    pub deducted_fees_minor_units: i64,
    pub net_cash_flow_minor_units: i64,
    pub profit_minor_units: Option<i64>,
    pub native_currency_flows: Vec<NativeCurrencyFlow>,
}

/// Separate currencies are evidence, never values to add into a converted total.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeCurrencyFlow {
    pub currency: String,
    pub contributions_minor_units: i64,
    pub withdrawals_minor_units: i64,
    pub internal_transfers_minor_units: i64,
    pub investment_income_minor_units: i64,
    pub investment_expenses_minor_units: i64,
    pub deducted_fees_minor_units: i64,
}

#[derive(Default)]
struct NativeAmounts {
    contributions: i128,
    withdrawals: i128,
    internal: i128,
    income: i128,
    expenses: i128,
    fees: i128,
}

fn native_amounts<'a>(
    flows: &'a mut BTreeMap<String, NativeAmounts>,
    currency: Option<&str>,
) -> Option<&'a mut NativeAmounts> {
    let currency = CurrencyCode::parse(currency?).ok()?;
    Some(flows.entry(currency.as_str().to_owned()).or_default())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InvestmentIssue {
    pub bill_id: i64,
    pub reason: &'static str,
}

pub fn build_cashflow_report(
    scope: &InvestmentScope,
    bills: &[InvestmentBill],
    fees: &[InvestmentFee],
    evidence: &ProfitEvidence,
) -> Result<InvestmentCashflowReport, RuntimeError> {
    let scope = scope.normalized()?;
    let members = scope.account_ids.iter().copied().collect::<BTreeSet<_>>();
    let mut seen_bills = BTreeSet::new();
    let mut scope_bill_ids = BTreeSet::new();
    let mut native_flows = BTreeMap::new();
    let mut issues = Vec::new();
    let mut contributions = 0_i128;
    let mut withdrawals = 0_i128;
    let mut internal = 0_i128;
    let mut income = 0_i128;
    let mut expenses = 0_i128;
    for bill in bills {
        if bill.id <= 0 || !seen_bills.insert(bill.id) {
            return Err(invalid("invalid or duplicate investment bill identity"));
        }
        let source_inside = bill
            .source_account_id
            .is_some_and(|id| members.contains(&id));
        let target_inside = bill
            .destination_account_id
            .is_some_and(|id| members.contains(&id));
        let source_amount = i128::from(bill.amount_minor_units).abs();
        if source_inside || target_inside {
            scope_bill_ids.insert(bill.id);
        }
        match bill.transaction_type {
            TransactionType::Income | TransactionType::Expense => {
                if source_inside {
                    if let Some(flow) =
                        native_amounts(&mut native_flows, bill.source_currency.as_deref())
                    {
                        if bill.transaction_type == TransactionType::Income {
                            flow.income += source_amount;
                        } else {
                            flow.expenses += source_amount;
                        }
                    }
                    if !currency_matches(bill.source_currency.as_deref(), &scope.currency) {
                        issues.push(InvestmentIssue {
                            bill_id: bill.id,
                            reason: "currency_evidence_missing",
                        });
                        continue;
                    }
                    if bill.transaction_type == TransactionType::Income {
                        income += source_amount;
                    } else {
                        expenses += source_amount;
                    }
                }
                continue;
            }
            TransactionType::Transfer | TransactionType::Investment => {}
        }
        if !source_inside && !target_inside {
            continue;
        }
        if bill.source_account_id.is_none_or(|id| id <= 0)
            || bill.destination_account_id.is_none_or(|id| id <= 0)
        {
            issues.push(InvestmentIssue {
                bill_id: bill.id,
                reason: "account_identity_missing",
            });
            continue;
        }
        let target_amount = bill
            .destination_amount_minor_units
            .or_else(|| {
                let source = bill.source_currency.as_deref()?;
                currency_matches(
                    bill.destination_currency.as_deref(),
                    CurrencyCode::parse(source).ok()?.as_str(),
                )
                .then_some(bill.amount_minor_units)
            })
            .map(|amount| i128::from(amount).abs());
        if !source_inside && target_inside {
            if let Some(flow) = native_amounts(&mut native_flows, bill.source_currency.as_deref()) {
                flow.contributions += source_amount;
            }
        } else if source_inside && !target_inside {
            if let Some(amount) = target_amount {
                if let Some(flow) =
                    native_amounts(&mut native_flows, bill.destination_currency.as_deref())
                {
                    flow.withdrawals += amount;
                }
            }
        } else if let Some(flow) =
            native_amounts(&mut native_flows, bill.source_currency.as_deref())
        {
            flow.internal += source_amount;
        }
        if !currency_matches(bill.source_currency.as_deref(), &scope.currency)
            || !currency_matches(bill.destination_currency.as_deref(), &scope.currency)
        {
            issues.push(InvestmentIssue {
                bill_id: bill.id,
                reason: "currency_evidence_missing",
            });
            continue;
        }
        // Matching validated currencies above make the same-currency fallback safe.
        let target_amount = target_amount.unwrap_or(source_amount);
        match (source_inside, target_inside) {
            (false, true) => contributions += source_amount,
            (true, false) => withdrawals += target_amount,
            (true, true) => internal += source_amount,
            (false, false) => {}
        }
    }
    let mut seen_fees = BTreeSet::new();
    let mut deducted_fees = 0_i128;
    for fee in fees {
        if fee.bill_id <= 0 || fee.amount_minor_units < 0 || !seen_fees.insert(fee.bill_id) {
            return Err(invalid("invalid or duplicate investment fee"));
        }
        if !fee.already_included && !scope_bill_ids.contains(&fee.bill_id) {
            if let Some(flow) = native_amounts(&mut native_flows, Some(&fee.currency)) {
                flow.fees += i128::from(fee.amount_minor_units);
            }
        }
        if !currency_matches(Some(&fee.currency), &scope.currency) {
            issues.push(InvestmentIssue {
                bill_id: fee.bill_id,
                reason: "fee_currency_evidence_missing",
            });
        } else if !fee.already_included {
            if scope_bill_ids.contains(&fee.bill_id) {
                issues.push(InvestmentIssue {
                    bill_id: fee.bill_id,
                    reason: "fee_already_in_scope",
                });
            } else {
                deducted_fees += i128::from(fee.amount_minor_units);
            }
        }
    }
    let profit = match evidence {
        ProfitEvidence::Period {
            opening_total_assets_minor_units: Some(opening),
            closing_total_assets_minor_units: Some(closing),
        } => Some(minor_units(
            i128::from(*closing) - i128::from(*opening) - contributions + withdrawals
                - deducted_fees,
        )?),
        ProfitEvidence::Closed {
            cash_flows_complete: true,
            no_remaining_assets: true,
            evidence_current: true,
        } => Some(minor_units(withdrawals - contributions - deducted_fees)?),
        ProfitEvidence::Open | ProfitEvidence::Period { .. } | ProfitEvidence::Closed { .. } => {
            None
        }
    };
    Ok(InvestmentCashflowReport {
        currency: scope.currency,
        cash_flows_complete: issues.is_empty(),
        profit_minor_units: if issues.is_empty() { profit } else { None },
        issues,
        contributions_minor_units: minor_units(contributions)?,
        withdrawals_minor_units: minor_units(withdrawals)?,
        internal_transfers_minor_units: minor_units(internal)?,
        investment_income_minor_units: minor_units(income)?,
        investment_expenses_minor_units: minor_units(expenses)?,
        deducted_fees_minor_units: minor_units(deducted_fees)?,
        net_cash_flow_minor_units: minor_units(withdrawals - contributions)?,
        native_currency_flows: native_flows
            .into_iter()
            .map(|(currency, amounts)| {
                Ok(NativeCurrencyFlow {
                    currency,
                    contributions_minor_units: minor_units(amounts.contributions)?,
                    withdrawals_minor_units: minor_units(amounts.withdrawals)?,
                    internal_transfers_minor_units: minor_units(amounts.internal)?,
                    investment_income_minor_units: minor_units(amounts.income)?,
                    investment_expenses_minor_units: minor_units(amounts.expenses)?,
                    deducted_fees_minor_units: minor_units(amounts.fees)?,
                })
            })
            .collect::<Result<_, RuntimeError>>()?,
    })
}

fn currency_matches(value: Option<&str>, expected: &str) -> bool {
    value
        .and_then(|value| CurrencyCode::parse(value).ok())
        .is_some_and(|value| value.as_str() == expected)
}

fn invalid(message: &str) -> RuntimeError {
    RuntimeError::new(ErrorCode::InvalidInput, message)
}

fn minor_units(value: i128) -> Result<i64, RuntimeError> {
    i64::try_from(value).map_err(|_| invalid("investment amount exceeds minor-unit range"))
}
