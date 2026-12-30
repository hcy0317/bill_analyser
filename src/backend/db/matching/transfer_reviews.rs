use super::postgres_reads::{
    create_matching_pair_on_tx, lock_matching_bills_on_tx, postgres_pair_summary_from_row,
};
use super::transfer_candidates::transfer_candidates_on_connection;
use super::{MatchingResult, MatchingRuntimeError};
use crate::{DbError, PostgresPool};
use bill_analyser_core::{matching::normalize_transfer_pair_bill_ids, UserId};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferCandidateVersions {
    pub bill_version: i64,
    pub candidate_bill_version: i64,
    pub account_version: i64,
    pub candidate_account_version: i64,
}

impl TransferCandidateVersions {
    pub fn is_valid(&self) -> bool {
        [
            self.bill_version,
            self.candidate_bill_version,
            self.account_version,
            self.candidate_account_version,
        ]
        .into_iter()
        .all(|version| version > 0)
    }
}

/// An explicit review creates only a relation or suppression, never another ledger entry.
pub async fn review_postgres_transfer_candidate(
    pool: &PostgresPool,
    user: UserId,
    bill_id: i64,
    candidate_bill_id: i64,
    action: &str,
    expected: &TransferCandidateVersions,
) -> MatchingResult<Value> {
    if !matches!(action, "accept" | "reject") || !expected.is_valid() {
        return Err(MatchingRuntimeError::BadRequest(
            "Invalid transfer review".into(),
        ));
    }
    let user_id = i64::try_from(user.get())
        .map_err(|_| MatchingRuntimeError::BadRequest("Invalid user".into()))?;
    let (left, right) = normalize_transfer_pair_bill_ids(bill_id, candidate_bill_id)
        .map_err(|message| MatchingRuntimeError::BadRequest(message.into()))?;
    let mut tx = pool.begin().await.map_err(DbError::from)?;
    let bills = lock_matching_bills_on_tx(&mut tx, user_id, left, right).await?;
    let account_ids = bills
        .iter()
        .map(|row| {
            row.try_get::<Option<i64>, _>("source_account_id")
                .map_err(DbError::from)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let accounts = sqlx::query(
        "SELECT id,version FROM accounts WHERE user_id=$1 AND id=ANY($2) ORDER BY id FOR SHARE",
    )
    .bind(user_id)
    .bind(account_ids)
    .fetch_all(&mut *tx)
    .await
    .map_err(DbError::from)?;
    for row in &bills {
        let is_anchor = row.try_get::<i64, _>("id").map_err(DbError::from)? == bill_id;
        let version = row.try_get::<i64, _>("version").map_err(DbError::from)?;
        let account_id = row
            .try_get::<Option<i64>, _>("source_account_id")
            .map_err(DbError::from)?;
        let account = accounts
            .iter()
            .find(|account| account.try_get::<i64, _>("id").ok() == account_id);
        let account_version = account.and_then(|account| account.try_get::<i64, _>("version").ok());
        let (wanted_bill, wanted_account) = if is_anchor {
            (expected.bill_version, expected.account_version)
        } else {
            (
                expected.candidate_bill_version,
                expected.candidate_account_version,
            )
        };
        if version != wanted_bill || account_version != Some(wanted_account) {
            return Err(MatchingRuntimeError::Conflict(
                "Transfer evidence changed; refresh candidates".into(),
            ));
        }
    }
    let candidate_id = format!("bill:{bill_id}:transfer:{candidate_bill_id}");
    let active=sqlx::query(&format!("SELECT p.id,p.pair_type,p.metadata,p.left_bill_id,p.right_bill_id,p.created_at,p.updated_at,p.version,{} AS relation FROM matching_pairs p LEFT JOIN import_decision_groups g ON g.id=p.decision_group_id AND g.user_id=p.user_id AND g.group_type='ledger_transfer' WHERE p.user_id=$1 AND p.status='active' AND (p.left_bill_id=ANY($2) OR p.right_bill_id=ANY($2)) ORDER BY p.id",super::transfer_relations::RELATION_JSON))
        .bind(user_id).bind(vec![left,right]).fetch_all(&mut *tx).await.map_err(DbError::from)?;
    if let Some(pair) = active.first() {
        if active.len() == 1
            && action == "accept"
            && pair
                .try_get::<String, _>("pair_type")
                .map_err(DbError::from)?
                == "transfer"
            && pair
                .try_get::<i64, _>("left_bill_id")
                .map_err(DbError::from)?
                == left
            && pair
                .try_get::<i64, _>("right_bill_id")
                .map_err(DbError::from)?
                == right
        {
            return Ok(
                json!({"candidateId":candidate_id,"action":action,"pair":postgres_pair_summary_from_row(pair,Some(bill_id))?}),
            );
        }
        return Err(MatchingRuntimeError::Conflict(
            "Bills already belong to an existing pair".into(),
        ));
    }
    let suppressed:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM matching_suppressions WHERE user_id=$1 AND pair_type='transfer' AND ((left_bill_id=$2 AND right_bill_id=$3) OR (left_bill_id=$3 AND right_bill_id=$2)))")
        .bind(user_id).bind(left).bind(right).fetch_one(&mut *tx).await.map_err(DbError::from)?;
    if suppressed {
        return if action == "reject" {
            Ok(json!({"candidateId":candidate_id,"action":action,"suppressed":true}))
        } else {
            Err(MatchingRuntimeError::Conflict(
                "Transfer candidate is suppressed".into(),
            ))
        };
    }
    let candidates = transfer_candidates_on_connection(&mut tx, user_id, bill_id).await?;
    if !candidates
        .iter()
        .any(|candidate| candidate["candidateId"] == candidate_id)
    {
        return Err(MatchingRuntimeError::Conflict(
            "Transfer evidence changed; refresh candidates".into(),
        ));
    }
    let mut result = json!({"candidateId":candidate_id,"action":action});
    if action == "accept" {
        result["pair"] = create_matching_pair_on_tx(&mut tx, user_id, left, right, "transfer")
            .await?["pair"]
            .clone();
    } else {
        sqlx::query("INSERT INTO matching_suppressions(user_id,left_bill_id,right_bill_id,suppression_key,pair_type,reason) VALUES($1,$2,$3,$4,'transfer','Explicit user rejection')")
            .bind(user_id).bind(left).bind(right).bind(format!("transfer:{left}:{right}")).execute(&mut *tx).await.map_err(DbError::from)?;
        result["suppressed"] = json!(true);
    }
    if action == "reject" {
        super::transfer_relation_commands::record_pair_event_on_tx(&mut tx,user_id,None,action,
            json!({"candidateId":candidate_id,"billId":bill_id,"candidateBillId":candidate_bill_id,"expectedTransferState":expected})).await?;
    }
    tx.commit().await.map_err(DbError::from)?;
    Ok(result)
}

/// Removes an explicit transfer-pair suppression so the candidate pair can be reviewed again.
pub async fn clear_postgres_transfer_candidate_suppression(
    pool: &PostgresPool,
    user: UserId,
    bill_id: i64,
    candidate_bill_id: i64,
    expected: Option<&TransferCandidateVersions>,
    expected_suppression_id: Option<i64>,
) -> MatchingResult<Value> {
    if let Some(expected) = expected {
        if !expected.is_valid() {
            return Err(MatchingRuntimeError::BadRequest(
                "Invalid transfer candidate versions".into(),
            ));
        }
    }
    if expected_suppression_id.is_some_and(|id| id <= 0) {
        return Err(MatchingRuntimeError::BadRequest(
            "Invalid transfer suppression identity".into(),
        ));
    }
    let user_id = i64::try_from(user.get())
        .map_err(|_| MatchingRuntimeError::BadRequest("Invalid user".into()))?;
    let (left, right) = normalize_transfer_pair_bill_ids(bill_id, candidate_bill_id)
        .map_err(|message| MatchingRuntimeError::BadRequest(message.into()))?;
    let mut tx = pool.begin().await.map_err(DbError::from)?;
    let bills = lock_matching_bills_on_tx(&mut tx, user_id, left, right).await?;
    if let Some(expected) = expected {
        let account_ids = bills
            .iter()
            .map(|row| {
                row.try_get::<Option<i64>, _>("source_account_id")
                    .map_err(DbError::from)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let accounts = sqlx::query(
            "SELECT id,version FROM accounts WHERE user_id=$1 AND id=ANY($2) ORDER BY id FOR SHARE",
        )
        .bind(user_id)
        .bind(account_ids)
        .fetch_all(&mut *tx)
        .await
        .map_err(DbError::from)?;
        for row in &bills {
            let is_anchor = row.try_get::<i64, _>("id").map_err(DbError::from)? == bill_id;
            let version = row.try_get::<i64, _>("version").map_err(DbError::from)?;
            let account_id = row
                .try_get::<Option<i64>, _>("source_account_id")
                .map_err(DbError::from)?;
            let account_version = accounts
                .iter()
                .find(|account| account.try_get::<i64, _>("id").ok() == account_id)
                .and_then(|account| account.try_get::<i64, _>("version").ok());
            let (wanted_bill, wanted_account) = if is_anchor {
                (expected.bill_version, expected.account_version)
            } else {
                (
                    expected.candidate_bill_version,
                    expected.candidate_account_version,
                )
            };
            if version != wanted_bill || account_version != Some(wanted_account) {
                return Err(MatchingRuntimeError::Conflict(
                    "Transfer evidence changed; refresh candidates".into(),
                ));
            }
        }
    }
    let current_suppression_ids: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM matching_suppressions WHERE user_id=$1 AND pair_type='transfer' AND ((left_bill_id=$2 AND right_bill_id=$3) OR (left_bill_id=$3 AND right_bill_id=$2)) ORDER BY id FOR UPDATE",
    )
    .bind(user_id)
    .bind(left)
    .bind(right)
    .fetch_all(&mut *tx)
    .await
    .map_err(DbError::from)?;
    let replayed = if current_suppression_ids.is_empty() {
        true
    } else if let Some(wanted_id) = expected_suppression_id {
        if !current_suppression_ids.contains(&wanted_id) {
            return Err(MatchingRuntimeError::Conflict(
                "Transfer suppression changed; refresh candidates".into(),
            ));
        }
        sqlx::query("DELETE FROM matching_suppressions WHERE user_id=$1 AND id=$2")
            .bind(user_id)
            .bind(wanted_id)
            .execute(&mut *tx)
            .await
            .map_err(DbError::from)?;
        false
    } else {
        sqlx::query(
            "DELETE FROM matching_suppressions WHERE user_id=$1 AND pair_type='transfer' AND ((left_bill_id=$2 AND right_bill_id=$3) OR (left_bill_id=$3 AND right_bill_id=$2))",
        )
        .bind(user_id)
        .bind(left)
        .bind(right)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from)?;
        false
    };
    let candidate_id = format!("bill:{bill_id}:transfer:{candidate_bill_id}");
    if !replayed {
        super::transfer_relation_commands::record_pair_event_on_tx(
            &mut tx,
            user_id,
            None,
            "clear",
            json!({"candidateId":candidate_id,"billId":bill_id,"candidateBillId":candidate_bill_id,"expectedTransferState":expected,"expectedSuppressionId":expected_suppression_id}),
        )
        .await?;
    }
    tx.commit().await.map_err(DbError::from)?;
    Ok(json!({
        "candidateId": candidate_id,
        "action": "clear",
        "cleared": true,
        "suppressed": false,
        "replayed": replayed,
    }))
}
