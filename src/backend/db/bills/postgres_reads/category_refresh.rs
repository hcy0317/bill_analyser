/// Refresh only uncategorized bills. Scope the latest visible rows before filtering;
/// explicit selections do not have a scan limit. A single guarded UPDATE preserves
/// unrelated payload keys, account balances, tags and existing category identities.
pub async fn refresh_postgres_bill_categories(
    pool: &PostgresPool,
    user_id: i64,
    bill_ids: Option<&[i64]>,
    scan_limit: i64,
    classify: impl Fn(&crate::BillRecord) -> Option<(String, String)>,
) -> DbResult<(usize, usize)> {
    let bills = sqlx::query_as::<_, (i64, i64, sqlx::types::Json<crate::BillRecord>)>(
        r#"
        WITH scoped AS (
            SELECT id, version, category_id, standard_payload, transaction_type,
                   merchant, description, payment_method, amount_cents
            FROM bills
            WHERE user_id = $1 AND NOT is_deleted
              AND ($2::bigint[] IS NULL OR id = ANY($2))
            ORDER BY occurred_at DESC, id DESC LIMIT $3
        )
        SELECT id, version, jsonb_build_object(
            'type', transaction_type, 'amount_cents', amount_cents,
            'counterparty', merchant, 'description', description, 'payment_method', payment_method,
            'original_category', standard_payload->'original_category'
        ) FROM scoped
        WHERE category_id IS NULL
          AND COALESCE(btrim(standard_payload->>'main_category'), '') = ''
          AND COALESCE(btrim(standard_payload->>'sub_category'), '') = ''
        "#,
    )
    .bind(user_id)
    .bind(bill_ids)
    .bind(bill_ids.is_none().then_some(scan_limit))
    .fetch_all(pool)
    .await?;
    let total = bills.len();
    let updates = bills
        .into_iter()
        .filter_map(|(id, version, bill)| {
            let (main, sub) = classify(&bill)?;
            Some(json!({"id": id, "version": version, "main_category": main, "sub_category": sub}))
        })
        .collect::<Vec<_>>();
    if updates.is_empty() {
        return Ok((total, 0));
    }
    let result = sqlx::query(
        r#"
        UPDATE bills b SET
            standard_payload = b.standard_payload || jsonb_build_object(
                'main_category', u.main_category, 'sub_category', u.sub_category),
            version = b.version + 1, updated_at = now()
        FROM jsonb_to_recordset($2) AS u(id bigint, version bigint, main_category text, sub_category text)
        WHERE b.user_id = $1 AND NOT b.is_deleted AND b.id = u.id AND b.version = u.version
          AND b.category_id IS NULL
          AND COALESCE(btrim(b.standard_payload->>'main_category'), '') = ''
          AND COALESCE(btrim(b.standard_payload->>'sub_category'), '') = ''
        "#,
    )
    .bind(user_id)
    .bind(Value::Array(updates))
    .execute(pool)
    .await?;
    Ok((total, result.rows_affected() as usize))
}
