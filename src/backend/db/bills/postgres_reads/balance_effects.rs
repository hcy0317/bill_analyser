pub(crate) fn project_postgres_bill_balance_deltas(
    transaction_type: &str,
    amount_cents: i64,
    source_account_id: Option<i64>,
    destination_account_id: Option<i64>,
    destination_amount_cents: Option<i64>,
) -> DbResult<Vec<(i64, i64)>> {
    let transaction_type = TransactionType::from_backend_name(transaction_type)
        .unwrap_or(TransactionType::Expense);
    let effects = derive_ledger_balance_effects(LedgerBalanceInput {
        transaction_type,
        amount: Money::from_cents(amount_cents),
        destination_amount: destination_amount_cents.map(Money::from_cents),
        source_account_id,
        destination_account_id,
    })
    .map_err(|error| DbError::InvalidOperation(error.to_string()))?;
    Ok(effects
        .legs()
        .map(|leg| (leg.account_id, leg.delta.to_cents()))
        .collect())
}

/// Use the stored direction for legacy rows with no recognized transaction type.
pub(crate) fn stored_postgres_bill_balance_deltas(
    transaction_type: &str,
    direction: &str,
    amount_cents: i64,
    source_account_id: Option<i64>,
    destination_account_id: Option<i64>,
    payload: &Value,
) -> DbResult<Vec<(i64, i64)>> {
    let effective_type = if TransactionType::from_backend_name(transaction_type).is_ok() {
        transaction_type
    } else {
        direction
    };
    let destination_amount = payload.get("destination_amount_cents")
        .filter(|value| !value.is_null())
        .map(|value| value_to_i64(value).ok_or_else(|| {
            DbError::InvalidOperation("Invalid ledger destination amount in cents".to_string())
        }))
        .transpose()?;
    project_postgres_bill_balance_deltas(
        effective_type, amount_cents, source_account_id, destination_account_id, destination_amount,
    )
}
