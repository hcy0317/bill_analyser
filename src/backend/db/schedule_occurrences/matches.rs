use super::invalid;
use crate::{DbResult, PostgresPool};
use bill_analyser_core::{
    schedules::{settle_occurrence_amounts, OccurrenceAmounts},
    TransactionType,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{postgres::PgRow, Row};
use std::collections::BTreeMap;

mod candidates;
pub use candidates::{occurrence_bill_candidates, ActualBillCandidate, ActualBillCandidates};

// Shared by binding, candidate hints and the aggregate read model; conflicting raw units never inherit catalog units silently.
const CURRENCY_EVIDENCE_SQL:&str = "COALESCE(a.currency ~ '^[A-Z]{3}$' AND (b.standard_payload->'currency' IS NULL OR b.standard_payload->'currency'='null'::jsonb OR (jsonb_typeof(b.standard_payload->'currency')='string' AND (btrim(b.standard_payload->>'currency')='' OR upper(btrim(b.standard_payload->>'currency'))=a.currency))),false)";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkOccurrenceBill {
    pub operation_key: String,
    pub expected_version: i64,
    pub bill_id: i64,
    pub expected_bill_version: i64,
    pub amount_cents: i64,
    pub effect: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OccurrenceMatch {
    pub id: i64,
    pub bill_id: Option<i64>,
    pub bill_identity: i64,
    pub amount_cents: i64,
    pub effect: String,
    pub active: bool,
    pub bill_snapshot: Value,
    pub evidence_state: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OccurrenceMatchReport {
    pub occurrence_id: i64,
    pub version: i64,
    pub amounts: OccurrenceAmounts,
    pub matches: Vec<OccurrenceMatch>,
    pub has_more_matches: bool,
}

// One statement reads source evidence and capacities consistently across all requested periods.
// Category/comment edits do not invalidate payment evidence. Financial identity or over-capacity does.
fn evidence_cte() -> String {
    format!(
        r#"WITH used AS (
        SELECT bill_id,SUM(amount_cents)::numeric AS amount FROM schedule_occurrence_matches
        WHERE user_id=$1 AND active AND bill_id IS NOT NULL GROUP BY bill_id
    ), evidence AS (
        SELECT m.*, CASE
            WHEN NOT m.active THEN 'revoked'
            WHEN b.id IS NULL OR b.is_deleted THEN 'deleted'
            WHEN COALESCE(b.source_account_id,b.account_id)::text IS DISTINCT FROM m.bill_snapshot->>'sourceAccountId'
              OR COALESCE(b.target_account_id,b.transfer_target_account_id)::text IS DISTINCT FROM m.bill_snapshot->>'targetAccountId'
              OR b.transaction_type IS DISTINCT FROM m.bill_snapshot->>'transactionType'
              OR b.direction IS DISTINCT FROM m.bill_snapshot->>'direction'
              OR a.currency IS DISTINCT FROM m.bill_snapshot->>'currency'
              OR NOT {currency}
              OR used.amount > ABS(b.amount_cents::numeric) THEN 'stale'
            ELSE 'valid' END AS evidence_state
        FROM schedule_occurrence_matches m
        LEFT JOIN bills b ON b.id=m.bill_id AND b.user_id=m.user_id
        LEFT JOIN accounts a ON a.id=COALESCE(b.source_account_id,b.account_id) AND a.user_id=m.user_id
        LEFT JOIN used ON used.bill_id=m.bill_id
        WHERE m.user_id=$1 AND ($2::bigint[] IS NULL OR m.occurrence_id=ANY($2))
    ) "#,
        currency = CURRENCY_EVIDENCE_SQL
    )
}

fn totals_cte() -> String {
    format!("{}, totals AS (SELECT occurrence_id, COALESCE(SUM(amount_cents) FILTER(WHERE evidence_state='valid' AND effect='payment'),0) AS payments, COALESCE(SUM(amount_cents) FILTER(WHERE evidence_state='valid' AND effect='refund'),0) AS refunds, BOOL_OR(evidence_state='stale') AS requires_review FROM evidence GROUP BY occurrence_id) ",evidence_cte())
}

fn amounts_from_row(expected: i64, row: &PgRow) -> DbResult<OccurrenceAmounts> {
    let parse = |key| -> DbResult<i128> {
        row.try_get::<String, _>(key)?
            .parse()
            .map_err(|_| invalid("occurrence amount overflow"))
    };
    settle_occurrence_amounts(
        expected,
        parse("payments")?,
        parse("refunds")?,
        row.try_get("requires_review")?,
    )
    .map_err(invalid)
}

pub(super) async fn list_with_amounts(
    pool: &PostgresPool,
    user: i64,
    status: Option<&str>,
    limit: i64,
    offset: i64,
) -> DbResult<Vec<super::Occurrence>> {
    // Filter before LIMIT: fully matched history cannot hide later open periods.
    let sql=format!("{} SELECT o.*,COALESCE(t.payments,0)::text AS payments,COALESCE(t.refunds,0)::text AS refunds,COALESCE(t.requires_review,false) AS requires_review FROM schedule_occurrences o LEFT JOIN totals t ON t.occurrence_id=o.id WHERE o.user_id=$1 AND ($3::text IS NULL OR o.status=$3 OR ($3='active' AND o.status<>'skipped' AND (o.status='pending' OR COALESCE(t.requires_review,false) OR o.amount_cents>GREATEST(COALESCE(t.payments,0)-COALESCE(t.refunds,0),0))) OR ($3='completed' AND o.status='to_match' AND NOT COALESCE(t.requires_review,false) AND o.amount_cents<=GREATEST(COALESCE(t.payments,0)-COALESCE(t.refunds,0),0))) ORDER BY o.expected_date,o.id LIMIT $4 OFFSET $5",totals_cte());
    sqlx::query(&sql)
        .bind(user)
        .bind(Option::<Vec<i64>>::None)
        .bind(status)
        .bind(limit)
        .bind(offset)
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|row| {
            let amounts = amounts_from_row(row.try_get("amount_cents")?, &row)?;
            let mut period = super::occurrence(row)?;
            period.amounts = Some(amounts);
            Ok(period)
        })
        .collect()
}

fn expected_period_amounts(periods: &[(i64, i64)]) -> BTreeMap<i64, i64> {
    let mut expected = BTreeMap::new();
    for &(id, amount) in periods {
        // Matched rows historically use the first amount, unlike unmatched defaults below.
        expected.entry(id).or_insert(amount);
    }
    expected
}

pub(crate) async fn period_amounts_on_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user: i64,
    periods: &[(i64, i64)],
) -> DbResult<BTreeMap<i64, OccurrenceAmounts>> {
    let expected = expected_period_amounts(periods);
    let ids = expected.keys().copied().collect::<Vec<_>>();
    let sql = format!(
        "{} SELECT occurrence_id,payments::text,refunds::text,requires_review FROM totals",
        totals_cte()
    );
    let rows = sqlx::query(&sql)
        .bind(user)
        .bind(&ids)
        .fetch_all(&mut **tx)
        .await?;
    let mut totals = BTreeMap::new();
    for &(id, amount) in periods {
        totals.insert(
            id,
            settle_occurrence_amounts(amount, 0, 0, false).map_err(invalid)?,
        );
    }
    for row in rows {
        let id: i64 = row.try_get("occurrence_id")?;
        let amount = *expected
            .get(&id)
            .ok_or_else(|| invalid("unknown occurrence"))?;
        totals.insert(id, amounts_from_row(amount, &row)?);
    }
    Ok(totals)
}

fn match_from_row(row: PgRow) -> DbResult<OccurrenceMatch> {
    Ok(OccurrenceMatch {
        id: row.try_get("id")?,
        bill_id: row.try_get("bill_id")?,
        bill_identity: row.try_get("bill_identity")?,
        amount_cents: row.try_get("amount_cents")?,
        effect: row.try_get("effect")?,
        active: row.try_get("active")?,
        bill_snapshot: row.try_get("bill_snapshot")?,
        evidence_state: row.try_get("evidence_state")?,
    })
}

pub async fn occurrence_match_report(
    pool: &PostgresPool,
    user: i64,
    id: i64,
) -> DbResult<Option<OccurrenceMatchReport>> {
    occurrence_match_report_page(pool, user, id, 0).await
}

pub async fn occurrence_match_report_page(
    pool: &PostgresPool,
    user: i64,
    id: i64,
    offset: i64,
) -> DbResult<Option<OccurrenceMatchReport>> {
    if offset < 0 {
        return Err(invalid("Invalid occurrence history offset"));
    }
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let Some(row) = sqlx::query(
        "SELECT version,amount_cents FROM schedule_occurrences WHERE user_id=$1 AND id=$2",
    )
    .bind(user)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(None);
    };
    let amounts = period_amounts_on_tx(&mut tx, user, &[(id, row.try_get("amount_cents")?)])
        .await?
        .remove(&id)
        .ok_or_else(|| invalid("unknown occurrence"))?;
    let sql = format!(
        "{} SELECT * FROM evidence ORDER BY active DESC,id DESC LIMIT 51 OFFSET $3",
        evidence_cte()
    );
    let mut matches = sqlx::query(&sql)
        .bind(user)
        .bind(vec![id])
        .bind(offset)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(match_from_row)
        .collect::<DbResult<Vec<_>>>()?;
    let has_more_matches = matches.len() > 50;
    matches.truncate(50);
    tx.commit().await?;
    Ok(Some(OccurrenceMatchReport {
        occurrence_id: id,
        version: row.try_get("version")?,
        amounts,
        matches,
        has_more_matches,
    }))
}

async fn bill_on_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user: i64,
    id: i64,
) -> DbResult<Option<PgRow>> {
    let sql=format!("SELECT b.*,a.currency,a.is_active AS account_active,{CURRENCY_EVIDENCE_SQL} AS currency_consistent FROM bills b LEFT JOIN accounts a ON a.id=COALESCE(b.source_account_id,b.account_id) AND a.user_id=b.user_id WHERE b.user_id=$1 AND b.id=$2 FOR UPDATE OF b");
    sqlx::query(&sql)
        .bind(user)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(Into::into)
}

fn bill_snapshot(row: &PgRow) -> DbResult<Value> {
    let source = row
        .try_get::<Option<i64>, _>("source_account_id")?
        .or(row.try_get("account_id")?);
    let target = row
        .try_get::<Option<i64>, _>("target_account_id")?
        .or(row.try_get("transfer_target_account_id")?);
    Ok(
        json!({"id":row.try_get::<i64,_>("id")?,"version":row.try_get::<i64,_>("version")?,
        "sourceAccountId":source.map(|id|id.to_string()),"targetAccountId":target.map(|id|id.to_string()),
        "transactionType":row.try_get::<String,_>("transaction_type")?,"direction":row.try_get::<String,_>("direction")?,
        "currency":row.try_get::<Option<String>,_>("currency")?,"amountCents":row.try_get::<i64,_>("amount_cents")?,
        "date":row.try_get::<chrono::DateTime<chrono::Utc>,_>("occurred_at")?,"description":row.try_get::<Option<String>,_>("description")?}),
    )
}

fn validate_evidence(
    period: &PgRow,
    bill: &PgRow,
    expected_bill_version: i64,
    effect: &str,
) -> DbResult<Value> {
    if bill.try_get::<bool, _>("is_deleted")?
        || bill.try_get::<Option<bool>, _>("account_active")? != Some(true)
    {
        return Err(invalid("Actual bill or account is unavailable"));
    }
    if bill.try_get::<i64, _>("version")? != expected_bill_version {
        return Err(invalid("OCCURRENCE_VERSION_CONFLICT"));
    }
    if !bill.try_get::<bool, _>("currency_consistent")? {
        return Err(invalid(
            "Actual bill currency evidence is conflicting or unknown",
        ));
    }
    let template: Value = period.try_get("template_snapshot")?;
    let snapshot = bill_snapshot(bill)?;
    let currency = template
        .get("sourceCurrency")
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| invalid("Occurrence currency is unknown"))?;
    if snapshot["currency"].as_str() != Some(currency) {
        return Err(invalid("Occurrence and actual bill currencies differ"));
    }
    let planned = template
        .get("type")
        .map(|v| {
            v.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| v.to_string())
        })
        .unwrap_or_default();
    let planned = TransactionType::from_backend_name(&planned)
        .map_err(|_| invalid("Unknown occurrence type"))?;
    let actual = TransactionType::from_backend_name(
        snapshot["transactionType"].as_str().unwrap_or_default(),
    )
    .map_err(|_| invalid("Unknown actual bill type"))?;
    if actual == TransactionType::Transfer
        && (snapshot["sourceAccountId"].is_null()
            || snapshot["targetAccountId"].is_null()
            || snapshot["sourceAccountId"] == snapshot["targetAccountId"])
    {
        return Err(invalid("Actual transfer legs are incomplete"));
    }
    let compatible = if planned == TransactionType::Transfer && actual == TransactionType::Transfer
    {
        let destination = template
            .get("destinationAccountId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && *id != "0");
        destination.is_some()
            && destination
                == snapshot[if effect == "payment" {
                    "targetAccountId"
                } else {
                    "sourceAccountId"
                }]
                .as_str()
    } else if effect == "payment" {
        planned == actual
    } else {
        matches!(
            (planned, actual),
            (TransactionType::Expense, TransactionType::Income)
                | (TransactionType::Income, TransactionType::Expense)
        )
    };
    if !compatible {
        return Err(invalid(
            "Actual bill does not match the selected payment or refund direction",
        ));
    }
    Ok(snapshot)
}

pub async fn link_occurrence_bill(
    pool: &PostgresPool,
    user: i64,
    period_id: i64,
    command: &LinkOccurrenceBill,
) -> DbResult<Option<OccurrenceMatchReport>> {
    if command.operation_key.trim().is_empty()
        || command.operation_key.len() > 128
        || command.expected_version <= 0
        || command.expected_bill_version <= 0
        || command.amount_cents <= 0
        || !matches!(command.effect.as_str(), "payment" | "refund")
    {
        return Err(invalid("Invalid occurrence allocation"));
    }
    let payload = json!(command);
    let mut tx = pool.begin().await?;
    // Serialize command identity without a second operation store; receipt survives unlink.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(format!("schedule-match:{user}:{}", command.operation_key))
        .execute(&mut *tx)
        .await?;
    if let Some(old)=sqlx::query("SELECT occurrence_id,command FROM schedule_occurrence_matches WHERE user_id=$1 AND operation_key=$2").bind(user).bind(&command.operation_key).fetch_optional(&mut *tx).await? {
        if old.try_get::<i64,_>("occurrence_id")? != period_id || old.try_get::<Value,_>("command")? != payload { return Err(invalid("Operation identity has a different allocation")); }
        tx.commit().await?; return occurrence_match_report(pool,user,period_id).await;
    }
    // All association writers lock bill before occurrence, including unlink.
    let Some(bill) = bill_on_tx(&mut tx, user, command.bill_id).await? else {
        return Ok(None);
    };
    let Some(period) =
        sqlx::query("SELECT * FROM schedule_occurrences WHERE user_id=$1 AND id=$2 FOR UPDATE")
            .bind(user)
            .bind(period_id)
            .fetch_optional(&mut *tx)
            .await?
    else {
        return Ok(None);
    };
    if period.try_get::<i64, _>("version")? != command.expected_version {
        return Err(invalid("OCCURRENCE_VERSION_CONFLICT"));
    }
    if period.try_get::<String, _>("status")? == "skipped" {
        return Err(invalid("Restore the skipped occurrence before allocating"));
    }
    let snapshot = validate_evidence(
        &period,
        &bill,
        command.expected_bill_version,
        &command.effect,
    )?;
    let capacity = bill
        .try_get::<i64, _>("amount_cents")?
        .checked_abs()
        .ok_or_else(|| invalid("Actual bill amount overflow"))?;
    let used:String=sqlx::query_scalar("SELECT COALESCE(SUM(amount_cents),0)::text FROM schedule_occurrence_matches WHERE user_id=$1 AND bill_id=$2 AND active").bind(user).bind(command.bill_id).fetch_one(&mut *tx).await?;
    let used = used
        .parse::<i128>()
        .map_err(|_| invalid("Actual bill capacity overflow"))?;
    if used
        .checked_add(i128::from(command.amount_cents))
        .ok_or_else(|| invalid("Actual bill capacity overflow"))?
        > i128::from(capacity)
    {
        return Err(invalid("Actual bill amount is already allocated"));
    }
    let gross:String=sqlx::query_scalar("SELECT COALESCE(SUM(amount_cents),0)::text FROM schedule_occurrence_matches WHERE occurrence_id=$1 AND effect=$2 AND active").bind(period_id).bind(&command.effect).fetch_one(&mut *tx).await?;
    let gross = gross
        .parse::<i128>()
        .map_err(|_| invalid("Occurrence amount overflow"))?;
    if gross
        .checked_add(i128::from(command.amount_cents))
        .ok_or_else(|| invalid("Occurrence amount overflow"))?
        > i128::from(i64::MAX)
    {
        return Err(invalid("Occurrence amount overflow"));
    }
    let duplicate:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM schedule_occurrence_matches WHERE occurrence_id=$1 AND bill_identity=$2 AND active)").bind(period_id).bind(command.bill_id).fetch_one(&mut *tx).await?;
    if duplicate {
        return Err(invalid(
            "Unlink the existing allocation before replacing it",
        ));
    }
    let match_id:i64=sqlx::query_scalar("INSERT INTO schedule_occurrence_matches(user_id,occurrence_id,bill_id,bill_identity,amount_cents,effect,bill_snapshot,operation_key,command) VALUES($1,$2,$3,$3,$4,$5,$6,$7,$8) RETURNING id")
        .bind(user).bind(period_id).bind(command.bill_id).bind(command.amount_cents).bind(&command.effect).bind(snapshot).bind(&command.operation_key).bind(payload).fetch_one(&mut *tx).await?;
    sqlx::query("UPDATE schedule_occurrences SET status='to_match',version=version+1,updated_at=now() WHERE id=$1").bind(period_id).execute(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO schedule_occurrence_events(occurrence_id,event_payload) VALUES($1,$2)",
    )
    .bind(period_id)
    .bind(json!({"action":"link_actual_bill","matchId":match_id,"command":command}))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    occurrence_match_report(pool, user, period_id).await
}

pub async fn unlink_occurrence_bill(
    pool: &PostgresPool,
    user: i64,
    period_id: i64,
    match_id: i64,
    expected_version: i64,
) -> DbResult<Option<OccurrenceMatchReport>> {
    if expected_version <= 0 {
        return Err(invalid("Invalid occurrence version"));
    }
    let mut tx = pool.begin().await?;
    let Some(first)=sqlx::query("SELECT bill_id FROM schedule_occurrence_matches WHERE user_id=$1 AND occurrence_id=$2 AND id=$3").bind(user).bind(period_id).bind(match_id).fetch_optional(&mut *tx).await? else { return Ok(None); };
    if let Some(bill) = first.try_get::<Option<i64>, _>("bill_id")? {
        bill_on_tx(&mut tx, user, bill).await?;
    }
    let Some(period) = sqlx::query(
        "SELECT version FROM schedule_occurrences WHERE user_id=$1 AND id=$2 FOR UPDATE",
    )
    .bind(user)
    .bind(period_id)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(None);
    };
    let active: bool =
        sqlx::query_scalar("SELECT active FROM schedule_occurrence_matches WHERE id=$1 FOR UPDATE")
            .bind(match_id)
            .fetch_one(&mut *tx)
            .await?;
    if !active {
        tx.commit().await?;
        return occurrence_match_report(pool, user, period_id).await;
    }
    if period.try_get::<i64, _>("version")? != expected_version {
        return Err(invalid("OCCURRENCE_VERSION_CONFLICT"));
    }
    sqlx::query("UPDATE schedule_occurrence_matches SET active=false,revoked_at=now() WHERE id=$1")
        .bind(match_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE schedule_occurrences SET version=version+1,updated_at=now() WHERE id=$1")
        .bind(period_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO schedule_occurrence_events(occurrence_id,event_payload) VALUES($1,$2)",
    )
    .bind(period_id)
    .bind(json!({"action":"unlink_actual_bill","matchId":match_id}))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    occurrence_match_report(pool, user, period_id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn period_lookup_matches_first_entry_for_unsorted_and_missing_ids() {
        let periods = [(9, 900), (2, 200), (9, 999), (5, 0), (2, 222)];
        let expected = expected_period_amounts(&periods);
        for id in [2, 5, 9, 100] {
            let first = periods.iter().find(|(key, _)| *key == id);
            assert_eq!(expected.get(&id), first.map(|(_, amount)| amount));
        }
    }

    #[test]
    fn empty_period_lookup_has_no_defaults() {
        assert!(expected_period_amounts(&[]).is_empty());
    }

    #[tokio::test]
    async fn postgres_period_totals_preserve_matched_and_unmatched_duplicates() -> DbResult<()> {
        let Ok(url) = std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL") else {
            return Ok(());
        };
        let pool = PostgresPool::connect(&url).await?;
        let mut tx = pool.begin().await?;
        sqlx::raw_sql(
            r#"
            CREATE TEMP TABLE accounts AS SELECT 1 AS user_id, 7 AS id, 'USD' AS currency;
            CREATE TEMP TABLE bills AS
                SELECT 1 AS user_id, 8 AS id, false AS is_deleted, 7 AS account_id,
                       NULL::int AS source_account_id, NULL::int AS target_account_id,
                       NULL::int AS transfer_target_account_id, 'expense' AS transaction_type,
                       'expense' AS direction, 1000 AS amount_cents, '{}'::jsonb AS standard_payload;
            CREATE TEMP TABLE schedule_occurrence_matches AS
                SELECT 1 AS user_id, 8 AS bill_id, id::bigint AS occurrence_id, cents AS amount_cents,
                       true AS active, 'payment' AS effect,
                       '{"sourceAccountId":"7","transactionType":"expense","direction":"expense","currency":"USD"}'::jsonb AS bill_snapshot
                FROM (VALUES (2, 40), (9, 110), (99, 20)) AS m(id, cents);
            "#,
        )
        .execute(&mut *tx)
        .await?;
        assert!(period_amounts_on_tx(&mut tx, 1, &[]).await?.is_empty());
        let periods = [(9, 100), (5, 200), (2, 300), (9, 400), (5, 500)];
        let totals = period_amounts_on_tx(&mut tx, 1, &periods).await?;
        assert_eq!(totals.len(), 3);
        assert_eq!(totals[&9].overpayment_cents, Some(10));
        assert_eq!(totals[&2].remaining_amount_cents, Some(260));
        assert_eq!(totals[&5].remaining_amount_cents, Some(500));
        tx.rollback().await?;
        Ok(())
    }
}
