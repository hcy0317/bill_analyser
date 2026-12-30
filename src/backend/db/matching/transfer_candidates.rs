use bill_analyser_core::build_transfer_pair_candidate;
use serde_json::{json, Value};
use sqlx::Row;

use super::{MatchingResult, MatchingRuntimeError};
use crate::{DbError, PostgresPool};

// Candidate discovery is read-only. No ranking authorizes a relation or ledger write.
pub(super) async fn transfer_candidates(
    pool: &PostgresPool,
    user_id: i64,
    bill_id: i64,
) -> MatchingResult<Vec<Value>> {
    let mut connection = pool.acquire().await.map_err(DbError::from)?;
    transfer_candidates_on_connection(&mut connection, user_id, bill_id).await
}

pub(super) async fn transfer_candidates_on_connection(
    connection: &mut sqlx::PgConnection,
    user_id: i64,
    bill_id: i64,
) -> MatchingResult<Vec<Value>> {
    let rows = sqlx::query(
        r#"
        SELECT jsonb_build_object(
            'id', a.id, 'date', to_char(a.occurred_at AT TIME ZONE 'Asia/Shanghai', 'YYYY-MM-DD HH24:MI:SS'),
            'type', a.transaction_type, 'amount_cents', CASE WHEN a.direction='expense' THEN -a.amount_cents ELSE a.amount_cents END,
            'source_account_id', aa.id
        ) AS anchor, jsonb_build_object(
            'id', b.id, 'date', to_char(b.occurred_at AT TIME ZONE 'Asia/Shanghai', 'YYYY-MM-DD HH24:MI:SS'),
            'type', b.transaction_type, 'amount_cents', CASE WHEN b.direction='expense' THEN -b.amount_cents ELSE b.amount_cents END,
            'source_account_id', ba.id, 'counterparty', b.merchant,
            'description', b.description, 'payment_method', b.payment_method
        ) AS candidate, aa.currency, jsonb_build_object(
            'billVersion',a.version,'candidateBillVersion',b.version,
            'accountVersion',aa.version,'candidateAccountVersion',ba.version
        ) AS expected_transfer_state
        FROM bills a
        JOIN accounts aa ON aa.id=COALESCE(a.source_account_id,a.account_id) AND aa.user_id=a.user_id AND aa.is_active
        JOIN bills b ON b.user_id=a.user_id AND b.id<>a.id
            AND b.occurred_at BETWEEN a.occurred_at - INTERVAL '5 minutes' AND a.occurred_at + INTERVAL '5 minutes'
            AND b.direction<>a.direction
            AND b.amount_cents::numeric BETWEEN a.amount_cents::numeric-1 AND a.amount_cents::numeric+1
        JOIN accounts ba ON ba.id=COALESCE(b.source_account_id,b.account_id) AND ba.user_id=b.user_id AND ba.is_active
        WHERE a.user_id=$1 AND a.id=$2 AND NOT a.is_deleted AND NOT b.is_deleted
            AND a.amount_cents>0 AND b.amount_cents>0 AND aa.id<>ba.id
            AND aa.currency ~ '^[A-Z]{3}$' AND ba.currency=aa.currency
            AND COALESCE(NULLIF(UPPER(BTRIM(a.standard_payload->>'currency')),''),aa.currency)=aa.currency
            AND COALESCE(NULLIF(UPPER(BTRIM(b.standard_payload->>'currency')),''),ba.currency)=ba.currency
            AND a.transaction_type IN (a.direction,CASE a.direction WHEN 'income' THEN '收入' ELSE '支出' END)
            AND b.transaction_type IN (b.direction,CASE b.direction WHEN 'income' THEN '收入' ELSE '支出' END)
            AND COALESCE(a.target_account_id,a.transfer_target_account_id) IS NULL
            AND COALESCE(b.target_account_id,b.transfer_target_account_id) IS NULL
            AND (NULLIF(a.source_hash,'') IS NULL OR a.source_hash IS DISTINCT FROM b.source_hash)
            AND NOT EXISTS (SELECT 1 FROM matching_pairs p WHERE p.user_id=a.user_id AND p.status='active'
                AND (p.left_bill_id IN (a.id,b.id) OR p.right_bill_id IN (a.id,b.id)))
            AND NOT EXISTS (SELECT 1 FROM import_decision_groups g JOIN import_decision_group_members m ON m.group_id=g.id
                WHERE g.user_id=a.user_id AND g.group_type='ledger_transfer' AND g.decision_status='accepted'
                    AND g.signal_payload->>'schemaVersion' IS DISTINCT FROM '1' AND m.history_bill_id IN (a.id,b.id))
            AND NOT EXISTS (SELECT 1 FROM matching_suppressions s WHERE s.user_id=a.user_id AND s.pair_type='transfer'
                AND ((s.left_bill_id=a.id AND s.right_bill_id=b.id) OR (s.left_bill_id=b.id AND s.right_bill_id=a.id)))
        ORDER BY b.occurred_at,b.id LIMIT 201
        "#,
    )
    .bind(user_id)
    .bind(bill_id)
    .fetch_all(connection)
    .await
    .map_err(DbError::from)?;
    // Do not silently turn a truncated neighborhood into a unique candidate.
    if rows.len() > 200 {
        return Err(MatchingRuntimeError::Conflict(
            "Too many transfer candidates; narrow the source data before review".to_string(),
        ));
    }
    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let anchor: Value = row.try_get("anchor").map_err(DbError::from)?;
        let bill: Value = row.try_get("candidate").map_err(DbError::from)?;
        let currency: String = row.try_get("currency").map_err(DbError::from)?;
        let expected: Value = row
            .try_get("expected_transfer_state")
            .map_err(DbError::from)?;
        let Some(candidate) = anchor
            .as_object()
            .zip(bill.as_object())
            .and_then(|(anchor, bill)| build_transfer_pair_candidate(anchor, bill))
        else {
            continue;
        };
        let mut snapshot = candidate["bill"].clone();
        snapshot["amountCents"] = snapshot["amount_cents"].clone();
        candidates.push(json!({
            "candidateId": candidate["candidate_id"], "kind": "transfer",
            "billId": candidate["bill_id"], "bill": snapshot, "currency": currency,
            "score": candidate["score"], "level": candidate["level"], "reason": candidate["reason"],
            "reviewable": true, "expectedTransferState": expected,
            "summary": "Transfer evidence only; no automatic pairing",
        }));
    }
    Ok(candidates)
}

pub(super) async fn suppressed_transfer_candidates(
    pool: &PostgresPool,
    user_id: i64,
    bill_id: i64,
) -> MatchingResult<Vec<Value>> {
    let rows = sqlx::query(
        r#"
        SELECT s.id AS suppression_id,
               b.id AS candidate_bill_id,
               COALESCE(s.reason, 'Explicit user rejection') AS reason,
               aa.currency,
               jsonb_build_object(
                   'id', b.id,
                   'date', to_char(b.occurred_at AT TIME ZONE 'Asia/Shanghai', 'YYYY-MM-DD HH24:MI:SS'),
                   'type', b.transaction_type,
                   'amount_cents', CASE WHEN b.direction='expense' THEN -b.amount_cents ELSE b.amount_cents END,
                   'amountCents', CASE WHEN b.direction='expense' THEN -b.amount_cents ELSE b.amount_cents END,
                   'source_account_id', COALESCE(ba.id, 0),
                   'destination_account_id', COALESCE(b.target_account_id, b.transfer_target_account_id, 0),
                   'counterparty', COALESCE(b.merchant, ''),
                   'description', COALESCE(b.description, ''),
                   'payment_method', COALESCE(b.payment_method, '')
               ) AS bill,
               jsonb_build_object(
                   'billVersion', a.version,
                   'candidateBillVersion', b.version,
                   'accountVersion', COALESCE(aa.version, 0),
                   'candidateAccountVersion', COALESCE(ba.version, 0)
               ) AS expected_transfer_state
        FROM matching_suppressions s
        JOIN bills a ON a.user_id = s.user_id AND a.id = $2 AND NOT a.is_deleted
        JOIN bills b ON b.user_id = s.user_id
         AND b.id = CASE WHEN s.left_bill_id = $2 THEN s.right_bill_id ELSE s.left_bill_id END
         AND NOT b.is_deleted
        LEFT JOIN accounts aa ON aa.id = COALESCE(a.source_account_id, a.account_id) AND aa.user_id = a.user_id
        LEFT JOIN accounts ba ON ba.id = COALESCE(b.source_account_id, b.account_id) AND ba.user_id = b.user_id
        WHERE s.user_id = $1
          AND s.pair_type = 'transfer'
          AND (s.left_bill_id = $2 OR s.right_bill_id = $2)
        ORDER BY s.id DESC
        LIMIT 50
        "#,
    )
    .bind(user_id)
    .bind(bill_id)
    .fetch_all(pool)
    .await
    .map_err(DbError::from)?;

    let mut suppressed = Vec::with_capacity(rows.len());
    for row in rows {
        let suppression_id: i64 = row.try_get("suppression_id").map_err(DbError::from)?;
        let candidate_bill_id: i64 = row.try_get("candidate_bill_id").map_err(DbError::from)?;
        let reason: String = row.try_get("reason").map_err(DbError::from)?;
        let currency: Option<String> = row.try_get("currency").map_err(DbError::from)?;
        let bill: Value = row.try_get("bill").map_err(DbError::from)?;
        let expected: Value = row
            .try_get("expected_transfer_state")
            .map_err(DbError::from)?;
        suppressed.push(json!({
            "candidateId": format!("bill:{bill_id}:transfer:{candidate_bill_id}"),
            "suppressionId": suppression_id,
            "kind": "transfer",
            "billId": candidate_bill_id,
            "bill": bill,
            "currency": currency,
            "score": 0.0,
            "level": "suppressed",
            "reason": reason,
            "reviewable": true,
            "suppressed": true,
            "expectedTransferState": expected,
            "summary": "Suppressed transfer candidate",
        }));
    }
    Ok(suppressed)
}
