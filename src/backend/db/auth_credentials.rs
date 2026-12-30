//! Server-side WebAuthn state and explicitly bound trusted ingress identities.
use crate::{DbError, DbResult, PostgresPool};
use serde_json::Value;

pub struct AuthChallengeDraft<'a> {
    pub id: &'a str,
    pub user_id: i64,
    pub purpose: &'a str,
    pub session_hash: &'a str,
    pub source_hash: &'a str,
    pub state: Value,
}

pub struct StoredPasskey {
    pub credential_id: String,
    pub name: String,
    pub credential: Value,
    pub version: i64,
}

pub async fn store_auth_challenge(
    pool: &PostgresPool,
    draft: &AuthChallengeDraft<'_>,
) -> DbResult<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(47810248)")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM auth_challenges WHERE expires_at<=now()")
        .execute(&mut *tx)
        .await?;
    let counts:(i64,i64,i64)=sqlx::query_as("SELECT count(*),count(*) FILTER (WHERE source_hash=$1),count(*) FILTER (WHERE user_id=$2) FROM auth_challenges")
        .bind(draft.source_hash).bind(draft.user_id).fetch_one(&mut *tx).await?;
    if counts.0 >= 10000 || counts.1 >= 20 || counts.2 >= 10 {
        return Err(DbError::InvalidOperation(
            "authentication challenge limit".into(),
        ));
    }
    sqlx::query("INSERT INTO auth_challenges(id,user_id,purpose,session_hash,source_hash,state) VALUES($1,$2,$3,$4,$5,$6)")
        .bind(draft.id).bind(draft.user_id).bind(draft.purpose).bind(draft.session_hash).bind(draft.source_hash).bind(&draft.state).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn consume_auth_challenge(
    pool: &PostgresPool,
    id: &str,
    purpose: &str,
    user: Option<i64>,
    session_hash: &str,
) -> DbResult<Option<(i64, Value)>> {
    Ok(sqlx::query_as("DELETE FROM auth_challenges WHERE id=$1 AND purpose=$2 AND ($3::bigint IS NULL OR user_id=$3) AND session_hash=$4 AND expires_at>now() RETURNING user_id,state")
        .bind(id).bind(purpose).bind(user).bind(session_hash).fetch_optional(pool).await?)
}

pub async fn list_passkeys(pool: &PostgresPool, user: i64) -> DbResult<Vec<StoredPasskey>> {
    let rows:Vec<(String,String,Value,i64)>=sqlx::query_as("SELECT credential_id,name,credential,version FROM user_passkeys WHERE user_id=$1 ORDER BY created_at,credential_id").bind(user).fetch_all(pool).await?;
    Ok(rows
        .into_iter()
        .map(|(credential_id, name, credential, version)| StoredPasskey {
            credential_id,
            name,
            credential,
            version,
        })
        .collect())
}

pub async fn store_passkey(
    pool: &PostgresPool,
    user: i64,
    id: &str,
    name: &str,
    credential: &Value,
) -> DbResult<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT id FROM users WHERE id=$1 FOR UPDATE")
        .bind(user)
        .fetch_one(&mut *tx)
        .await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM user_passkeys WHERE user_id=$1")
        .bind(user)
        .fetch_one(&mut *tx)
        .await?;
    if count >= 10 {
        return Err(DbError::InvalidOperation("passkey limit".into()));
    }
    sqlx::query(
        "INSERT INTO user_passkeys(credential_id,user_id,name,credential) VALUES($1,$2,$3,$4)",
    )
    .bind(id)
    .bind(user)
    .bind(name)
    .bind(credential)
    .execute(&mut *tx)
    .await?;
    credential_audit(&mut tx, user, "passkey_registered").await?;
    tx.commit().await?;
    Ok(())
}

/// CAS prevents a revoked credential or stale concurrent challenge from issuing a session.
pub async fn update_passkey(
    pool: &PostgresPool,
    user: i64,
    id: &str,
    version: i64,
    credential: &Value,
) -> DbResult<bool> {
    Ok(sqlx::query("UPDATE user_passkeys SET credential=$1,version=version+1,last_used_at=now() WHERE user_id=$2 AND credential_id=$3 AND version=$4")
        .bind(credential).bind(user).bind(id).bind(version).execute(pool).await?.rows_affected()==1)
}

pub async fn remove_passkey(pool: &PostgresPool, user: i64, id: &str) -> DbResult<bool> {
    let mut tx = pool.begin().await?;
    let removed = sqlx::query("DELETE FROM user_passkeys WHERE user_id=$1 AND credential_id=$2")
        .bind(user)
        .bind(id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        == 1;
    if removed {
        credential_audit(&mut tx, user, "passkey_removed").await?;
    }
    tx.commit().await?;
    Ok(removed)
}

pub async fn bind_tailscale_identity(
    pool: &PostgresPool,
    user: i64,
    identity: &str,
) -> DbResult<()> {
    // No overwrite or email auto-link: changing the binding requires explicit unlink.
    let mut tx = pool.begin().await?;
    sqlx::query("INSERT INTO user_external_auths(user_id,external_auth_category,external_auth_type,external_user_id,external_username) VALUES($1,'tailscale','tailscale',$2,$2)").bind(user).bind(identity).execute(&mut *tx).await?;
    credential_audit(&mut tx, user, "tailscale_bound").await?;
    tx.commit().await?;
    Ok(())
}

pub async fn read_tailscale_identity(pool: &PostgresPool, user: i64) -> DbResult<Option<String>> {
    Ok(sqlx::query_scalar("SELECT external_user_id FROM user_external_auths WHERE user_id=$1 AND external_auth_type='tailscale'").bind(user).fetch_optional(pool).await?)
}

pub async fn tailscale_identity_user(pool: &PostgresPool, identity: &str) -> DbResult<Option<i64>> {
    Ok(sqlx::query_scalar("SELECT user_id FROM user_external_auths WHERE external_auth_type='tailscale' AND external_user_id=$1").bind(identity).fetch_optional(pool).await?)
}

pub async fn unbind_tailscale_identity(pool: &PostgresPool, user: i64) -> DbResult<bool> {
    let mut tx = pool.begin().await?;
    let removed = sqlx::query(
        "DELETE FROM user_external_auths WHERE user_id=$1 AND external_auth_type='tailscale'",
    )
    .bind(user)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if removed {
        credential_audit(&mut tx, user, "tailscale_unbound").await?;
    }
    tx.commit().await?;
    Ok(removed)
}

async fn credential_audit(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user: i64,
    action: &str,
) -> DbResult<()> {
    sqlx::query("INSERT INTO business_audit_events(user_id,entity_type,entity_id,action,actor) VALUES($1,'auth',$2,$3,'user')").bind(user).bind(user.to_string()).bind(action).execute(&mut **tx).await?;
    Ok(())
}

#[derive(Clone)]
pub struct OidcTransactionDraft<'a> {
    pub id: &'a str,
    pub purpose: &'a str,
    pub user_id: Option<i64>,
    pub session_hash: &'a str,
    pub source_hash: &'a str,
    pub state: Value,
    pub ttl_secs: i64,
}

pub async fn store_oidc_transaction(
    pool: &PostgresPool,
    draft: &OidcTransactionDraft<'_>,
) -> DbResult<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(47810251)")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM oidc_auth_transactions WHERE expires_at <= now()")
        .execute(&mut *tx)
        .await?;
    let (total,source,user): (i64,i64,i64) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE source_hash=$1), count(*) FILTER (WHERE user_id=$2)
         FROM oidc_auth_transactions"
    ).bind(draft.source_hash).bind(draft.user_id).fetch_one(&mut *tx).await?;
    if total >= 10_000 || source >= 20 || user >= 10 {
        return Err(DbError::InvalidOperation("OIDC transaction limit".into()));
    }
    sqlx::query(
        "INSERT INTO oidc_auth_transactions(id,purpose,user_id,session_hash,source_hash,state,expires_at)
         VALUES($1,$2,$3,$4,$5,$6,now()+$7::bigint * interval '1 second')"
    ).bind(draft.id).bind(draft.purpose).bind(draft.user_id).bind(draft.session_hash)
    .bind(draft.source_hash).bind(&draft.state).bind(draft.ttl_secs).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// A wrong cookie or a ticket presented as OAuth state cannot burn the transaction.
pub async fn consume_oidc_transaction(
    pool: &PostgresPool,
    id: &str,
    purposes: &[&str],
    session_hash: &str,
) -> DbResult<Option<(String, Option<i64>, Value)>> {
    Ok(sqlx::query_as(
        "DELETE FROM oidc_auth_transactions WHERE id=$1 AND purpose=ANY($2) AND session_hash=$3
         AND expires_at>now() RETURNING purpose,user_id,state",
    )
    .bind(id)
    .bind(purposes)
    .bind(session_hash)
    .fetch_optional(pool)
    .await?)
}

pub async fn peek_oidc_transaction(
    pool: &PostgresPool,
    id: &str,
    purposes: &[&str],
    session_hash: &str,
) -> DbResult<Option<(String, Option<i64>, Value)>> {
    Ok(sqlx::query_as(
        "SELECT purpose,user_id,state FROM oidc_auth_transactions WHERE id=$1 AND purpose=ANY($2) AND session_hash=$3
         AND expires_at>now()",
    )
    .bind(id)
    .bind(purposes)
    .bind(session_hash)
    .fetch_optional(pool)
    .await?)
}

/// Reserve a password check before bcrypt. Concurrent UPDATEs recheck the bound on the locked row.
pub async fn reserve_oidc_link_attempt(
    pool: &PostgresPool,
    id: &str,
    session_hash: &str,
) -> DbResult<Option<(Option<i64>, Value)>> {
    let attempt = sqlx::query_as(
        "UPDATE oidc_auth_transactions
         SET state = jsonb_set(state, '{failed_attempts}',
             to_jsonb(COALESCE((state->>'failed_attempts')::int, 0) + 1))
         WHERE id=$1 AND purpose='link' AND session_hash=$2 AND expires_at>now()
           AND COALESCE((state->>'failed_attempts')::int, 0) < 5
         RETURNING user_id, state",
    )
    .bind(id)
    .bind(session_hash)
    .fetch_optional(pool)
    .await?;
    if attempt.is_none() {
        sqlx::query(
            "DELETE FROM oidc_auth_transactions WHERE id=$1 AND purpose='link' AND session_hash=$2
             AND (expires_at<=now() OR (state->>'failed_attempts')::int >= 5)",
        )
        .bind(id)
        .bind(session_hash)
        .execute(pool)
        .await?;
    }
    Ok(attempt)
}

pub async fn bind_tailscale_oidc_identity(
    pool: &PostgresPool,
    user: i64,
    identity: &str,
    label: &str,
    metadata: &Value,
) -> DbResult<()> {
    let mut tx = pool.begin().await?;
    insert_tailscale_oidc_identity(&mut tx, user, identity, label, metadata).await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn insert_tailscale_oidc_identity(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user: i64,
    identity: &str,
    label: &str,
    metadata: &Value,
) -> DbResult<()> {
    sqlx::query(
        "INSERT INTO user_external_auths(user_id,external_auth_category,external_auth_type,external_user_id,external_username,metadata)
         VALUES($1,'tailscale','tailscale_oidc',$2,$3,$4)"
    ).bind(user).bind(identity).bind(label).bind(metadata).execute(&mut **tx).await?;
    credential_audit(tx, user, "tailscale_oidc_bound").await?;
    Ok(())
}

pub async fn read_tailscale_oidc_identity(
    pool: &PostgresPool,
    user: i64,
) -> DbResult<Option<String>> {
    Ok(sqlx::query_scalar("SELECT external_username FROM user_external_auths WHERE user_id=$1 AND external_auth_type='tailscale_oidc'").bind(user).fetch_optional(pool).await?)
}

pub async fn tailscale_oidc_identity_user(
    pool: &PostgresPool,
    identity: &str,
) -> DbResult<Option<i64>> {
    Ok(sqlx::query_scalar("SELECT user_id FROM user_external_auths WHERE external_auth_type='tailscale_oidc' AND external_user_id=$1").bind(identity).fetch_optional(pool).await?)
}

pub async fn unbind_tailscale_oidc_identity(pool: &PostgresPool, user: i64) -> DbResult<bool> {
    let mut tx = pool.begin().await?;
    let removed = sqlx::query(
        "DELETE FROM user_external_auths WHERE user_id=$1 AND external_auth_type='tailscale_oidc'",
    )
    .bind(user)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if removed {
        credential_audit(&mut tx, user, "tailscale_oidc_unbound").await?;
    }
    tx.commit().await?;
    Ok(removed)
}
