/// Resolve trusted transfer identity/currency from this user's current account catalog.
/// Parser names, payment text and incoming JSON cannot grant this evidence.
pub fn resolve_import_transfer_account_evidence(
    pool: &PostgresPool,
    user_id: UserId,
    bills: &mut [DedupBill],
) -> DbResult<()> {
    for bill in bills.iter_mut() { bill.transfer_account_currency = None; }
    let ids: Vec<i64> = bills.iter().filter_map(|bill| bill.source_account_id.trim().parse().ok())
        .filter(|id| *id > 0).collect();
    if ids.is_empty() { return Ok(()); }
    let currencies = block_on_db(async {
        let rows = sqlx::query("SELECT id, currency FROM accounts WHERE user_id=$1 AND is_active=true AND id=ANY($2) AND currency ~ '^[A-Z]{3}$'")
            .bind(user_id_i64(user_id)?).bind(&ids).fetch_all(pool).await?;
        rows.into_iter().map(|row| Ok((row.try_get::<i64,_>("id")?,row.try_get::<String,_>("currency")?)))
            .collect::<DbResult<std::collections::HashMap<i64,String>>>()
    })?;
    for bill in bills {
        bill.transfer_account_currency = bill.source_account_id.trim().parse::<i64>().ok()
            .and_then(|id| currencies.get(&id)).cloned();
    }
    Ok(())
}
