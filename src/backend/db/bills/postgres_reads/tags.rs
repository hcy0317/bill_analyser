const BILL_TAG_INSERT_CHUNK_SIZE: usize = 2000;

async fn replace_postgres_bill_tags(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    bill_id: i64,
    tag_ids: &[i64],
) -> DbResult<()> {
    sqlx::query("DELETE FROM bill_tags WHERE user_id = $1 AND bill_id = $2")
        .bind(user_id)
        .bind(bill_id)
        .execute(&mut **tx)
        .await?;
    insert_postgres_bill_tags_batch(tx, user_id, &[(bill_id, tag_ids)]).await
}

async fn insert_postgres_bill_tags_batch(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    assignments: &[(i64, &[i64])],
) -> DbResult<()> {
    let mut bill_ids = Vec::new();
    let mut tag_ids = Vec::new();
    let mut distinct_tags = Vec::new();
    let mut seen_tags = std::collections::HashSet::new();
    for &(bill_id, raw_tag_ids) in assignments {
        for tag_id in normalize_ids(raw_tag_ids) {
            if seen_tags.insert(tag_id) {
                distinct_tags.push(tag_id);
            }
            bill_ids.push(bill_id);
            tag_ids.push(tag_id);
        }
    }
    if distinct_tags.is_empty() {
        return Ok(());
    }
    let existing_tags: std::collections::HashSet<i64> = sqlx::query_scalar(
        "SELECT id FROM tags WHERE user_id = $1 AND id = ANY($2)",
    )
    .bind(user_id)
    .bind(&distinct_tags)
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .collect();
    for tag_id in &distinct_tags {
        if !existing_tags.contains(tag_id) {
            return Err(DbError::InvalidOperation(format!(
                "tag not found: {tag_id}"
            )));
        }
    }
    for (bill_chunk, tag_chunk) in bill_ids
        .chunks(BILL_TAG_INSERT_CHUNK_SIZE)
        .zip(tag_ids.chunks(BILL_TAG_INSERT_CHUNK_SIZE))
    {
        sqlx::query(
            r#"
            INSERT INTO bill_tags (user_id, bill_id, tag_id)
            SELECT $1, src.bill_id, src.tag_id
            FROM UNNEST($2::bigint[], $3::bigint[]) AS src(bill_id, tag_id)
            ON CONFLICT DO NOTHING
            "#,
        )
        .bind(user_id)
        .bind(bill_chunk)
        .bind(tag_chunk)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}
