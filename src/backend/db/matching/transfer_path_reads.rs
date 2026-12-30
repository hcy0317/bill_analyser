use super::transfer_path_evidence::TransferPathSelection;
use super::transfer_relations::{load_ledger_members_readonly, RELATION_JSON};
use super::{MatchingResult, MatchingRuntimeError};
use crate::{DbError, PostgresPool};
use bill_analyser_core::{matching::transfer_path::TransferPathHopKind, UserId};
use serde_json::{json, Value};
use sqlx::Row;
use std::collections::{BTreeMap, BTreeSet};

struct RawPathCandidate {
    kind: TransferPathHopKind,
    id: i64,
    version: i64,
    members: Vec<Value>,
    settlement: Option<Value>,
}

/// Explicit bill lookup makes cross-batch continuation independent of preview-session lifetime.
pub async fn query_postgres_transfer_path_context(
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
    let anchor = sqlx::query(
        "SELECT transaction_type, version FROM bills WHERE user_id=$1 AND id=$2 AND NOT is_deleted",
    )
    .bind(user)
    .bind(bill_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(DbError::from)?
    .ok_or_else(|| MatchingRuntimeError::NotFound("Path bill not found".into()))?;
    let kind: Option<String> = anchor.try_get("transaction_type").map_err(DbError::from)?;
    let anchor_version: i64 = anchor.try_get("version").map_err(DbError::from)?;
    let groups:Vec<Value>=sqlx::query_scalar(&format!("SELECT {RELATION_JSON} FROM import_decision_groups g WHERE g.user_id=$1 AND g.group_type='ledger_transfer' AND EXISTS(SELECT 1 FROM import_decision_group_members m WHERE m.group_id=g.id AND m.history_bill_id=$2) ORDER BY (g.decision_status='accepted') DESC,g.id DESC LIMIT 101"))
        .bind(user).bind(bill_id).fetch_all(&mut *tx).await.map_err(DbError::from)?;
    let truncated = groups.len() > 100;
    let mut raw_candidates: Vec<RawPathCandidate> = Vec::new();
    if matches!(kind.as_deref(), Some("transfer" | "转账")) {
        let members = load_ledger_members_readonly(&mut tx, user, &[bill_id]).await?;
        raw_candidates.push(RawPathCandidate {
            kind: TransferPathHopKind::Bill,
            id: bill_id,
            version: anchor_version,
            members,
            settlement: None,
        });
    }
    let mut paths = Vec::new();
    for group in groups.into_iter().take(100) {
        if group["schemaVersion"] == 3 && group["kind"] == "path" {
            paths.push(group);
        } else if group["status"] == "accepted"
            && group["stale"] == false
            && ((group["schemaVersion"] == 1 && group["kind"] == "one_to_one")
                || (group["schemaVersion"] == 2 && group["kind"] == "allocation")
                || (group["schemaVersion"] == 4 && group["kind"] == "settlement"))
        {
            if let (Some(id), Some(version), Some(members)) = (
                group["groupId"].as_i64(),
                group["groupVersion"].as_i64(),
                group["members"].as_array().cloned(),
            ) {
                let settlement = (group["schemaVersion"] == 4)
                    .then(|| group["request"]["settlement"]["evidence"].clone());
                raw_candidates.push(RawPathCandidate {
                    kind: TransferPathHopKind::Group,
                    id,
                    version,
                    members,
                    settlement,
                });
            }
        }
    }
    let options_truncated = raw_candidates.len() > 20;
    raw_candidates.truncate(20);
    let mut member_bill_ids = BTreeSet::new();
    for candidate in &raw_candidates {
        for member in &candidate.members {
            if let Some(id) = member["billId"].as_i64() {
                member_bill_ids.insert(id);
            }
        }
    }
    let mut times = BTreeMap::new();
    if !member_bill_ids.is_empty() {
        let id_vec: Vec<i64> = member_bill_ids.into_iter().collect();
        let dates = sqlx::query(
            "SELECT id,(extract(epoch FROM occurred_at)*1000000)::bigint AS time FROM bills WHERE user_id=$1 AND id=ANY($2) AND NOT is_deleted",
        )
        .bind(user)
        .bind(&id_vec)
        .fetch_all(&mut *tx)
        .await
        .map_err(DbError::from)?;
        for row in dates {
            times.insert(
                row.try_get::<i64, _>("id").map_err(DbError::from)?,
                row.try_get::<i64, _>("time").map_err(DbError::from)?,
            );
        }
    }
    let mut options = Vec::new();
    for RawPathCandidate {
        kind,
        id,
        version,
        mut members,
        settlement,
    } in raw_candidates
    {
        if !(2..=20).contains(&members.len()) {
            continue;
        }
        let mut valid = true;
        for member in &mut members {
            let Some(member_bill_id) = member["billId"].as_i64() else {
                valid = false;
                break;
            };
            let Some(time) = times.get(&member_bill_id) else {
                valid = false;
                break;
            };
            if member["accountActive"] != true || member["currencyConsistent"] != true {
                valid = false;
                break;
            }
            member["occurredAt"] = json!(time);
        }
        if !valid {
            continue;
        }
        let mut evidence = json!({"version": version, "members": members});
        if let Some(settlement) = settlement {
            evidence["settlement"] = settlement;
        }
        options.push(TransferPathSelection {
            kind,
            id,
            expected_evidence: evidence,
        });
    }
    let neighbors=sqlx::query("SELECT b.id,b.description,to_char(b.occurred_at AT TIME ZONE 'Asia/Shanghai','YYYY-MM-DD HH24:MI:SS') AS date FROM bills b JOIN bills a ON a.user_id=b.user_id AND a.id=$2 WHERE b.user_id=$1 AND NOT b.is_deleted AND b.id<>a.id AND b.occurred_at BETWEEN a.occurred_at-interval '30 days' AND a.occurred_at+interval '30 days' AND (b.source_account_id IN(a.source_account_id,a.target_account_id) OR b.target_account_id IN(a.source_account_id,a.target_account_id)) ORDER BY b.occurred_at,b.id LIMIT 101")
        .bind(user).bind(bill_id).fetch_all(&mut *tx).await.map_err(DbError::from)?;
    let candidates_truncated = neighbors.len() > 100;
    let mut summaries = Vec::new();
    for row in neighbors.into_iter().take(100) {
        summaries.push(json!({"billId":row.try_get::<i64,_>("id").map_err(DbError::from)?,"description":row.try_get::<Option<String>,_>("description").map_err(DbError::from)?,"date":row.try_get::<String,_>("date").map_err(DbError::from)?}));
    }
    tx.commit().await.map_err(DbError::from)?;
    Ok(
        json!({"billId":bill_id,"options":options,"paths":paths,"neighbors":summaries,"groupsTruncated":truncated || options_truncated,"candidatesTruncated":candidates_truncated}),
    )
}
