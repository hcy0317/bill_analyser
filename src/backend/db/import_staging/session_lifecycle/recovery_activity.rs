/// Persist request ownership before work leaves a DB transaction. There is no
/// timeout/lease expiry: aborted requests remain protected until explicitly resolved.
pub fn begin_import_recovery_activity(
    pool: &PostgresPool,
    session_id: &str,
    user_id: UserId,
    kind: &str,
) -> DbResult<String> {
    if !matches!(kind, "parse" | "model" | "dedup" | "confirm" | "reclassify") {
        return Err(DbError::InvalidOperation(
            "invalid import activity kind".into(),
        ));
    }
    block_on_db(async {
        let mut tx = pool.begin().await?;
        let user_id = user_id_i64(user_id)?;
        let (id, status) = lock_import_session_on_tx(&mut tx, session_id, user_id).await?;
        if status == "confirmed" {
            // Confirm receipt replay requires no mutable staging protection.
            tx.rollback().await?;
            return Ok(String::new());
        }
        let token = sqlx::query_scalar::<_, String>(
            "SELECT md5(random()::text || clock_timestamp()::text)",
        )
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query(r#"UPDATE import_sessions SET metadata=jsonb_set(metadata,'{recovery_activity}',
            COALESCE(metadata->'recovery_activity','{}'::jsonb)||jsonb_build_object($1::text,$2::text),true),updated_at=now()
            WHERE id=$3 AND user_id=$4"#)
            .bind(&token).bind(kind).bind(id).bind(user_id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(token)
    })
}

/// Only the completed request's token is removed; concurrent work stays protected.
/// Deliberately not a Drop guard: cancellation/panic/restart is not proof of idle.
pub fn finish_import_recovery_activity(
    pool: &PostgresPool,
    session_id: &str,
    user_id: UserId,
    token: &str,
) -> DbResult<()> {
    if token.is_empty() {
        return Ok(());
    }
    block_on_db(async {
        sqlx::query(
            r#"UPDATE import_sessions SET metadata=jsonb_set(metadata,'{recovery_activity}',
            (metadata->'recovery_activity')-$1::text,true),updated_at=now()
            WHERE session_key=$2 AND user_id=$3 AND status <> 'confirmed'
              AND jsonb_typeof(metadata->'recovery_activity')='object'
              AND (metadata->'recovery_activity') ? $1"#,
        )
        .bind(token)
        .bind(session_id)
        .bind(user_id_i64(user_id)?)
        .execute(pool)
        .await?;
        Ok(())
    })
}
