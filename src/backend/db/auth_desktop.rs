//! Short-lived, proof-bound desktop authorization. Never stores bearer credentials.
use crate::{DbError, DbResult, PostgresPool};

pub async fn create_desktop_login(
    pool: &PostgresPool,
    id: &str,
    challenge: &str,
    user_code: &str,
    client_name: &str,
    source_hash: &str,
) -> DbResult<()> {
    let mut tx = pool.begin().await?;
    // A shared lock makes both per-source and global admission limits atomic.
    sqlx::query("SELECT pg_advisory_xact_lock(47810247)")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM desktop_login_requests WHERE expires_at <= now()")
        .execute(&mut *tx)
        .await?;
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE source_hash=$1) FROM desktop_login_requests",
    )
    .bind(source_hash)
    .fetch_one(&mut *tx)
    .await?;
    if counts.0 >= 10000 || counts.1 >= 20 {
        return Err(DbError::InvalidOperation(
            "desktop login request limit".into(),
        ));
    }
    sqlx::query("INSERT INTO desktop_login_requests(id,challenge,user_code,client_name,source_hash) VALUES($1,$2,$3,$4,$5)")
        .bind(id).bind(challenge).bind(user_code).bind(client_name).bind(source_hash)
        .execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Only the display name is public to the authenticated approver; they must enter
/// the comparison code displayed by their own desktop, not one supplied by a link.
pub async fn read_desktop_login(pool: &PostgresPool, id: &str) -> DbResult<Option<String>> {
    Ok(sqlx::query_scalar("SELECT client_name FROM desktop_login_requests WHERE id=$1 AND expires_at>now() AND approved_session_id IS NULL")
        .bind(id).fetch_optional(pool).await?)
}

pub async fn desktop_login_status(
    pool: &PostgresPool,
    id: &str,
    challenge: &str,
) -> DbResult<Option<bool>> {
    Ok(sqlx::query_scalar(
        "SELECT r.approved_session_id IS NOT NULL FROM desktop_login_requests r
         LEFT JOIN token_sessions s ON s.id=r.approved_session_id
         WHERE r.id=$1 AND r.challenge=$2 AND r.expires_at>now()
         AND (r.approved_session_id IS NULL OR (s.is_active AND s.expires_at>now()))",
    )
    .bind(id)
    .bind(challenge)
    .fetch_optional(pool)
    .await?)
}

pub async fn approve_desktop_login(
    pool: &PostgresPool,
    id: &str,
    code: &str,
    user_id: i64,
    token_hash: &str,
    approve: bool,
) -> DbResult<bool> {
    // Both decline and approve require the same current authenticated session.
    let query = if approve {
        "UPDATE desktop_login_requests r SET approved_session_id=s.id FROM token_sessions s
         WHERE r.id=$1 AND r.user_code=$2 AND r.expires_at>now() AND r.approved_session_id IS NULL
         AND s.user_id=$3 AND s.token_hash=$4 AND s.is_active AND s.expires_at>now()"
    } else {
        "DELETE FROM desktop_login_requests r USING token_sessions s
         WHERE r.id=$1 AND r.user_code=$2 AND r.expires_at>now() AND r.approved_session_id IS NULL
         AND s.user_id=$3 AND s.token_hash=$4 AND s.is_active AND s.expires_at>now()"
    };
    Ok(sqlx::query(query)
        .bind(id)
        .bind(code)
        .bind(user_id)
        .bind(token_hash)
        .execute(pool)
        .await?
        .rows_affected()
        == 1)
}

pub async fn consume_desktop_login(
    pool: &PostgresPool,
    id: &str,
    challenge: &str,
) -> DbResult<Option<i64>> {
    Ok(sqlx::query_scalar(
        "DELETE FROM desktop_login_requests r USING token_sessions s
         WHERE r.id=$1 AND r.challenge=$2 AND r.expires_at>now()
         AND s.id=r.approved_session_id AND s.is_active AND s.expires_at>now()
         RETURNING s.user_id",
    )
    .bind(id)
    .bind(challenge)
    .fetch_optional(pool)
    .await?)
}
