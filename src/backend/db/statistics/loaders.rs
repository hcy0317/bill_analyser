enum SpendingProjection {
    Bill,
    Merchant,
}

// Spending reports share principal allocation and filters. Only the full
// statement needs category resolution and chronological ordering.
fn postgres_spending_query(
    user_id: i64,
    filters: &StatisticsBillFilters,
    projection: SpendingProjection,
) -> QueryBuilder<'static, Postgres> {
    let mut builder = QueryBuilder::<Postgres>::new("WITH ");
    crate::matching::transfer_accounting::push_transfer_principal_allocations_cte(
        &mut builder,
        user_id,
    );
    builder.push(
        " SELECT b.transaction_type, b.merchant,
             CASE WHEN COALESCE(tpa.allocated_cents, 0::numeric) > 0
                   AND lower(trim(b.transaction_type)) IN ('income', '收入', '2', 'expense', '支出', '3')
                  THEN GREATEST(0::numeric, ABS(b.amount_cents::numeric) - tpa.allocated_cents)::bigint
                  ELSE b.amount_cents END AS amount_cents",
    );
    if matches!(projection, SpendingProjection::Bill) {
        builder.push(",
            b.id, b.occurred_at, b.payment_method, b.description,
            COALESCE(b.source_account_id, b.account_id) AS source_account_id,
            COALESCE(NULLIF(b.standard_payload->>'main_category', ''), labels.main_category, '') AS main_category,
            COALESCE(NULLIF(b.standard_payload->>'sub_category', ''), labels.sub_category, '') AS sub_category
            FROM bills b");
        push_bill_category_labels_join(&mut builder);
    } else {
        builder.push(" FROM bills b");
    }
    builder.push(" LEFT JOIN transfer_principal_allocations tpa ON tpa.bill_id = b.id");
    builder.push(" WHERE b.user_id = ");
    builder.push_bind(user_id);
    builder.push(" AND b.is_deleted = false");
    builder.push(" AND (COALESCE(tpa.allocated_cents, 0::numeric) = 0 OR lower(trim(b.transaction_type)) NOT IN ('income', '收入', '2', 'expense', '支出', '3') OR GREATEST(0::numeric, ABS(b.amount_cents::numeric) - tpa.allocated_cents) > 0)");
    if let Some(start_date) = text_filter(filters.start_date.as_deref()) {
        builder.push(" AND b.occurred_at >= ");
        builder.push_bind(start_date);
        builder.push("::date");
    }
    if let Some(end_date) = text_filter(filters.end_date.as_deref()) {
        builder.push(" AND b.occurred_at < (");
        builder.push_bind(end_date);
        builder.push("::date + interval '1 day')");
    }
    if let Some(transaction_type) = text_filter(filters.transaction_type.as_deref()) {
        builder.push(" AND (b.transaction_type = ");
        builder.push_bind(canonical_postgres_transaction_type(&transaction_type));
        builder.push(" OR b.standard_payload->>'type' = ");
        builder.push_bind(transaction_type);
        builder.push(")");
    }
    if let Some(keyword) = text_filter(filters.keyword.as_deref()) {
        let pattern = format!("%{keyword}%");
        builder.push(" AND (b.description ILIKE ");
        builder.push_bind(pattern.clone());
        builder.push(" OR b.merchant ILIKE ");
        builder.push_bind(pattern);
        builder.push(")");
    }
    if matches!(projection, SpendingProjection::Bill) {
        builder.push(" ORDER BY b.occurred_at ASC, b.id ASC");
    }
    builder
}

#[tracing::instrument(level = "debug", skip_all)]
async fn load_postgres_statistics_bills(
    pool: &PostgresPool,
    user_id: i64,
    filters: &StatisticsBillFilters,
) -> DbResult<Vec<StatisticsBillInput>> {
    let mut query = postgres_spending_query(user_id, filters, SpendingProjection::Bill);
    let mut rows = query.build().fetch(pool);
    let mut bills = Vec::new();
    while let Some(row) = rows.try_next().await? {
        let bill_type: String = row.try_get("transaction_type")?;
        bills.push(StatisticsBillInput {
            id: row.try_get("id")?,
            date: postgres_timestamp_text(row.try_get("occurred_at")?),
            amount_cents: signed_postgres_statistics_amount_cents(
                &bill_type,
                row.try_get("amount_cents")?,
            )?,
            bill_type,
            channel: row
                .try_get::<Option<String>, _>("payment_method")?
                .unwrap_or_default(),
            source_account_id: positive_i64(row.try_get("source_account_id")?),
            main_category: row.try_get("main_category")?,
            sub_category: row.try_get("sub_category")?,
            counterparty: row
                .try_get::<Option<String>, _>("merchant")?
                .unwrap_or_default(),
            description: row
                .try_get::<Option<String>, _>("description")?
                .unwrap_or_default(),
            ..StatisticsBillInput::default()
        });
    }
    Ok(bills)
}

#[tracing::instrument(level = "debug", skip_all)]
async fn load_postgres_statistics_categories(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<Vec<StatisticsCategoryInput>> {
    let rows =
        sqlx::query("SELECT id, path, name FROM categories WHERE user_id = $1 ORDER BY id ASC")
            .bind(user_id)
            .fetch_all(pool)
            .await?;
    rows.into_iter()
        .map(|row| {
            let path: Option<String> = row.try_get("path")?;
            let name: String = row.try_get("name")?;
            let (main_category, sub_category) =
                category_names_from_postgres_path(path.as_deref(), &name);
            Ok(StatisticsCategoryInput {
                id: row.try_get("id")?,
                main_category,
                sub_category,
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()
        .map_err(DbError::from)
}

#[tracing::instrument(level = "debug", skip_all)]
async fn load_postgres_statistics_accounts<'e>(
    executor: impl PgExecutor<'e>,
    user_id: i64,
) -> DbResult<Vec<StatisticsAccountInput>> {
    let rows = sqlx::query(
        r#"
        SELECT id, name, account_type, is_active, balance_cents, currency, metadata
        FROM accounts
        WHERE user_id = $1
        ORDER BY id ASC
        "#,
    )
    .bind(user_id)
    .fetch_all(executor)
    .await?;
    rows.into_iter()
        .map(|row| {
            let metadata: Value = row.try_get("metadata")?;
            let balance_cents: i64 = row.try_get("balance_cents")?;
            let initial_balance_cents = postgres_initial_balance_cents(&metadata, balance_cents);
            Ok(StatisticsAccountInput {
                id: row.try_get("id")?,
                name: row
                    .try_get::<Option<String>, _>("name")?
                    .unwrap_or_default(),
                account_type: row
                    .try_get::<Option<String>, _>("account_type")?
                    .unwrap_or_default(),
                hidden: !row.try_get::<bool, _>("is_active")?,
                balance_cents,
                initial_balance_cents,
                currency: row.try_get("currency")?,
                icon: metadata
                    .get("icon")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()
        .map_err(DbError::from)
}

#[tracing::instrument(level = "debug", skip_all)]
async fn load_postgres_calendar_recurring_rules(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<Vec<RecurringRuleInput>> {
    let rows = sqlx::query(
        r#"
        SELECT
            id,
            name,
            source_amount_minor_units,
            transaction_type,
            scheduled_frequency,
            scheduled_next_date
        FROM transaction_templates
        WHERE user_id = $1
          AND template_type = 2
          AND enabled = true
          AND hidden = false
        ORDER BY display_order ASC, name ASC, id ASC
        "#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            let amount_minor: i64 = row.try_get("source_amount_minor_units")?;
            Ok(RecurringRuleInput {
                id: Some(row.try_get("id")?),
                name: row
                    .try_get::<Option<String>, _>("name")?
                    .unwrap_or_default(),
                amount_cents: amount_minor,
                bill_type: row
                    .try_get::<Option<String>, _>("transaction_type")?
                    .unwrap_or_default(),
                frequency: row
                    .try_get::<Option<String>, _>("scheduled_frequency")?
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or_else(|| "monthly".to_string()),
                next_date: row
                    .try_get::<Option<String>, _>("scheduled_next_date")?
                    .unwrap_or_default(),
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()
        .map_err(DbError::from)
}

struct AssetReplay {
    opening_deltas: BTreeMap<i64, i64>,
    bills_by_date: BTreeMap<NaiveDate, Vec<LedgerBalanceInput>>,
}

/// Read raw legs once in ledger order. History retains only one delta per account.
/// Category metadata and post-import principal allocations belong to spending reports.
#[tracing::instrument(level = "debug", skip_all)]
async fn load_postgres_asset_replay<'e>(
    executor: impl PgExecutor<'e>,
    user_id: i64,
    accounts: &[StatisticsAccountInput],
    start_date: NaiveDate,
    end_date: NaiveDate,
) -> DbResult<AssetReplay> {
    let mut replay = AssetReplay {
        opening_deltas: accounts.iter().map(|account| (account.id, 0)).collect(),
        bills_by_date: BTreeMap::new(),
    };
    // Preserve the existing PostgreSQL date bounds and UTC calendar-day projection.
    // NULL denotes a movement before the first day, including when the range is empty.
    // JSON null suppresses the camelCase fallback. Only a missing snake-case
    // key permits it, and an explicit zero must survive as Some(0).
    let mut rows = sqlx::query(
        "SELECT CASE WHEN b.occurred_at >= $2::date
                     THEN (b.occurred_at AT TIME ZONE 'UTC')::date END AS day,
                b.transaction_type, b.amount_cents,
                COALESCE(b.source_account_id, b.account_id) AS source_account_id,
                COALESCE(b.target_account_id, b.transfer_target_account_id) AS destination_account_id,
                COALESCE(b.standard_payload->'destination_amount_cents',
                         b.standard_payload->'destinationAmountCents') AS destination_amount
         FROM bills b
         WHERE b.user_id = $1 AND NOT b.is_deleted
           AND b.occurred_at < GREATEST($2::date, $3::date + 1)
         ORDER BY b.occurred_at ASC, b.id ASC",
    )
        .bind(user_id)
        .bind(start_date)
        .bind(end_date)
        .fetch(executor);
    while let Some(row) = rows.try_next().await? {
        let day: Option<NaiveDate> = row.try_get("day")?;
        let bill_type: &str = row.try_get("transaction_type")?;
        let amount =
            signed_postgres_statistics_amount_cents(bill_type, row.try_get("amount_cents")?)?;
        // A non-UTC session can include a neighbouring UTC day. As with the
        // chart's day iterator, only validate and apply legs on displayed days.
        if day.is_some_and(|day| day < start_date || day > end_date) {
            continue;
        }
        let input = LedgerBalanceInput {
            transaction_type: TransactionType::from_backend_name(bill_type)
                .map_err(|error| DbError::InvalidOperation(error.to_string()))?,
            amount: Money::from_cents(amount),
            destination_amount: row
                .try_get::<Option<Value>, _>("destination_amount")?
                .as_ref()
                .and_then(postgres_value_to_i64)
                .map(Money::from_cents),
            source_account_id: row.try_get("source_account_id")?,
            destination_account_id: row.try_get("destination_account_id")?,
        };
        if let Some(day) = day {
            replay.bills_by_date.entry(day).or_default().push(input);
        } else {
            apply_statistics_balance_effects(&mut replay.opening_deltas, input)
                .map_err(|error| DbError::InvalidOperation(error.to_string()))?;
        }
    }
    Ok(replay)
}
