use bill_analyser_core::{
    investment::{InvestmentFee, InvestmentIssue},
    TransactionType, UserId,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{PgConnection, Row};

use super::{
    scopes::{bump_scope_version, lock_scope},
    types::user_key,
    InvestmentError, InvestmentResult,
};
use crate::PostgresPool;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InvestmentFeeView {
    pub bill_id: i64,
    pub already_included: bool,
    pub amount_minor_units: Option<i64>,
    pub currency: Option<String>,
    pub available: bool,
    pub in_period: bool,
}

pub async fn set_investment_fee(
    pool: &PostgresPool,
    user: UserId,
    scope_id: i64,
    bill_id: i64,
    already_included: bool,
    expected_version: i64,
) -> InvestmentResult<()> {
    let user = user_key(user)?;
    let mut tx = pool.begin().await?;
    let scope = lock_scope(&mut tx, user, scope_id).await?;
    if scope.version != expected_version {
        return Err(InvestmentError::Conflict);
    }
    let row = sqlx::query("SELECT transaction_type, COALESCE(source_account_id,account_id) AS source_id FROM bills WHERE user_id=$1 AND id=$2 AND NOT is_deleted FOR SHARE")
        .bind(user).bind(bill_id).fetch_optional(&mut *tx).await?.ok_or(InvestmentError::NotFound)?;
    let kind: String = row.try_get("transaction_type")?;
    let source: Option<i64> = row.try_get("source_id")?;
    if TransactionType::from_backend_name(&kind)? != TransactionType::Expense
        || source.is_none_or(|id| id <= 0)
    {
        return Err(InvestmentError::Invalid(
            "investment fees must reference an actual expense with an account".to_owned(),
        ));
    }
    if !already_included && source.is_some_and(|id| scope.account_ids.contains(&id)) {
        return Err(InvestmentError::Invalid(
            "fees paid inside the scope are already reflected; do not deduct again".to_owned(),
        ));
    }
    sqlx::query("INSERT INTO investment_scope_fees (user_id,scope_id,bill_id,already_included) VALUES ($1,$2,$3,$4) ON CONFLICT (scope_id,bill_id) DO UPDATE SET already_included=EXCLUDED.already_included")
        .bind(user).bind(scope_id).bind(bill_id).bind(already_included).execute(&mut *tx).await?;
    bump_scope_version(&mut tx, user, scope_id).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn remove_investment_fee(
    pool: &PostgresPool,
    user: UserId,
    scope_id: i64,
    bill_id: i64,
    expected_version: i64,
) -> InvestmentResult<()> {
    let user = user_key(user)?;
    let mut tx = pool.begin().await?;
    if lock_scope(&mut tx, user, scope_id).await?.version != expected_version {
        return Err(InvestmentError::Conflict);
    }
    let removed = sqlx::query(
        "DELETE FROM investment_scope_fees WHERE user_id=$1 AND scope_id=$2 AND bill_id=$3",
    )
    .bind(user)
    .bind(scope_id)
    .bind(bill_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if removed != 1 {
        return Err(InvestmentError::NotFound);
    }
    bump_scope_version(&mut tx, user, scope_id).await?;
    tx.commit().await?;
    Ok(())
}

pub(super) struct FeeInputs {
    pub fees: Vec<InvestmentFee>,
    pub views: Vec<InvestmentFeeView>,
    pub issues: Vec<InvestmentIssue>,
    pub evidence: Vec<Value>,
    pub legacy_boundary_reinterpreted: bool,
}

pub(super) async fn load_fees(
    connection: &mut PgConnection,
    user: i64,
    scope_id: i64,
    bill_start: DateTime<Utc>,
    bill_end: DateTime<Utc>,
) -> InvestmentResult<FeeInputs> {
    let rows = sqlx::query("SELECT f.bill_id, f.already_included, b.version, b.occurred_at, b.amount_cents, b.is_deleted, b.transaction_type, a.currency
        FROM investment_scope_fees f LEFT JOIN bills b ON b.user_id=f.user_id AND b.id=f.bill_id
        LEFT JOIN accounts a ON a.user_id=b.user_id AND a.id=COALESCE(b.source_account_id,b.account_id)
        WHERE f.user_id=$1 AND f.scope_id=$2 ORDER BY f.bill_id")
        .bind(user).bind(scope_id).fetch_all(connection).await?;
    let mut result = FeeInputs {
        fees: Vec::new(),
        views: Vec::new(),
        issues: Vec::new(),
        evidence: Vec::new(),
        legacy_boundary_reinterpreted: false,
    };
    for row in rows {
        let occurred: Option<DateTime<Utc>> = row.try_get("occurred_at")?;
        let in_period = occurred.is_some_and(|time| time > bill_start && time <= bill_end);
        let legacy_in_period = occurred.is_some_and(|time| {
            time.timestamp() > bill_start.timestamp() && time.timestamp() <= bill_end.timestamp()
        });
        let bill_id: i64 = row.try_get("bill_id")?;
        let included: bool = row.try_get("already_included")?;
        let amount = row
            .try_get::<Option<i64>, _>("amount_cents")?
            .map(|value| {
                value
                    .checked_abs()
                    .ok_or_else(|| InvestmentError::Invalid("invalid fee minor units".to_owned()))
            })
            .transpose()?;
        let currency: Option<String> = row.try_get("currency")?;
        let kind: Option<String> = row.try_get("transaction_type")?;
        let available = row.try_get::<Option<bool>, _>("is_deleted")? == Some(false)
            && kind
                .as_deref()
                .and_then(|kind| TransactionType::from_backend_name(kind).ok())
                == Some(TransactionType::Expense)
            && currency.is_some()
            && amount.is_some();
        if available && in_period != legacy_in_period {
            result.legacy_boundary_reinterpreted = true;
        }
        result.evidence.push(json!([
            bill_id,
            included,
            row.try_get::<Option<i64>, _>("version")?,
            occurred,
            amount,
            currency,
            kind,
            available
        ]));
        if available && in_period {
            result.fees.push(InvestmentFee {
                bill_id,
                already_included: included,
                amount_minor_units: amount.unwrap(),
                currency: currency.clone().unwrap(),
            });
        } else if !available {
            result.issues.push(InvestmentIssue {
                bill_id,
                reason: "fee_bill_unavailable",
            });
        }
        result.views.push(InvestmentFeeView {
            bill_id,
            already_included: included,
            amount_minor_units: amount,
            currency,
            available,
            in_period,
        });
    }
    Ok(result)
}
