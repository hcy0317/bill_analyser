use super::*;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActualBillCandidate {
    pub id: i64,
    pub version: i64,
    pub date: chrono::DateTime<chrono::Utc>,
    pub description: Option<String>,
    pub currency: Option<String>,
    pub amount_cents: Option<i64>,
    pub available_amount_cents: Option<i64>,
    pub payment_eligible: bool,
    pub refund_eligible: bool,
    pub already_linked: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActualBillCandidates {
    pub items: Vec<ActualBillCandidate>,
    pub has_more: bool,
}

/// Nearby hints are bounded; explicit bill ID lookup deliberately has no date restriction.
pub async fn occurrence_bill_candidates(
    pool: &PostgresPool,
    user: i64,
    period_id: i64,
    bill_id: Option<i64>,
    offset: i64,
) -> DbResult<Option<ActualBillCandidates>> {
    if offset < 0 || bill_id.is_some_and(|id| id <= 0) {
        return Err(invalid("Invalid actual bill query"));
    }
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let Some(period)=sqlx::query("SELECT expected_date,template_snapshot FROM schedule_occurrences WHERE user_id=$1 AND id=$2").bind(user).bind(period_id).fetch_optional(&mut *tx).await? else {return Ok(None);};
    let date: chrono::NaiveDate = period.try_get("expected_date")?;
    let snapshot: Value = period.try_get("template_snapshot")?;
    let minutes = snapshot
        .get("utcOffset")
        .and_then(Value::as_i64)
        .filter(|n| (-840..=840).contains(n))
        .unwrap_or(0);
    let anchor = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| invalid("Invalid occurrence date"))?
        .and_utc();
    let start = anchor
        .checked_sub_signed(chrono::Duration::days(31) + chrono::Duration::minutes(minutes))
        .ok_or_else(|| invalid("Invalid occurrence date"))?;
    let end = anchor
        .checked_add_signed(chrono::Duration::days(32) - chrono::Duration::minutes(minutes))
        .ok_or_else(|| invalid("Invalid occurrence date"))?;
    let sql = format!(
        r#"WITH used AS (SELECT bill_id,SUM(amount_cents) AS amount FROM schedule_occurrence_matches WHERE user_id=$1 AND active AND bill_id IS NOT NULL GROUP BY bill_id)
        SELECT b.*,a.currency,a.is_active AS account_active,{currency} AS currency_consistent,COALESCE(used.amount,0)::text AS allocated,
            EXISTS(SELECT 1 FROM schedule_occurrence_matches m WHERE m.occurrence_id=$5 AND m.bill_id=b.id AND m.active) AS already_linked
        FROM bills b LEFT JOIN accounts a ON a.id=COALESCE(b.source_account_id,b.account_id) AND a.user_id=b.user_id
        LEFT JOIN used ON used.bill_id=b.id WHERE b.user_id=$1 AND NOT b.is_deleted
            AND (($2::bigint IS NULL AND b.occurred_at >= $3 AND b.occurred_at < $4) OR b.id=$2)
        ORDER BY b.occurred_at DESC,b.id DESC LIMIT 51 OFFSET $6"#,
        currency = CURRENCY_EVIDENCE_SQL
    );
    let rows = sqlx::query(&sql)
        .bind(user)
        .bind(bill_id)
        .bind(start)
        .bind(end)
        .bind(period_id)
        .bind(offset)
        .fetch_all(&mut *tx)
        .await?;
    let has_more = rows.len() > 50;
    let mut items = Vec::new();
    for row in rows.into_iter().take(50) {
        let version = row.try_get("version")?;
        let capacity = row.try_get::<i64, _>("amount_cents")?.checked_abs();
        let allocated = row
            .try_get::<String, _>("allocated")?
            .parse::<i128>()
            .map_err(|_| invalid("Actual bill capacity overflow"))?;
        let available =
            capacity.and_then(|amount| i64::try_from((i128::from(amount) - allocated).max(0)).ok());
        let already_linked = row.try_get::<bool, _>("already_linked")?;
        let eligible = !already_linked && available.is_some_and(|amount| amount > 0);
        items.push(ActualBillCandidate {
            id: row.try_get("id")?,
            version,
            date: row.try_get("occurred_at")?,
            description: row.try_get("description")?,
            currency: row.try_get("currency")?,
            amount_cents: capacity,
            available_amount_cents: available,
            already_linked,
            payment_eligible: eligible
                && validate_evidence(&period, &row, version, "payment").is_ok(),
            refund_eligible: eligible
                && validate_evidence(&period, &row, version, "refund").is_ok(),
        });
    }
    tx.commit().await?;
    Ok(Some(ActualBillCandidates { items, has_more }))
}
