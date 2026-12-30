use std::cmp::Reverse;
use std::collections::BTreeSet;

use bill_analyser_core::{
    investment::{
        build_cashflow_report, InvestmentBill, InvestmentCashflowReport, InvestmentIssue,
        InvestmentScope, ProfitEvidence,
    },
    CurrencyCode, TransactionType, UserId,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Row};

use crate::PostgresPool;

use super::{fees::load_fees, InvestmentCloseRequest, InvestmentFeeView};
use super::{
    scopes::scope_from_row,
    types::{timestamp, user_key},
    InvestmentError, InvestmentResult, InvestmentScopeRecord,
};
use super::{snapshots::snapshot_from_row, InvestmentSnapshot};

const MAX_REPORT_BILLS: i64 = 50_000;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InvestmentReport {
    pub scope: InvestmentScopeRecord,
    pub start_time: i64,
    pub end_time: i64,
    pub bill_count: usize,
    pub movement_count: usize,
    pub movements: Vec<InvestmentMovement>,
    /// A version of the exact financial inputs, not an authorization token.
    pub basis_token: String,
    pub snapshots: Vec<InvestmentSnapshot>,
    pub fees: Vec<InvestmentFeeView>,
    pub closure_history: Vec<InvestmentClosureHistory>,
    pub missing_evidence: Vec<&'static str>,
    pub profit_basis: &'static str,
    pub summary: InvestmentCashflowReport,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InvestmentClosureHistory {
    pub end_time: i64,
    pub reopened_at: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InvestmentMovement {
    pub bill_id: i64,
    pub occurred_at: i64,
    pub source_account_id: Option<i64>,
    pub destination_account_id: Option<i64>,
    pub amount_minor_units: i64,
    pub destination_amount_minor_units: Option<i64>,
    pub source_currency: Option<String>,
    pub destination_currency: Option<String>,
}

pub async fn get_investment_report(
    pool: &PostgresPool,
    user: UserId,
    scope_id: i64,
    start_time: Option<i64>,
    end_time: i64,
) -> InvestmentResult<InvestmentReport> {
    get_investment_report_with_offset(pool, user, scope_id, start_time, end_time, 0).await
}

pub async fn get_investment_report_with_offset(
    pool: &PostgresPool,
    user: UserId,
    scope_id: i64,
    start_time: Option<i64>,
    end_time: i64,
    utc_offset_minutes: i32,
) -> InvestmentResult<InvestmentReport> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let report = report_on_connection(
        &mut tx,
        user_key(user)?,
        scope_id,
        start_time,
        end_time,
        utc_offset_minutes,
    )
    .await?;
    tx.commit().await?;
    Ok(report)
}

pub(super) async fn report_on_connection(
    connection: &mut PgConnection,
    user: i64,
    scope_id: i64,
    start_time: Option<i64>,
    end_time: i64,
    utc_offset_minutes: i32,
) -> InvestmentResult<InvestmentReport> {
    let row = sqlx::query("SELECT id, name, account_ids, currency, started_at, version, member_currencies, closure FROM investment_scopes WHERE user_id=$1 AND id=$2")
        .bind(user).bind(scope_id).fetch_optional(&mut *connection).await?.ok_or(InvestmentError::NotFound)?;
    let scope = scope_from_row(&row)?;
    let closure: Option<InvestmentCloseRequest> = row
        .try_get::<Option<Value>, _>("closure")?
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| InvestmentError::Invalid("invalid stored closure evidence".to_owned()))?;
    let start_time = start_time.unwrap_or(scope.start_time);
    if start_time < scope.start_time || end_time <= start_time {
        return Err(InvestmentError::Invalid(
            "investment interval must be within the scope and have a later end".to_owned(),
        ));
    }
    let start = timestamp(start_time)?;
    let end = timestamp(end_time)?;
    if !(-840..=840).contains(&utc_offset_minutes) {
        return Err(InvestmentError::Invalid(
            "invalid timezone offset minutes".to_owned(),
        ));
    }
    let offset_seconds = i64::from(utc_offset_minutes) * 60;
    let bill_start = timestamp(start_time.checked_add(offset_seconds).ok_or_else(|| {
        InvestmentError::Invalid("invalid investment interval offset".to_owned())
    })?)?;
    let bill_end = timestamp(end_time.checked_add(offset_seconds).ok_or_else(|| {
        InvestmentError::Invalid("invalid investment interval offset".to_owned())
    })?)?;
    let original_currencies: Value = row.try_get("member_currencies")?;
    let accounts = sqlx::query(
        "SELECT a.id, a.currency, a.account_type,
            EXISTS(SELECT 1 FROM accounts child WHERE child.user_id=a.user_id AND child.metadata->>'parent_id'=a.id::text) AS has_children
         FROM accounts a WHERE a.user_id=$1 AND a.id=ANY($2) ORDER BY a.id"
    ).bind(user).bind(&scope.account_ids).fetch_all(&mut *connection).await?;
    let mut members_valid = accounts.len() == scope.account_ids.len();
    let mut account_evidence = Vec::new();
    for account in accounts {
        let id: i64 = account.try_get("id")?;
        let currency: String = account.try_get("currency")?;
        let parent: bool = account.try_get("has_children")?;
        let kind: Option<String> = account.try_get("account_type")?;
        members_valid &= !parent
            && kind.as_deref() != Some("2")
            && original_currencies
                .get(id.to_string())
                .and_then(Value::as_str)
                == Some(currency.trim().to_ascii_uppercase().as_str());
        account_evidence.push(json!([id, currency, parent, kind]));
    }
    let rows = sqlx::query(
        "SELECT b.id, b.version, b.occurred_at, b.transaction_type, b.amount_cents,
            COALESCE(b.source_account_id,b.account_id) AS source_id,
            COALESCE(b.target_account_id,b.transfer_target_account_id) AS target_id,
            COALESCE(b.standard_payload->>'destination_amount_cents', b.standard_payload->>'destinationAmountCents') AS destination_amount,
            source.currency AS source_currency, target.currency AS target_currency
         FROM bills b
         LEFT JOIN accounts source ON source.user_id=b.user_id AND source.id=COALESCE(b.source_account_id,b.account_id)
         LEFT JOIN accounts target ON target.user_id=b.user_id AND target.id=COALESCE(b.target_account_id,b.transfer_target_account_id)
         WHERE b.user_id=$1 AND NOT b.is_deleted AND b.occurred_at>$2 AND b.occurred_at<=$3
           AND (COALESCE(b.source_account_id,b.account_id)=ANY($4) OR COALESCE(b.target_account_id,b.transfer_target_account_id)=ANY($4))
         ORDER BY b.occurred_at DESC,b.id DESC LIMIT $5"
    ).bind(user).bind(bill_start).bind(bill_end).bind(&scope.account_ids).bind(MAX_REPORT_BILLS + 1)
        .fetch_all(&mut *connection).await?;
    if rows.len() > MAX_REPORT_BILLS as usize {
        return Err(InvestmentError::Invalid(
            "investment report exceeds 50000 bills; narrow the interval".to_owned(),
        ));
    }
    let loaded_bill_ids: Vec<i64> = rows
        .iter()
        .map(|row| row.try_get::<i64, _>("id"))
        .collect::<Result<Vec<_>, _>>()?;
    let post_import_transfers =
        crate::matching::transfer_accounting::load_investment_post_import_transfer_relations(
            &mut *connection,
            user,
            &loaded_bill_ids,
            &scope.account_ids,
            offset_seconds,
        )
        .await?;
    let mut bills = Vec::with_capacity(rows.len());
    let mut used_bill_ids = BTreeSet::new();
    let mut bill_evidence = Vec::with_capacity(rows.len());
    let mut legacy_bill_evidence = Vec::with_capacity(rows.len());
    let mut withdrawal_reinterpreted = false;
    let mut movement_count = 0;
    let mut movements = Vec::new();
    for row in rows {
        let raw_destination_amount = row
            .try_get::<Option<String>, _>("destination_amount")?
            .map(|value| {
                value.parse::<i64>().map_err(|_| {
                    InvestmentError::Invalid("invalid destination minor units".to_owned())
                })
            })
            .transpose()?;
        let kind: String = row.try_get("transaction_type")?;
        let transaction_type = TransactionType::from_backend_name(&kind)?;
        let amount_minor_units: i64 = row.try_get("amount_cents")?;
        let destination_amount = match raw_destination_amount {
            Some(0)
                if matches!(
                    transaction_type,
                    TransactionType::Transfer | TransactionType::Investment
                ) && amount_minor_units != 0 =>
            {
                None
            }
            other => other,
        };
        let bill = InvestmentBill {
            id: row.try_get("id")?,
            transaction_type,
            source_account_id: row.try_get("source_id")?,
            destination_account_id: row.try_get("target_id")?,
            amount_minor_units,
            destination_amount_minor_units: destination_amount,
            source_currency: row.try_get("source_currency")?,
            destination_currency: row.try_get("target_currency")?,
        };
        if raw_destination_amount != destination_amount
            && bill
                .source_account_id
                .is_some_and(|id| scope.account_ids.contains(&id))
            && !bill
                .destination_account_id
                .is_some_and(|id| scope.account_ids.contains(&id))
        {
            withdrawal_reinterpreted = true;
        }
        if matches!(
            bill.transaction_type,
            TransactionType::Transfer | TransactionType::Investment
        ) {
            movement_count += 1;
            movements.push(InvestmentMovement {
                bill_id: bill.id,
                occurred_at: row
                    .try_get::<DateTime<Utc>, _>("occurred_at")?
                    .timestamp()
                    .saturating_sub(offset_seconds),
                source_account_id: bill.source_account_id,
                destination_account_id: bill.destination_account_id,
                amount_minor_units: bill.amount_minor_units,
                destination_amount_minor_units: bill.destination_amount_minor_units.or_else(|| {
                    let source = bill
                        .source_currency
                        .as_deref()
                        .and_then(|value| CurrencyCode::parse(value).ok())?;
                    let target = bill
                        .destination_currency
                        .as_deref()
                        .and_then(|value| CurrencyCode::parse(value).ok())?;
                    (source == target).then_some(bill.amount_minor_units)
                }),
                source_currency: bill.source_currency.clone(),
                destination_currency: bill.destination_currency.clone(),
            });
        }
        bill_evidence.push(json!([
            bill.id,
            row.try_get::<i64, _>("version")?,
            row.try_get::<DateTime<Utc>, _>("occurred_at")?,
            kind,
            bill.source_account_id,
            bill.destination_account_id,
            bill.amount_minor_units,
            destination_amount,
            bill.source_currency,
            bill.destination_currency,
        ]));
        legacy_bill_evidence.push(json!([
            bill.id,
            row.try_get::<i64, _>("version")?,
            row.try_get::<DateTime<Utc>, _>("occurred_at")?,
            kind,
            bill.source_account_id,
            bill.destination_account_id,
            bill.amount_minor_units,
            raw_destination_amount,
            bill.source_currency,
            bill.destination_currency,
        ]));
        if matches!(
            bill.transaction_type,
            TransactionType::Income | TransactionType::Expense
        ) {
            let allocated = post_import_transfers
                .principal_allocated_by_bill
                .get(&bill.id)
                .copied()
                .unwrap_or(0);
            if allocated > 0 {
                let remaining = bill
                    .amount_minor_units
                    .saturating_abs()
                    .saturating_sub(allocated);
                if remaining > 0 {
                    used_bill_ids.insert(bill.id);
                    bills.push(InvestmentBill {
                        amount_minor_units: remaining,
                        ..bill
                    });
                }
                continue;
            }
        }
        used_bill_ids.insert(bill.id);
        bills.push(bill);
    }
    let mut next_synthetic_id = loaded_bill_ids
        .iter()
        .copied()
        .max()
        .unwrap_or(0)
        .saturating_add(1_000_000_000)
        .max(1_000_000_000);
    for transfer in post_import_transfers.synthetic_transfers {
        let synthetic_bill_id = if used_bill_ids.insert(transfer.anchor_bill_id) {
            transfer.anchor_bill_id
        } else {
            let id = next_synthetic_id;
            next_synthetic_id = next_synthetic_id.saturating_add(1);
            id
        };
        movement_count += 1;
        movements.push(InvestmentMovement {
            bill_id: transfer.anchor_bill_id,
            occurred_at: transfer.occurred_at,
            source_account_id: transfer.source_account_id,
            destination_account_id: transfer.destination_account_id,
            amount_minor_units: transfer.amount_minor_units,
            destination_amount_minor_units: transfer.destination_amount_minor_units,
            source_currency: transfer.source_currency.clone(),
            destination_currency: transfer.destination_currency.clone(),
        });
        bills.push(InvestmentBill {
            id: synthetic_bill_id,
            transaction_type: TransactionType::Transfer,
            source_account_id: transfer.source_account_id,
            destination_account_id: transfer.destination_account_id,
            amount_minor_units: transfer.amount_minor_units,
            destination_amount_minor_units: transfer.destination_amount_minor_units,
            source_currency: transfer.source_currency,
            destination_currency: transfer.destination_currency,
        });
    }
    movements.sort_by_key(|movement| Reverse((movement.occurred_at, movement.bill_id)));
    movements.truncate(100);
    let definition = InvestmentScope {
        account_ids: scope.account_ids.clone(),
        currency: scope.currency.clone(),
    };
    let snapshot_rows = sqlx::query("SELECT captured_at, currency, total_assets_minor_units, version FROM investment_snapshots WHERE user_id=$1 AND scope_id=$2 AND currency=$3 AND captured_at >= $4 AND captured_at <= $5 ORDER BY captured_at")
        .bind(user).bind(scope.id).bind(&scope.currency).bind(start).bind(end).fetch_all(&mut *connection).await?;
    let snapshots = snapshot_rows
        .iter()
        .map(snapshot_from_row)
        .collect::<InvestmentResult<Vec<_>>>()?;
    let opening = snapshots
        .iter()
        .find(|snapshot| snapshot.as_of_time == start_time)
        .map(|snapshot| snapshot.total_assets_minor_units);
    let closing = snapshots
        .iter()
        .find(|snapshot| snapshot.as_of_time == end_time)
        .map(|snapshot| snapshot.total_assets_minor_units);
    let mut missing_evidence = Vec::new();
    if opening.is_none() {
        missing_evidence.push("opening_total_assets_missing");
    }
    if closing.is_none() {
        missing_evidence.push("closing_total_assets_missing");
    }
    let fees = load_fees(connection, user, scope_id, bill_start, bill_end).await?;
    let mut summary = build_cashflow_report(
        &definition,
        &bills,
        &fees.fees,
        &ProfitEvidence::Period {
            opening_total_assets_minor_units: opening,
            closing_total_assets_minor_units: closing,
        },
    )?;
    summary.issues.extend(fees.issues);
    summary.issues.extend(post_import_transfers.issues);
    if !members_valid {
        summary.cash_flows_complete = false;
        summary.profit_minor_units = None;
        summary.issues.push(InvestmentIssue {
            bill_id: 0,
            reason: "scope_accounts_changed",
        });
    }
    let basis_payload = if post_import_transfers.relation_evidence.is_empty() {
        json!([
            scope.id,
            scope.account_ids,
            scope.currency,
            start_time,
            end_time,
            utc_offset_minutes,
            original_currencies,
            account_evidence,
            bill_evidence,
            snapshots,
            fees.evidence,
        ])
    } else {
        json!([
            scope.id,
            scope.account_ids,
            scope.currency,
            start_time,
            end_time,
            utc_offset_minutes,
            original_currencies,
            account_evidence,
            bill_evidence,
            snapshots,
            fees.evidence,
            post_import_transfers.relation_evidence,
        ])
    };
    let basis_token = format!("{:x}", Sha256::digest(basis_payload.to_string().as_bytes()));
    let mut profit_basis = "period";
    if let Some(closure) =
        closure.filter(|closure| start_time == scope.start_time && closure.end_time == end_time)
    {
        let matches_legacy_utc_token = closure.basis_token != basis_token
            && utc_offset_minutes == 0
            && !withdrawal_reinterpreted
            && !fees.legacy_boundary_reinterpreted
            && post_import_transfers.relation_evidence.is_empty()
            && closure.basis_token
                == legacy_utc_basis_token(
                    &scope,
                    start_time,
                    end_time,
                    &original_currencies,
                    &account_evidence,
                    &legacy_bill_evidence,
                    &snapshots,
                    &fees.evidence,
                );
        if closure.basis_token == basis_token || matches_legacy_utc_token {
            let closed = build_cashflow_report(
                &definition,
                &bills,
                &fees.fees,
                &ProfitEvidence::Closed {
                    cash_flows_complete: closure.confirm_complete_cash_flows
                        && closure.confirm_zero_opening_assets,
                    no_remaining_assets: closure.confirm_no_remaining_assets,
                    evidence_current: true,
                },
            )?;
            summary.profit_minor_units = closed.profit_minor_units;
            missing_evidence.clear();
            profit_basis = "closed";
        } else {
            summary.profit_minor_units = None;
            missing_evidence.push("closure_evidence_changed");
            profit_basis = "stale_closure";
        }
    }
    summary.cash_flows_complete = summary.issues.is_empty();
    if !summary.cash_flows_complete {
        summary.profit_minor_units = None;
    }
    let history_rows = sqlx::query("SELECT confirmation, reopened_at FROM investment_closure_history WHERE user_id=$1 AND scope_id=$2 ORDER BY id DESC LIMIT 20")
        .bind(user).bind(scope_id).fetch_all(&mut *connection).await?;
    let closure_history = history_rows
        .iter()
        .map(|row| {
            let confirmation: Value = row.try_get("confirmation")?;
            Ok(InvestmentClosureHistory {
                end_time: confirmation
                    .get("endTime")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| {
                        InvestmentError::Invalid("invalid stored closure evidence".to_owned())
                    })?,
                reopened_at: row.try_get::<DateTime<Utc>, _>("reopened_at")?.timestamp(),
            })
        })
        .collect::<InvestmentResult<Vec<_>>>()?;
    Ok(InvestmentReport {
        scope,
        start_time,
        end_time,
        bill_count: bills.len(),
        movement_count,
        movements,
        basis_token,
        snapshots,
        fees: fees.views,
        closure_history,
        missing_evidence,
        profit_basis,
        summary,
    })
}

#[allow(clippy::too_many_arguments)]
fn legacy_utc_basis_token(
    scope: &InvestmentScopeRecord,
    start_time: i64,
    end_time: i64,
    original_currencies: &Value,
    account_evidence: &[Value],
    bill_evidence: &[Value],
    snapshots: &[InvestmentSnapshot],
    fee_evidence: &[Value],
) -> String {
    let legacy_accounts = account_evidence
        .iter()
        .filter_map(|entry| {
            let items = entry.as_array()?;
            Some(json!([
                items.first()?,
                items.get(1)?,
                true,
                items.get(2)?,
                items.get(3)?,
            ]))
        })
        .collect::<Vec<_>>();
    format!(
        "{:x}",
        Sha256::digest(
            json!([
                scope.id,
                scope.account_ids,
                scope.currency,
                start_time,
                end_time,
                original_currencies,
                legacy_accounts,
                bill_evidence,
                snapshots,
                fee_evidence,
            ])
            .to_string()
            .as_bytes()
        )
    )
}
