async fn apply_postgres_balance_deltas(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    deltas: &[(i64, i64)],
) -> DbResult<()> {
    let mut combined: std::collections::BTreeMap<i64, i64> = std::collections::BTreeMap::new();
    for (account_id, delta) in deltas {
        if *account_id > 0 && *delta != 0 {
            *combined.entry(*account_id).or_default() += *delta;
        }
    }
    for (account_id, delta) in combined {
        sqlx::query(
            r#"
            UPDATE accounts
            SET balance_cents = balance_cents + $3,
                updated_at = now(),
                version = version + 1
            WHERE user_id = $1 AND id = $2
            "#,
        )
        .bind(user_id)
        .bind(account_id)
        .bind(delta)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

const BILL_INSERT_CHUNK_SIZE: usize = 500;

async fn insert_postgres_bills_batch_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    mutations: &[&PostgresBillMutation],
) -> DbResult<Vec<i64>> {
    let mut bill_ids = Vec::with_capacity(mutations.len());
    for chunk in mutations.chunks(BILL_INSERT_CHUNK_SIZE) {
        let occurred_at: Vec<DateTime<Utc>> = chunk.iter().map(|m| m.occurred_at).collect();
        let amount_cents: Vec<i64> = chunk.iter().map(|m| m.amount_cents).collect();
        let direction: Vec<&str> = chunk.iter().map(|m| m.direction.as_str()).collect();
        let transaction_type: Vec<&str> = chunk.iter().map(|m| m.transaction_type.as_str()).collect();
        let source_account_id: Vec<Option<i64>> = chunk.iter().map(|m| m.source_account_id).collect();
        let destination_account_id: Vec<Option<i64>> = chunk.iter().map(|m| m.destination_account_id).collect();
        let category_id: Vec<Option<i64>> = chunk.iter().map(|m| m.category_id).collect();
        let merchant: Vec<Option<&str>> = chunk.iter().map(|m| m.merchant.as_deref()).collect();
        let description: Vec<Option<&str>> = chunk.iter().map(|m| m.description.as_deref()).collect();
        let payment_method: Vec<Option<&str>> = chunk.iter().map(|m| m.payment_method.as_deref()).collect();
        let source_hash: Vec<Option<&str>> = chunk.iter().map(|m| m.source_hash.as_deref()).collect();
        let standard_payload: Vec<&Value> = chunk.iter().map(|m| &m.standard_payload).collect();
        let rows = sqlx::query(
            r#"
            INSERT INTO bills (
                user_id, occurred_at, amount_cents, direction, transaction_type,
                account_id, source_account_id, target_account_id, transfer_target_account_id,
                category_id, merchant, description, payment_method, source_hash, standard_payload
            )
            SELECT $1, src.occurred_at, src.amount_cents, src.direction, src.transaction_type,
                   src.source_account_id, src.source_account_id,
                   src.destination_account_id, src.destination_account_id,
                   src.category_id, src.merchant, src.description, src.payment_method,
                   src.source_hash, src.standard_payload
            FROM UNNEST(
                $2::timestamptz[], $3::bigint[], $4::text[], $5::text[],
                $6::bigint[], $7::bigint[], $8::bigint[],
                $9::text[], $10::text[], $11::text[], $12::text[], $13::jsonb[]
            ) WITH ORDINALITY AS src(
                occurred_at, amount_cents, direction, transaction_type,
                source_account_id, destination_account_id, category_id,
                merchant, description, payment_method, source_hash, standard_payload, ord
            )
            ORDER BY src.ord
            RETURNING id
            "#,
        )
        .bind(user_id)
        .bind(&occurred_at)
        .bind(&amount_cents)
        .bind(&direction)
        .bind(&transaction_type)
        .bind(&source_account_id)
        .bind(&destination_account_id)
        .bind(&category_id)
        .bind(&merchant)
        .bind(&description)
        .bind(&payment_method)
        .bind(&source_hash)
        .bind(&standard_payload)
        .fetch_all(&mut **tx)
        .await?;
        for row in rows {
            bill_ids.push(row.try_get::<i64, _>("id")?);
        }
    }
    Ok(bill_ids)
}

async fn update_postgres_bill_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    bill_id: i64,
    expected_version: i64,
    mutation: &PostgresBillMutation,
) -> DbResult<u64> {
    sqlx::query(
        r#"
        UPDATE bills
        SET occurred_at = $3,
            amount_cents = $4,
            direction = $5,
            transaction_type = $6,
            account_id = $7,
            source_account_id = $7,
            target_account_id = $8,
            transfer_target_account_id = $8,
            category_id = $9,
            merchant = $10,
            description = $11,
            payment_method = $12,
            source_hash = $13,
            standard_payload = $14,
            updated_at = now(),
            version = version + 1
        WHERE user_id = $1 AND id = $2 AND version = $15 AND is_deleted = false
        "#,
    )
    .bind(user_id)
    .bind(bill_id)
    .bind(mutation.occurred_at)
    .bind(mutation.amount_cents)
    .bind(&mutation.direction)
    .bind(&mutation.transaction_type)
    .bind(mutation.source_account_id)
    .bind(mutation.destination_account_id)
    .bind(mutation.category_id)
    .bind(&mutation.merchant)
    .bind(&mutation.description)
    .bind(&mutation.payment_method)
    .bind(&mutation.source_hash)
    .bind(&mutation.standard_payload)
    .bind(expected_version)
    .execute(&mut **tx)
    .await
    .map(|result| result.rows_affected())
    .map_err(DbError::from)
}

async fn get_postgres_bill_for_update_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    bill_id: i64,
) -> DbResult<Option<LockedPostgresBill>> {
    let row = sqlx::query(
        r#"SELECT b.id, b.user_id, b.occurred_at, b.transaction_type, b.amount_cents,
            b.merchant, b.description, b.payment_method,
            c.path AS category_path, c.name AS category_name,
            b.standard_payload, b.source_hash, b.created_at, b.updated_at,
            b.account_id, b.source_account_id, b.target_account_id,
            b.transfer_target_account_id, b.category_id, b.version
           FROM bills b
           LEFT JOIN categories c ON c.user_id=b.user_id AND c.id=b.category_id
           WHERE b.user_id=$1 AND b.id=$2 AND b.is_deleted=false
           FOR UPDATE OF b"#
    )
    .bind(user_id)
    .bind(bill_id)
    .fetch_optional(&mut **tx)
    .await?;
    row.map(|row| {
        let bill_id = row.try_get("id")?;
        let version = row.try_get("version")?;
        Ok(LockedPostgresBill {
            bill_id,
            record: bill_record_from_postgres_row(row)?,
            version,
        })
    })
    .transpose()
}

async fn get_postgres_bills_for_update_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    bill_ids: &[i64],
) -> DbResult<Vec<LockedPostgresBill>> {
    if bill_ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(
        r#"SELECT b.id, b.user_id, b.occurred_at, b.transaction_type, b.amount_cents,
            b.merchant, b.description, b.payment_method,
            c.path AS category_path, c.name AS category_name,
            b.standard_payload, b.source_hash, b.created_at, b.updated_at,
            b.account_id, b.source_account_id, b.target_account_id,
            b.transfer_target_account_id, b.category_id, b.version
           FROM bills b
           LEFT JOIN categories c ON c.user_id=b.user_id AND c.id=b.category_id
           WHERE b.user_id=$1 AND b.id=ANY($2) AND b.is_deleted=false
           ORDER BY b.id
           FOR UPDATE OF b"#
    )
    .bind(user_id)
    .bind(bill_ids)
    .fetch_all(&mut **tx)
    .await?;
    rows.into_iter()
        .map(|row| {
            let bill_id = row.try_get("id")?;
            let version = row.try_get("version")?;
            Ok(LockedPostgresBill {
                bill_id,
                record: bill_record_from_postgres_row(row)?,
                version,
            })
        })
        .collect()
}
