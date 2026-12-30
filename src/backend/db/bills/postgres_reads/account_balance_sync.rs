/// Rebuild all account balances atomically from one consistent PostgreSQL snapshot.
#[tracing::instrument(level = "debug", skip_all)]
pub async fn sync_all_postgres_account_balances(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<SyncAllAccountBalancesResult> {
    let mut tx = begin_postgres_balance_rebuild(pool).await?;
    let result = sync_all_postgres_account_balances_on_tx(&mut tx, user_id).await?;
    tx.commit().await?;
    Ok(result)
}

async fn begin_postgres_balance_rebuild(
    pool: &PostgresPool,
) -> DbResult<sqlx::Transaction<'_, Postgres>> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

async fn sync_all_postgres_account_balances_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
) -> DbResult<SyncAllAccountBalancesResult> {
    // Take account locks in primary-key order before projecting any bill effects. If a
    // concurrent balance writer already committed after this snapshot, PostgreSQL rejects
    // the row lock with 40001. Later balance writers wait until the whole rebuild commits.
    let account_rows: Vec<(i64, String, i64, Value)> = sqlx::query_as(
        "SELECT id, name, balance_cents, metadata FROM accounts WHERE user_id = $1 ORDER BY id FOR NO KEY UPDATE",
    )
    .bind(user_id)
    .fetch_all(&mut **tx)
    .await?;
    let bill_rows = sqlx::query(
        r#"
        SELECT transaction_type, direction, amount_cents,
               COALESCE(source_account_id, account_id) AS source_account_id,
               COALESCE(target_account_id, transfer_target_account_id) AS destination_account_id,
               standard_payload
        FROM bills
        WHERE user_id = $1 AND is_deleted = false
        "#,
    )
    .bind(user_id)
    .fetch_all(&mut **tx)
    .await?;

    let mut deltas = BTreeMap::<i64, i128>::new();
    for row in bill_rows {
        let transaction_type: String = row.try_get("transaction_type")?;
        let direction: String = row.try_get("direction")?;
        let amount_cents: i64 = row.try_get("amount_cents")?;
        let source_account_id: Option<i64> = row.try_get("source_account_id")?;
        let destination_account_id: Option<i64> = row.try_get("destination_account_id")?;
        let standard_payload: Value = row.try_get("standard_payload")?;
        for (account_id, delta) in stored_postgres_bill_balance_deltas(
            &transaction_type, &direction, amount_cents, source_account_id,
            destination_account_id, &standard_payload,
        )? {
            *deltas.entry(account_id).or_default() += i128::from(delta);
        }
    }
    let total_accounts = account_rows.len();
    let mut discrepancies = Vec::new();
    for (account_id, name, old_balance_cents, metadata) in account_rows {
        let opening_balance = metadata.get("initial_balance_cents").and_then(value_to_i64)
            .ok_or_else(|| DbError::InvalidOperation(format!("Account {account_id} has no verified opening balance")))?;
        let net_change = deltas.remove(&account_id).unwrap_or_default();
        let new_balance_cents = i64::try_from(i128::from(opening_balance) + net_change)
            .map_err(|_| account_balance_overflow(account_id))?;
        let diff_cents = new_balance_cents.checked_sub(old_balance_cents)
            .ok_or_else(|| account_balance_overflow(account_id))?;
        if diff_cents != 0 {
            discrepancies.push(AccountBalanceDiscrepancy {
                account_id, name, old_balance_cents, new_balance_cents, diff_cents,
            });
        }
    }
    for change in &discrepancies {
        sqlx::query(
            r#"
            UPDATE accounts
            SET balance_cents = $3, updated_at = now(), version = version + 1
            WHERE user_id = $1 AND id = $2
            "#,
        )
        .bind(user_id)
        .bind(change.account_id)
        .bind(change.new_balance_cents)
        .execute(&mut **tx)
        .await?;
    }
    Ok(SyncAllAccountBalancesResult {
        total_accounts,
        synced_accounts: discrepancies.len(),
        discrepancies,
        errors: Vec::new(),
    })
}

fn account_balance_overflow(account_id: i64) -> DbError {
    DbError::InvalidOperation(format!("Balance arithmetic exceeds integer cents for account {account_id}"))
}
