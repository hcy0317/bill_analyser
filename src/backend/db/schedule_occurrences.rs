//! Durable scheduled occurrences. These commands never create or modify bills.
use bill_analyser_core::schedules::ScheduleRule;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{postgres::PgRow, Row};

use crate::{DbError, DbResult, PostgresPool};

pub mod matches;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Occurrence {
    pub id: i64,
    pub template_id: Option<i64>,
    pub plan_identity: i64,
    pub occurrence_date: NaiveDate,
    pub expected_date: NaiveDate,
    pub amount_cents: i64,
    pub status: String,
    pub comment: String,
    pub template_snapshot: Value,
    pub version: i64,
    #[serde(flatten)]
    pub amounts: Option<bill_analyser_core::schedules::OccurrenceAmounts>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OccurrenceChange {
    pub expected_version: i64,
    pub status: Option<String>,
    pub amount_cents: Option<i64>,
    pub expected_date: Option<NaiveDate>,
    pub comment: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoverySummary {
    pub created: u64,
    pub invalid_plan_ids: Vec<i64>,
    pub next_template_id: Option<i64>,
    pub has_date_backlog: bool,
}

fn invalid(message: &str) -> DbError {
    DbError::InvalidOperation(message.into())
}

fn occurrence(row: PgRow) -> DbResult<Occurrence> {
    Ok(Occurrence {
        id: row.try_get("id")?,
        template_id: row.try_get("template_id")?,
        plan_identity: row.try_get("plan_identity")?,
        occurrence_date: row.try_get("occurrence_date")?,
        expected_date: row.try_get("expected_date")?,
        amount_cents: row.try_get("amount_cents")?,
        status: row.try_get("status")?,
        comment: row.try_get("comment")?,
        template_snapshot: row.try_get("template_snapshot")?,
        version: row.try_get("version")?,
        amounts: None,
    })
}

pub async fn list_occurrences(
    pool: &PostgresPool,
    user_id: i64,
    status: Option<&str>,
    limit: i64,
    offset: i64,
) -> DbResult<Vec<Occurrence>> {
    if !(1..=100).contains(&limit)
        || offset < 0
        || status.is_some_and(|s| {
            !matches!(
                s,
                "active" | "completed" | "pending" | "to_match" | "skipped"
            )
        })
    {
        return Err(invalid("invalid occurrence query"));
    }
    matches::list_with_amounts(pool, user_id, status, limit, offset).await
}

pub async fn discover_occurrences(
    pool: &PostgresPool,
    user_id: i64,
    now: DateTime<Utc>,
) -> DbResult<DiscoverySummary> {
    discover_occurrences_page(pool, user_id, now, 0).await
}

/// At most 100 plans, 366 days per plan and 500 inserts per request; cursors expose the remainder.
pub async fn discover_occurrences_page(
    pool: &PostgresPool,
    user_id: i64,
    now: DateTime<Utc>,
    after_template_id: i64,
) -> DbResult<DiscoverySummary> {
    if after_template_id < 0 {
        return Err(invalid("invalid template cursor"));
    }
    let mut tx = pool.begin().await?;
    // A stable lock order serializes discovery with template edits, pause and deletion.
    let rows = sqlx::query("SELECT t.*, (SELECT currency FROM accounts a WHERE a.user_id=t.user_id AND a.id::text=t.source_account_id) AS source_currency FROM transaction_templates t WHERE t.user_id=$1 AND t.template_type=2 AND t.enabled=true AND t.id>$2 ORDER BY t.id LIMIT 100 FOR UPDATE OF t")
        .bind(user_id).bind(after_template_id).fetch_all(&mut *tx).await?;
    let mut summary = DiscoverySummary {
        created: 0,
        invalid_plan_ids: vec![],
        next_template_id: None,
        has_date_backlog: false,
    };
    if rows.len() == 100 {
        summary.next_template_id = rows.last().map(|row| row.get("id"));
    }
    for row in rows {
        let id: i64 = row.try_get("id")?;
        let kind = row
            .try_get::<Option<i32>, _>("scheduled_frequency_type")?
            .map(i64::from);
        let frequency = row
            .try_get::<Option<String>, _>("scheduled_frequency")?
            .unwrap_or_default();
        let start = row
            .try_get::<Option<String>, _>("scheduled_start_date")?
            .unwrap_or_default();
        let end: Option<String> = row.try_get("scheduled_end_date")?;
        let offset: i32 = row.try_get("utc_offset")?;
        let amount: i64 = row.try_get("source_amount_minor_units")?;
        let Ok(rule) = ScheduleRule::parse(kind, &frequency, &start, end.as_deref()) else {
            summary.invalid_plan_ids.push(id);
            continue;
        };
        if !(-840..=840).contains(&offset) || amount < 0 {
            summary.invalid_plan_ids.push(id);
            continue;
        }
        // Existing plans store an explicit fixed UTC offset, not a geographic timezone.
        let shift = Duration::minutes(i64::from(offset));
        let today = now
            .checked_add_signed(shift)
            .ok_or_else(|| invalid("invalid discovery date"))?
            .date_naive();
        let floor: DateTime<Utc> = row.try_get("occurrence_not_before")?;
        let floor = floor
            .checked_add_signed(shift)
            .ok_or_else(|| invalid("invalid plan floor"))?
            .date_naive();
        let through: Option<NaiveDate> = row.try_get("occurrence_scanned_through")?;
        let mut date = match through {
            Some(date) => date
                .succ_opt()
                .ok_or_else(|| invalid("invalid plan cursor"))?,
            None => floor,
        };
        date = date.max(floor);
        let last = date
            .checked_add_signed(Duration::days(365))
            .unwrap_or(NaiveDate::MAX)
            .min(today);
        let snapshot = json!({
            "name": row.try_get::<String,_>("name")?, "type": row.try_get::<Option<String>,_>("transaction_type")?,
            "categoryId": row.try_get::<Option<String>,_>("category_id")?,
            "sourceAccountId": row.try_get::<Option<String>,_>("source_account_id")?,
            "destinationAccountId": row.try_get::<Option<String>,_>("destination_account_id")?,
            "sourceAmountCents": amount, "destinationAmountCents": row.try_get::<i64,_>("destination_amount_minor_units")?,
            "tagIds": row.try_get::<Value,_>("tag_ids")?, "utcOffset": offset,
            "sourceCurrency": row.try_get::<Option<String>,_>("source_currency")?,
            "frequency": frequency, "frequencyType": kind, "startDate": start, "endDate": end,
            "templateVersion": row.try_get::<i64,_>("version")?
        });
        let mut scanned = None;
        while date <= last && summary.created < 500 {
            if rule.due_on(date) {
                // Insert and audit share this transaction. Processed occurrences never regenerate.
                let inserted: Option<i64> = sqlx::query_scalar("INSERT INTO schedule_occurrences(user_id,template_id,plan_identity,occurrence_date,expected_date,amount_cents,template_snapshot) VALUES($1,$2,$2,$3,$3,$4,$5) ON CONFLICT(user_id,plan_identity,occurrence_date) DO NOTHING RETURNING id")
                    .bind(user_id).bind(id).bind(date).bind(amount).bind(&snapshot).fetch_optional(&mut *tx).await?;
                if let Some(occurrence_id) = inserted {
                    sqlx::query("INSERT INTO schedule_occurrence_events(occurrence_id,event_payload) VALUES($1,$2)")
                        .bind(occurrence_id).bind(json!({"action":"discovered","date":date,"templateVersion":snapshot["templateVersion"]})).execute(&mut *tx).await?;
                    summary.created += 1;
                }
            }
            scanned = Some(date);
            let Some(next) = date.succ_opt() else {
                break;
            };
            date = next;
        }
        if let Some(scanned) = scanned {
            sqlx::query("UPDATE transaction_templates SET occurrence_scanned_through=$3 WHERE user_id=$1 AND id=$2")
                .bind(user_id).bind(id).bind(scanned).execute(&mut *tx).await?;
            summary.has_date_backlog |= scanned < today;
        }
        if summary.created >= 500 {
            summary.next_template_id = Some(id - 1);
            summary.has_date_backlog = true;
            break;
        }
    }
    tx.commit().await?;
    Ok(summary)
}

pub async fn update_occurrence(
    pool: &PostgresPool,
    user_id: i64,
    id: i64,
    change: &OccurrenceChange,
) -> DbResult<Option<Occurrence>> {
    if change.expected_version <= 0
        || change.amount_cents.is_some_and(|v| v < 0)
        || change
            .status
            .as_deref()
            .is_some_and(|s| !matches!(s, "pending" | "to_match" | "skipped"))
        || change
            .comment
            .as_ref()
            .is_some_and(|v| v.chars().count() > 2000)
        || (change.status.is_none()
            && change.amount_cents.is_none()
            && change.expected_date.is_none()
            && change.comment.is_none())
    {
        return Err(invalid("invalid occurrence change"));
    }
    let mut tx = pool.begin().await?;
    let Some(row) =
        sqlx::query("SELECT * FROM schedule_occurrences WHERE user_id=$1 AND id=$2 FOR UPDATE")
            .bind(user_id)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
    else {
        return Ok(None);
    };
    let before = occurrence(row)?;
    if before.version != change.expected_version {
        return Err(invalid("OCCURRENCE_VERSION_CONFLICT"));
    }
    // Existing active allocations retain their matching stage when a skipped period is restored.
    // The occurrence lock serializes this check with both link and unlink; no ledger rows are changed.
    let after = occurrence(sqlx::query("UPDATE schedule_occurrences SET status=CASE WHEN $3='pending' AND EXISTS(SELECT 1 FROM schedule_occurrence_matches WHERE occurrence_id=$2 AND active) THEN 'to_match' ELSE COALESCE($3,status) END,amount_cents=COALESCE($4,amount_cents),expected_date=COALESCE($5,expected_date),comment=COALESCE($6,comment),version=version+1,updated_at=now() WHERE user_id=$1 AND id=$2 RETURNING *")
        .bind(user_id).bind(id).bind(&change.status).bind(change.amount_cents).bind(change.expected_date).bind(&change.comment).fetch_one(&mut *tx).await?)?;
    sqlx::query(
        "INSERT INTO schedule_occurrence_events(occurrence_id,event_payload) VALUES($1,$2)",
    )
    .bind(id)
    .bind(json!({"action":"user_change","before":before,"after":after}))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(after))
}
