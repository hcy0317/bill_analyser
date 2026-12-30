use std::collections::BTreeMap;

use bill_analyser_core::{investment::InvestmentScope, CurrencyCode, UserId};
use chrono::{DateTime, Utc};
use sqlx::{postgres::PgRow, PgConnection, Row};

use crate::PostgresPool;

use super::{
    types::{timestamp, user_key},
    InvestmentError, InvestmentResult, InvestmentScopeDraft, InvestmentScopeRecord,
};

pub async fn create_investment_scope(
    pool: &PostgresPool,
    user: UserId,
    draft: &InvestmentScopeDraft,
) -> InvestmentResult<InvestmentScopeRecord> {
    let user = user_key(user)?;
    let name = draft.name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err(InvestmentError::Invalid(
            "investment name must contain 1 to 80 characters".to_owned(),
        ));
    }
    let definition = InvestmentScope {
        account_ids: draft.account_ids.clone(),
        currency: draft.currency.clone(),
    }
    .normalized()?;
    let started_at = timestamp(draft.start_time)?;
    let mut tx = pool.begin().await?;
    let accounts = sqlx::query(
        "SELECT a.id, a.currency, a.is_active, a.account_type,
            EXISTS(SELECT 1 FROM accounts child WHERE child.user_id = a.user_id AND child.metadata->>'parent_id' = a.id::text) AS has_children
         FROM accounts a WHERE a.user_id = $1 AND a.id = ANY($2) ORDER BY a.id FOR SHARE OF a"
    ).bind(user).bind(&definition.account_ids).fetch_all(&mut *tx).await?;
    if accounts.len() != definition.account_ids.len() {
        return Err(InvestmentError::Invalid(
            "all investment accounts must belong to the current user".to_owned(),
        ));
    }
    let mut member_currencies = BTreeMap::new();
    for account in accounts {
        if !account.try_get::<bool, _>("is_active")?
            || account.try_get::<bool, _>("has_children")?
            || account
                .try_get::<Option<String>, _>("account_type")?
                .as_deref()
                == Some("2")
        {
            return Err(InvestmentError::Invalid(
                "select active leaf accounts, not parent accounts".to_owned(),
            ));
        }
        let id: i64 = account.try_get("id")?;
        let currency: String = account.try_get("currency")?;
        member_currencies.insert(
            id.to_string(),
            CurrencyCode::parse(&currency)?.as_str().to_owned(),
        );
    }
    let row = sqlx::query(
        "INSERT INTO investment_scopes (user_id, name, account_ids, currency, started_at, member_currencies)
         VALUES ($1,$2,$3,$4,$5,$6) RETURNING id, name, account_ids, currency, started_at, version, closure"
    ).bind(user).bind(name).bind(&definition.account_ids).bind(&definition.currency).bind(started_at)
        .bind(serde_json::json!(member_currencies)).fetch_one(&mut *tx).await?;
    let record = scope_from_row(&row)?;
    tx.commit().await?;
    Ok(record)
}

pub async fn list_investment_scopes(
    pool: &PostgresPool,
    user: UserId,
) -> InvestmentResult<Vec<InvestmentScopeRecord>> {
    let rows = sqlx::query("SELECT id, name, account_ids, currency, started_at, version, closure FROM investment_scopes WHERE user_id=$1 ORDER BY id DESC")
        .bind(user_key(user)?).fetch_all(pool).await?;
    rows.iter().map(scope_from_row).collect()
}

pub(super) fn scope_from_row(row: &PgRow) -> InvestmentResult<InvestmentScopeRecord> {
    Ok(InvestmentScopeRecord {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        account_ids: row.try_get("account_ids")?,
        currency: row.try_get("currency")?,
        start_time: row.try_get::<DateTime<Utc>, _>("started_at")?.timestamp(),
        version: row.try_get("version")?,
        closed_at: row
            .try_get::<Option<serde_json::Value>, _>("closure")?
            .and_then(|value| value.get("endTime").and_then(serde_json::Value::as_i64)),
    })
}

pub(super) async fn lock_scope(
    connection: &mut PgConnection,
    user: i64,
    id: i64,
) -> InvestmentResult<InvestmentScopeRecord> {
    let row = sqlx::query("SELECT id, name, account_ids, currency, started_at, version, closure FROM investment_scopes WHERE user_id=$1 AND id=$2 FOR UPDATE")
        .bind(user).bind(id).fetch_optional(connection).await?.ok_or(InvestmentError::NotFound)?;
    scope_from_row(&row)
}

pub(super) async fn bump_scope_version(
    connection: &mut PgConnection,
    user: i64,
    id: i64,
) -> InvestmentResult<()> {
    sqlx::query("UPDATE investment_scopes SET version=version+1 WHERE user_id=$1 AND id=$2")
        .bind(user)
        .bind(id)
        .execute(connection)
        .await?;
    Ok(())
}

pub async fn delete_investment_scope(
    pool: &PostgresPool,
    user: UserId,
    scope_id: i64,
    expected_version: i64,
) -> InvestmentResult<()> {
    let user = user_key(user)?;
    let mut tx = pool.begin().await?;
    if lock_scope(&mut tx, user, scope_id).await?.version != expected_version {
        return Err(InvestmentError::Conflict);
    }
    sqlx::query("DELETE FROM investment_scopes WHERE user_id=$1 AND id=$2")
        .bind(user)
        .bind(scope_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}
