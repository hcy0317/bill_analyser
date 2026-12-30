use bill_analyser_db::{auth_credentials::*, PostgresPool};
use serde_json::json;
#[path = "postgres_test_support.rs"]
mod postgres_test_support;
async fn user(pool: &PostgresPool, name: &str) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("INSERT INTO users(username) VALUES($1) RETURNING id")
        .bind(name)
        .fetch_one(pool)
        .await
}
#[tokio::test]
async fn passkeys_challenges_and_trusted_identity_bindings_are_scoped_and_one_use(
) -> Result<(), Box<dyn std::error::Error>> {
    let db = postgres_test_support::isolated_postgres_database("server_credentials")
        .await?
        .ok_or("isolated database required")?;
    let alice = user(&db.pool, "alice").await?;
    let bob = user(&db.pool, "bob").await?;
    store_auth_challenge(
        &db.pool,
        &AuthChallengeDraft {
            id: "registration",
            user_id: alice,
            purpose: "register",
            session_hash: "browser",
            source_hash: "source",
            state: json!({"challenge":"server-only"}),
        },
    )
    .await?;
    assert!(
        consume_auth_challenge(&db.pool, "registration", "authenticate", None, "")
            .await?
            .is_none()
    );
    assert!(
        consume_auth_challenge(&db.pool, "registration", "register", Some(bob), "browser")
            .await?
            .is_none()
    );
    assert!(consume_auth_challenge(
        &db.pool,
        "registration",
        "register",
        Some(alice),
        "other-browser"
    )
    .await?
    .is_none());
    let (a, b) = tokio::join!(
        consume_auth_challenge(&db.pool, "registration", "register", Some(alice), "browser"),
        consume_auth_challenge(&db.pool, "registration", "register", Some(alice), "browser")
    );
    assert_eq!([a?, b?].into_iter().flatten().count(), 1);
    store_passkey(
        &db.pool,
        alice,
        "credential",
        "Windows Hello",
        &json!({"key":"public"}),
    )
    .await?;
    assert!(
        store_passkey(&db.pool, bob, "credential", "stolen", &json!({}))
            .await
            .is_err()
    );
    assert!(list_passkeys(&db.pool, bob).await?.is_empty());
    let rows = list_passkeys(&db.pool, alice).await?;
    assert_eq!(rows[0].name, "Windows Hello");
    assert!(!update_passkey(&db.pool, bob, "credential", 1, &json!({})).await?);
    assert!(update_passkey(&db.pool, alice, "credential", 1, &json!({"counter":1})).await?);
    assert!(!update_passkey(&db.pool, alice, "credential", 1, &json!({})).await?);
    assert!(!remove_passkey(&db.pool, bob, "credential").await?);
    assert!(remove_passkey(&db.pool, alice, "credential").await?);
    assert!(!update_passkey(&db.pool, alice, "credential", 2, &json!({})).await?);
    bind_tailscale_identity(&db.pool, alice, "alice@example.test").await?;
    assert_eq!(
        tailscale_identity_user(&db.pool, "alice@example.test").await?,
        Some(alice)
    );
    assert!(bind_tailscale_identity(&db.pool, bob, "alice@example.test")
        .await
        .is_err());
    assert_eq!(
        read_tailscale_identity(&db.pool, alice).await?,
        Some("alice@example.test".into())
    );
    assert!(!unbind_tailscale_identity(&db.pool, bob).await?);
    assert!(unbind_tailscale_identity(&db.pool, alice).await?);
    assert_eq!(
        tailscale_identity_user(&db.pool, "alice@example.test").await?,
        None
    );
    store_auth_challenge(
        &db.pool,
        &AuthChallengeDraft {
            id: "expire",
            user_id: alice,
            purpose: "authenticate",
            session_hash: "",
            source_hash: "source",
            state: json!({}),
        },
    )
    .await?;
    sqlx::query("UPDATE auth_challenges SET expires_at=now()-interval '1 second'")
        .execute(&db.pool)
        .await?;
    assert!(
        consume_auth_challenge(&db.pool, "expire", "authenticate", None, "")
            .await?
            .is_none()
    );
    for n in 0..10 {
        store_auth_challenge(
            &db.pool,
            &AuthChallengeDraft {
                id: &format!("limit{n}"),
                user_id: alice,
                purpose: "authenticate",
                session_hash: "",
                source_hash: "bounded",
                state: json!({}),
            },
        )
        .await?;
        store_passkey(&db.pool, alice, &format!("key{n}"), "device", &json!({})).await?;
    }
    assert!(store_auth_challenge(
        &db.pool,
        &AuthChallengeDraft {
            id: "over",
            user_id: alice,
            purpose: "authenticate",
            session_hash: "",
            source_hash: "bounded",
            state: json!({})
        }
    )
    .await
    .is_err());
    assert!(
        store_passkey(&db.pool, alice, "excess", "device", &json!({}))
            .await
            .is_err()
    );
    let events:i64=sqlx::query_scalar("SELECT count(*) FROM business_audit_events WHERE user_id=$1 AND action IN ('passkey_registered','passkey_removed','tailscale_bound','tailscale_unbound')").bind(alice).fetch_one(&db.pool).await?;
    assert_eq!(events, 14);
    sqlx::query("ALTER TABLE business_audit_events RENAME TO unavailable_credential_audit")
        .execute(&db.pool)
        .await?;
    assert!(remove_passkey(&db.pool, alice, "key0").await.is_err());
    assert_eq!(list_passkeys(&db.pool, alice).await?.len(), 10);
    assert!(bind_tailscale_identity(&db.pool, bob, "bob@example.test")
        .await
        .is_err());
    assert!(read_tailscale_identity(&db.pool, bob).await?.is_none());
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn oidc_one_use_expiry_caps_and_explicit_binding() -> Result<(), Box<dyn std::error::Error>> {
    let db = postgres_test_support::isolated_postgres_database("oidc_credentials")
        .await?
        .ok_or("database required")?;
    let pool = &db.pool;
    let alice = user(pool, "alice").await?;
    let bob = user(pool, "bob").await?;
    let mut draft = OidcTransactionDraft {
        id: "initial",
        purpose: "bind",
        user_id: Some(alice),
        session_hash: "browser",
        source_hash: "peer",
        state: json!({"nonce":"secret"}),
        ttl_secs: 300,
    };
    store_oidc_transaction(pool, &draft).await?;
    assert!(
        consume_oidc_transaction(pool, "initial", &["ticket"], "browser")
            .await?
            .is_none()
    );
    assert!(
        consume_oidc_transaction(pool, "initial", &["bind"], "wrong")
            .await?
            .is_none()
    );
    let (a, b) = tokio::join!(
        consume_oidc_transaction(pool, "initial", &["bind", "login"], "browser"),
        consume_oidc_transaction(pool, "initial", &["bind"], "browser"),
    );
    let won: Vec<_> = [a?, b?].into_iter().flatten().collect();
    assert_eq!(won, vec![("bind".into(), Some(alice), draft.state.clone())]);
    draft.purpose = "ticket";
    draft.ttl_secs = 60;
    store_oidc_transaction(pool, &draft).await?;
    sqlx::query("UPDATE oidc_auth_transactions SET expires_at=now()-interval '1 second'")
        .execute(pool)
        .await?;
    assert!(
        consume_oidc_transaction(pool, "initial", &["ticket"], "browser")
            .await?
            .is_none()
    );
    for n in 0..10 {
        store_oidc_transaction(
            pool,
            &OidcTransactionDraft {
                id: &format!("ticket{n}"),
                ..draft.clone()
            },
        )
        .await?;
    }
    assert!(store_oidc_transaction(pool, &draft).await.is_err());
    draft.purpose = "login";
    draft.user_id = None;
    for n in 0..10 {
        store_oidc_transaction(
            pool,
            &OidcTransactionDraft {
                id: &format!("login{n}"),
                ..draft.clone()
            },
        )
        .await?;
    }
    assert!(store_oidc_transaction(pool, &draft).await.is_err());
    let key = "https://id.example#1";
    let label = "alice@example.test";
    let metadata = json!({"issuer":"https://id.example","sub":"1"});
    bind_tailscale_oidc_identity(pool, alice, key, label, &metadata).await?;
    assert!(
        bind_tailscale_oidc_identity(pool, bob, key, label, &metadata)
            .await
            .is_err()
    );
    assert!(
        bind_tailscale_oidc_identity(pool, alice, "https://id.example#2", label, &metadata)
            .await
            .is_err()
    );
    assert_eq!(
        read_tailscale_oidc_identity(pool, alice).await?.as_deref(),
        Some(label)
    );
    assert_eq!(tailscale_oidc_identity_user(pool, key).await?, Some(alice));
    assert!(!unbind_tailscale_oidc_identity(pool, bob).await?);
    assert!(unbind_tailscale_oidc_identity(pool, alice).await?);
    assert_eq!(tailscale_oidc_identity_user(pool, key).await?, None);
    let events: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM business_audit_events WHERE user_id=$1 ORDER BY action",
    )
    .bind(alice)
    .fetch_all(pool)
    .await?;
    assert_eq!(events, ["tailscale_oidc_bound", "tailscale_oidc_unbound"]);
    bind_tailscale_oidc_identity(pool, bob, key, label, &metadata).await?;
    sqlx::query("ALTER TABLE business_audit_events RENAME TO missing_audit")
        .execute(pool)
        .await?;
    assert!(unbind_tailscale_oidc_identity(pool, bob).await.is_err());
    assert_eq!(tailscale_oidc_identity_user(pool, key).await?, Some(bob));
    db.cleanup().await?;
    Ok(())
}
