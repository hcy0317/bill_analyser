use super::transfer_relation_commands::record_pair_event_on_tx;
use super::transfer_relations::persist_pair_relation_on_tx;
use super::{MatchingResult, MatchingRuntimeError};
use crate::{DbError, PostgresPool};
use bill_analyser_core::UserId;
use serde_json::{json, Value};
use sqlx::Row;

/// Explicit, bounded migration primitive. Never invoked by reads or application startup.
/// The caller persists nextAfterId only after this entire batch has committed.
pub async fn map_postgres_legacy_transfer_pairs(
    pool: &PostgresPool,
    user_id: UserId,
    after_id: i64,
    limit: i64,
) -> MatchingResult<Value> {
    if after_id < 0 || !(1..=100).contains(&limit) {
        return Err(MatchingRuntimeError::BadRequest(
            "Invalid mapping cursor or batch size".into(),
        ));
    }
    let user_id = i64::try_from(user_id.get())
        .map_err(|_| MatchingRuntimeError::BadRequest("Invalid user".into()))?;
    let mut tx = pool.begin().await.map_err(DbError::from)?;
    let candidates = sqlx::query("SELECT id,left_bill_id,right_bill_id FROM matching_pairs WHERE user_id=$1 AND id>$2 AND pair_type='transfer' AND status='active' AND decision_group_id IS NULL ORDER BY id LIMIT $3")
        .bind(user_id).bind(after_id).bind(limit).fetch_all(&mut *tx).await.map_err(DbError::from)?;
    let mut bills = Vec::<i64>::new();
    for row in &candidates {
        bills.push(row.try_get("left_bill_id").map_err(DbError::from)?);
        bills.push(row.try_get("right_bill_id").map_err(DbError::from)?);
    }
    // Lock the complete batch in the same global bill order as the interactive writer.
    sqlx::query("SELECT id FROM bills WHERE user_id=$1 AND id=ANY($2) ORDER BY id FOR UPDATE")
        .bind(user_id)
        .bind(bills)
        .fetch_all(&mut *tx)
        .await
        .map_err(DbError::from)?;
    let mut mapped = 0;
    let mut next = after_id;
    for row in candidates {
        let id: i64 = row.try_get("id").map_err(DbError::from)?;
        next = id;
        let current = sqlx::query("SELECT id FROM matching_pairs WHERE user_id=$1 AND id=$2 AND pair_type='transfer' AND status='active' AND decision_group_id IS NULL FOR UPDATE")
            .bind(user_id).bind(id).fetch_optional(&mut *tx).await.map_err(DbError::from)?;
        if current.is_none() {
            continue;
        }
        let members = [
            row.try_get("left_bill_id").map_err(DbError::from)?,
            row.try_get("right_bill_id").map_err(DbError::from)?,
        ];
        let relation = persist_pair_relation_on_tx(&mut tx, user_id, id, &members).await?;
        sqlx::query("UPDATE matching_pairs SET version=version+1,updated_at=now() WHERE id=$1 AND user_id=$2")
            .bind(id).bind(user_id).execute(&mut *tx).await.map_err(DbError::from)?;
        record_pair_event_on_tx(
            &mut tx,
            user_id,
            Some(id),
            "mapped",
            json!({"billId":members[0],"candidateBillId":members[1],"relation":relation}),
        )
        .await?;
        mapped += 1;
    }
    tx.commit().await.map_err(DbError::from)?;
    Ok(json!({"mapped":mapped,"nextAfterId":next}))
}
