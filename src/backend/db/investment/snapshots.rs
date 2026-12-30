use bill_analyser_core::UserId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{postgres::PgRow, Row};

use super::{
    scopes::{bump_scope_version, lock_scope},
    types::{timestamp, user_key},
    InvestmentError, InvestmentResult,
};
use crate::PostgresPool;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InvestmentSnapshotDraft {
    pub as_of_time: i64,
    pub total_assets_minor_units: i64,
    pub expected_version: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InvestmentSnapshot {
    pub as_of_time: i64,
    pub currency: String,
    pub total_assets_minor_units: i64,
    pub version: i64,
}

pub async fn put_investment_snapshot(
    pool: &PostgresPool,
    user: UserId,
    scope_id: i64,
    draft: &InvestmentSnapshotDraft,
) -> InvestmentResult<InvestmentSnapshot> {
    let user = user_key(user)?;
    let captured_at = timestamp(draft.as_of_time)?;
    if draft.expected_version.is_some_and(|version| version < 1) {
        return Err(InvestmentError::Invalid(
            "expected snapshot version must be positive".to_owned(),
        ));
    }
    let mut tx = pool.begin().await?;
    let scope = lock_scope(&mut tx, user, scope_id).await?;
    if draft.as_of_time < scope.start_time {
        return Err(InvestmentError::Invalid(
            "snapshot precedes investment scope".to_owned(),
        ));
    }
    let row = if let Some(version) = draft.expected_version {
        sqlx::query("UPDATE investment_snapshots SET total_assets_minor_units=$1, version=version+1 WHERE user_id=$2 AND scope_id=$3 AND captured_at=$4 AND currency=$5 AND version=$6 RETURNING captured_at, currency, total_assets_minor_units, version")
            .bind(draft.total_assets_minor_units).bind(user).bind(scope_id).bind(captured_at).bind(&scope.currency).bind(version)
            .fetch_optional(&mut *tx).await?
    } else {
        sqlx::query("INSERT INTO investment_snapshots (user_id, scope_id, captured_at, currency, total_assets_minor_units) VALUES ($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING RETURNING captured_at, currency, total_assets_minor_units, version")
            .bind(user).bind(scope_id).bind(captured_at).bind(&scope.currency).bind(draft.total_assets_minor_units)
            .fetch_optional(&mut *tx).await?
    }.ok_or(InvestmentError::Conflict)?;
    let snapshot = snapshot_from_row(&row)?;
    bump_scope_version(&mut tx, user, scope_id).await?;
    tx.commit().await?;
    Ok(snapshot)
}

pub(super) fn snapshot_from_row(row: &PgRow) -> InvestmentResult<InvestmentSnapshot> {
    Ok(InvestmentSnapshot {
        as_of_time: row.try_get::<DateTime<Utc>, _>("captured_at")?.timestamp(),
        currency: row.try_get("currency")?,
        total_assets_minor_units: row.try_get("total_assets_minor_units")?,
        version: row.try_get("version")?,
    })
}

pub async fn delete_investment_snapshot(
    pool: &PostgresPool,
    user: UserId,
    scope_id: i64,
    as_of_time: i64,
    expected_version: i64,
) -> InvestmentResult<()> {
    let user = user_key(user)?;
    let mut tx = pool.begin().await?;
    let scope = lock_scope(&mut tx, user, scope_id).await?;
    let removed = sqlx::query("DELETE FROM investment_snapshots WHERE user_id=$1 AND scope_id=$2 AND captured_at=$3 AND currency=$4 AND version=$5")
        .bind(user).bind(scope_id).bind(timestamp(as_of_time)?).bind(scope.currency).bind(expected_version)
        .execute(&mut *tx).await?.rows_affected();
    if removed != 1 {
        return Err(InvestmentError::Conflict);
    }
    bump_scope_version(&mut tx, user, scope_id).await?;
    tx.commit().await?;
    Ok(())
}
