use bill_analyser_core::UserId;
use serde::{Deserialize, Serialize};

use super::{
    reports::report_on_connection,
    scopes::{lock_scope, scope_from_row},
    types::user_key,
    InvestmentError, InvestmentResult, InvestmentScopeRecord,
};
use crate::PostgresPool;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InvestmentCloseRequest {
    pub expected_version: i64,
    pub end_time: i64,
    pub basis_token: String,
    pub confirm_complete_cash_flows: bool,
    pub confirm_zero_opening_assets: bool,
    pub confirm_no_remaining_assets: bool,
}

pub async fn close_investment_scope(
    pool: &PostgresPool,
    user: UserId,
    scope_id: i64,
    request: &InvestmentCloseRequest,
) -> InvestmentResult<InvestmentScopeRecord> {
    close_investment_scope_with_offset(pool, user, scope_id, request, 0).await
}

pub async fn close_investment_scope_with_offset(
    pool: &PostgresPool,
    user: UserId,
    scope_id: i64,
    request: &InvestmentCloseRequest,
    utc_offset_minutes: i32,
) -> InvestmentResult<InvestmentScopeRecord> {
    if !request.confirm_complete_cash_flows
        || !request.confirm_zero_opening_assets
        || !request.confirm_no_remaining_assets
    {
        return Err(InvestmentError::Invalid("closing requires explicit complete-history, zero-opening and no-remaining-assets confirmation".to_owned()));
    }
    let user = user_key(user)?;
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await?;
    let scope = lock_scope(&mut tx, user, scope_id).await?;
    if scope.version != request.expected_version || scope.closed_at.is_some() {
        return Err(InvestmentError::Conflict);
    }
    let report = report_on_connection(
        &mut tx,
        user,
        scope_id,
        None,
        request.end_time,
        utc_offset_minutes,
    )
    .await?;
    if report.basis_token != request.basis_token {
        return Err(InvestmentError::Conflict);
    }
    if !report.summary.cash_flows_complete {
        return Err(InvestmentError::Invalid(
            "closing requires complete cash-flow evidence with no unresolved issues".to_owned(),
        ));
    }
    if report.fees.iter().any(|fee| !fee.in_period) {
        return Err(InvestmentError::Invalid(
            "closing is blocked while linked fees fall outside the closure interval".to_owned(),
        ));
    }
    if report.snapshots.iter().any(|snapshot| {
        (snapshot.as_of_time == scope.start_time || snapshot.as_of_time == request.end_time)
            && snapshot.total_assets_minor_units != 0
    }) {
        return Err(InvestmentError::Invalid(
            "closing requires zero total assets at both opening and closing boundaries".to_owned(),
        ));
    }
    let row = sqlx::query("UPDATE investment_scopes SET closure=$1, version=version+1 WHERE user_id=$2 AND id=$3 RETURNING id,name,account_ids,currency,started_at,version,closure")
        .bind(serde_json::json!(request)).bind(user).bind(scope_id).fetch_one(&mut *tx).await?;
    let result = scope_from_row(&row)?;
    tx.commit().await?;
    Ok(result)
}

pub async fn reopen_investment_scope(
    pool: &PostgresPool,
    user: UserId,
    scope_id: i64,
    expected_version: i64,
) -> InvestmentResult<InvestmentScopeRecord> {
    let user = user_key(user)?;
    let mut tx = pool.begin().await?;
    let scope = lock_scope(&mut tx, user, scope_id).await?;
    if scope.version != expected_version || scope.closed_at.is_none() {
        return Err(InvestmentError::Conflict);
    }
    sqlx::query("INSERT INTO investment_closure_history (user_id,scope_id,confirmation) SELECT user_id,id,closure FROM investment_scopes WHERE user_id=$1 AND id=$2")
        .bind(user).bind(scope_id).execute(&mut *tx).await?;
    let row = sqlx::query("UPDATE investment_scopes SET closure=NULL, version=version+1 WHERE user_id=$1 AND id=$2 RETURNING id,name,account_ids,currency,started_at,version,closure")
        .bind(user).bind(scope_id).fetch_one(&mut *tx).await?;
    let result = scope_from_row(&row)?;
    tx.commit().await?;
    Ok(result)
}
