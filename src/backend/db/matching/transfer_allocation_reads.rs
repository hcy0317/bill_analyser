use super::transfer_allocation_capacity::reservations_on_tx;
use super::transfer_relations::{load_ledger_members_readonly, RELATION_JSON};
use super::{MatchingResult, MatchingRuntimeError};
use crate::{DbError, PostgresPool};
use bill_analyser_core::UserId;
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::BTreeMap;

/// A bounded neighborhood is evidence for manual allocation, never an automatic choice.
pub async fn query_postgres_transfer_allocation_context(
    pool: &PostgresPool,
    user: UserId,
    bill_id: i64,
) -> MatchingResult<Value> {
    let user = i64::try_from(user.get())
        .map_err(|_| MatchingRuntimeError::BadRequest("Invalid user".into()))?;
    let mut tx = pool.begin().await.map_err(DbError::from)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(DbError::from)?;
    let anchor: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM bills WHERE user_id=$1 AND id=$2 AND NOT is_deleted)",
    )
    .bind(user)
    .bind(bill_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(DbError::from)?;
    if !anchor {
        return Err(MatchingRuntimeError::NotFound(
            "Allocation bill not found".into(),
        ));
    }
    let rows=sqlx::query("SELECT b.id,b.description,to_char(b.occurred_at AT TIME ZONE 'Asia/Shanghai','YYYY-MM-DD HH24:MI:SS') AS date FROM bills b JOIN bills a ON a.id=$2 AND a.user_id=$1 WHERE b.user_id=$1 AND NOT b.is_deleted AND b.amount_cents>0 AND b.transaction_type IN ('income','expense','transfer','investment','收入','支出','转账','投资') AND b.occurred_at BETWEEN a.occurred_at-interval '7 days' AND a.occurred_at+interval '7 days' ORDER BY (b.id=$2) DESC,(b.direction IS DISTINCT FROM a.direction AND COALESCE(b.source_account_id,b.account_id) IS DISTINCT FROM COALESCE(a.source_account_id,a.account_id)) DESC,(b.amount_cents=a.amount_cents) DESC,ABS(b.amount_cents::numeric - a.amount_cents::numeric) ASC,ABS(EXTRACT(EPOCH FROM (b.occurred_at - a.occurred_at))) ASC,b.id DESC LIMIT 101")
        .bind(user).bind(bill_id).fetch_all(&mut *tx).await.map_err(DbError::from)?;
    let truncated = rows.len() > 100;
    let mut summaries = BTreeMap::new();
    let mut ranks = BTreeMap::new();
    for (rank, row) in rows.into_iter().take(100).enumerate() {
        let id = row.try_get::<i64, _>("id").map_err(DbError::from)?;
        ranks.insert(id, rank);
        summaries.insert(id,json!({
            "description":row.try_get::<Option<String>,_>("description").map_err(DbError::from)?.unwrap_or_default(),
            "date":row.try_get::<String,_>("date").map_err(DbError::from)?}));
    }
    let ids: Vec<i64> = summaries.keys().copied().collect();
    let evidence = load_ledger_members_readonly(&mut tx, user, &ids).await?;
    let reservations = reservations_on_tx(&mut tx, user, &ids, &evidence).await?;
    let mut options = Vec::new();
    for mut leg in evidence {
        let (Some(id), Some(account), Some(role), Some(capacity)) = (
            leg["billId"].as_i64(),
            leg["accountId"].as_i64(),
            leg["role"].as_str(),
            leg["amountMinorUnits"].as_i64().and_then(i64::checked_abs),
        ) else {
            continue;
        };
        let reserved = reservations.for_leg(id, account, role, capacity);
        let remaining = capacity
            .checked_sub(reserved)
            .filter(|remaining| *remaining >= 0);
        leg["capacityMinorUnits"] = json!(capacity);
        leg["reservedMinorUnits"] = json!(reserved);
        leg["remainingMinorUnits"] = json!(remaining.unwrap_or(0));
        leg["available"] = json!(
            remaining.is_some_and(|amount| amount > 0)
                && leg["accountActive"] == true
                && leg["currency"].is_string()
                && leg["currencyConsistent"] == true
        );
        leg["description"] = summaries[&id]["description"].clone();
        leg["date"] = summaries[&id]["date"].clone();
        options.push(leg);
    }
    options.sort_by_key(|leg| {
        let id = leg["billId"].as_i64().unwrap_or(i64::MAX);
        (
            id != bill_id,
            ranks.get(&id).copied().unwrap_or(usize::MAX),
            id,
        )
    });
    let mut groups:Vec<Value>=sqlx::query_scalar(&format!("SELECT {RELATION_JSON} FROM import_decision_groups g WHERE g.user_id=$1 AND g.group_type='ledger_transfer' AND g.signal_payload->>'schemaVersion' IS DISTINCT FROM '1' AND g.signal_payload->>'kind' IS DISTINCT FROM 'path' AND EXISTS(SELECT 1 FROM import_decision_group_members m WHERE m.group_id=g.id AND m.history_bill_id=$2) ORDER BY (g.decision_status='accepted') DESC,g.id DESC LIMIT 101"))
        .bind(user).bind(bill_id).fetch_all(&mut *tx).await.map_err(DbError::from)?;
    let groups_truncated = groups.len() > 100;
    groups.truncate(100);
    tx.commit().await.map_err(DbError::from)?;
    Ok(
        json!({"billId":bill_id,"options":options,"groups":groups,"candidatesTruncated":truncated,"groupsTruncated":groups_truncated}),
    )
}
