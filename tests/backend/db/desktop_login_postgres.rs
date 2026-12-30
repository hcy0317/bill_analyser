use bill_analyser_db::{auth_desktop::*, PostgresPool};
#[path = "postgres_test_support.rs"]
mod postgres_test_support;
async fn identity(pool: &PostgresPool) -> Result<i64, Box<dyn std::error::Error>> {
    let id = sqlx::query_scalar(
        "INSERT INTO users(username,email) VALUES('native','native@example.test') RETURNING id",
    )
    .fetch_one(pool)
    .await?;
    sqlx::query("INSERT INTO token_sessions(user_id,token_hash,expires_at,is_active) VALUES($1,'browser-session',now()+interval '1 hour',true)").bind(id).execute(pool).await?;
    Ok(id)
}
#[tokio::test]
async fn desktop_approval_is_proof_bound_one_use_expiring_and_session_bound(
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(db) = postgres_test_support::isolated_postgres_database("desktop_login").await? else {
        return Ok(());
    };
    let user = identity(&db.pool).await?;
    create_desktop_login(
        &db.pool,
        "request",
        "challenge",
        "ABCD1234",
        "Desktop",
        "source",
    )
    .await?;
    assert_eq!(
        desktop_login_status(&db.pool, "request", "wrong").await?,
        None
    );
    assert_eq!(
        desktop_login_status(&db.pool, "request", "challenge").await?,
        Some(false)
    );
    assert!(consume_desktop_login(&db.pool, "request", "challenge")
        .await?
        .is_none());
    assert!(
        !approve_desktop_login(&db.pool, "request", "bad", user, "browser-session", true).await?
    );
    assert!(
        !approve_desktop_login(
            &db.pool,
            "request",
            "ABCD1234",
            user + 1,
            "browser-session",
            true
        )
        .await?
    );
    assert!(
        approve_desktop_login(
            &db.pool,
            "request",
            "ABCD1234",
            user,
            "browser-session",
            true
        )
        .await?
    );
    assert!(
        !approve_desktop_login(
            &db.pool,
            "request",
            "ABCD1234",
            user,
            "browser-session",
            true
        )
        .await?
    );
    assert_eq!(
        desktop_login_status(&db.pool, "request", "challenge").await?,
        Some(true)
    );
    let (a, b) = tokio::join!(
        consume_desktop_login(&db.pool, "request", "challenge"),
        consume_desktop_login(&db.pool, "request", "challenge")
    );
    assert_eq!(
        [a?, b?].into_iter().flatten().collect::<Vec<_>>(),
        vec![user]
    );
    assert!(read_desktop_login(&db.pool, "request").await?.is_none());
    for id in ["cancel", "expire", "revoke"] {
        create_desktop_login(&db.pool, id, "challenge", "ABCD1234", "Desktop", "source").await?;
    }
    assert!(
        approve_desktop_login(
            &db.pool,
            "cancel",
            "ABCD1234",
            user,
            "browser-session",
            false
        )
        .await?
    );
    assert_eq!(
        desktop_login_status(&db.pool, "cancel", "challenge").await?,
        None
    );
    sqlx::query(
        "UPDATE desktop_login_requests SET expires_at=now()-interval '1 second' WHERE id='expire'",
    )
    .execute(&db.pool)
    .await?;
    assert!(
        !approve_desktop_login(
            &db.pool,
            "expire",
            "ABCD1234",
            user,
            "browser-session",
            true
        )
        .await?
    );
    assert!(
        approve_desktop_login(
            &db.pool,
            "revoke",
            "ABCD1234",
            user,
            "browser-session",
            true
        )
        .await?
    );
    sqlx::query("UPDATE token_sessions SET is_active=false WHERE user_id=$1")
        .bind(user)
        .execute(&db.pool)
        .await?;
    assert_eq!(
        desktop_login_status(&db.pool, "revoke", "challenge").await?,
        None
    );
    assert!(consume_desktop_login(&db.pool, "revoke", "challenge")
        .await?
        .is_none());
    for n in 0..20 {
        create_desktop_login(
            &db.pool,
            &format!("limit{n}"),
            "challenge",
            "ABCD1234",
            "Desktop",
            "other-source",
        )
        .await?;
    }
    assert!(create_desktop_login(
        &db.pool,
        "excess",
        "challenge",
        "ABCD1234",
        "Desktop",
        "other-source"
    )
    .await
    .is_err());
    db.cleanup().await?;
    Ok(())
}
