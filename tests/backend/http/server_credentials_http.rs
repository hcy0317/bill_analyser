use axum::{
    body::{to_bytes, Body},
    http::Request,
    Router,
};
use bill_analyser_http::{build_router, HttpAppState, HttpShellConfig};
use serde_json::{json, Value};
use tower::ServiceExt;
#[path = "../db/postgres_test_support.rs"]
mod postgres_test_support;
const PROXY_SECRET: &str = "synthetic-test-proxy-secret-at-least-32-bytes";
mod passkey_fixture;
async fn call(
    app: &Router,
    path: &str,
    body: Value,
    token: Option<&str>,
    trusted: bool,
) -> Result<(u16, Value), Box<dyn std::error::Error>> {
    let mut request = Request::builder()
        .method(if body.is_null() { "GET" } else { "POST" })
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    if trusted {
        request = request
            .header("x-bill-tailscale-proxy-secret", PROXY_SECRET)
            .header("tailscale-user-login", "alice@example.test");
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_string()))?)
        .await?;
    let status = response.status().as_u16();
    let result = serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await?)?;
    Ok((status, result))
}
#[tokio::test]
async fn trusted_tailscale_needs_explicit_step_up_binding_and_preserves_two_factor(
) -> Result<(), Box<dyn std::error::Error>> {
    let db = postgres_test_support::isolated_postgres_database("tailscale_http")
        .await?
        .ok_or("database required")?;
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(username,password_hash) VALUES('alice',$1) RETURNING id",
    )
    .bind(bcrypt::hash("fixture-password", 4)?)
    .fetch_one(&db.pool)
    .await?;
    let mut url = url::Url::parse(&std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?)?;
    url.set_path(&db.db_name);
    let state = HttpAppState::new(
        HttpShellConfig::default()
            .with_postgres_url(url.to_string())?
            .with_auth_jwt_secret("fixture-auth-secret")
            .with_public_base_url("https://bill.example")
            .with_tailscale_auth_proxy_secret(PROXY_SECRET),
    )?;
    let app = build_router(state);
    let (_, methods) = call(&app, "/api/auth/methods", Value::Null, None, true).await?;
    assert_eq!(
        methods["result"],
        json!({"passkey":true,"tailscale":true,"tailscaleOidc":false})
    );
    assert_eq!(
        call(&app, "/api/auth/tailscale/login", json!({}), None, false)
            .await?
            .0,
        401
    );
    assert_eq!(
        call(&app, "/api/auth/tailscale/login", json!({}), None, true)
            .await?
            .0,
        401
    );
    let (_, login) = call(
        &app,
        "/api/auth/login",
        json!({"loginName":"alice","password":"fixture-password"}),
        None,
        false,
    )
    .await?;
    let token = login["result"]["token"].as_str().ok_or("login failed")?;
    assert_eq!(
        call(
            &app,
            "/api/profile/tailscale/bind",
            json!({}),
            Some(token),
            true
        )
        .await?
        .0,
        401
    );
    let (_, step) = call(
        &app,
        "/api/security/step-up/verify",
        json!({"password":"fixture-password"}),
        Some(token),
        false,
    )
    .await?;
    let step = step["result"]["stepUpToken"]
        .as_str()
        .ok_or("step-up failed")?;
    assert_eq!(
        call(
            &app,
            "/api/profile/tailscale/bind",
            json!({"stepUpToken":step}),
            Some(token),
            false
        )
        .await?
        .0,
        401
    );
    assert_eq!(
        call(
            &app,
            "/api/profile/tailscale/bind",
            json!({"stepUpToken":step}),
            Some(token),
            true
        )
        .await?
        .0,
        200
    );
    let (status, response) = call(&app, "/api/auth/tailscale/login", json!({}), None, true).await?;
    assert_eq!(status, 200);
    assert_eq!(response["result"]["need2FA"], false);
    sqlx::query(
        "UPDATE users SET metadata=metadata || '{\"two_factor_enabled\":true}'::jsonb WHERE id=$1",
    )
    .bind(user)
    .execute(&db.pool)
    .await?;
    let (status, response) = call(&app, "/api/auth/tailscale/login", json!({}), None, true).await?;
    assert_eq!(status, 200);
    assert_eq!(response["result"]["need2FA"], true);
    let pending = response["result"]["token"].as_str().unwrap();
    assert_eq!(
        call(
            &app,
            "/api/profile/credentials",
            Value::Null,
            Some(pending),
            true
        )
        .await?
        .0,
        401
    );
    assert_eq!(
        call(
            &app,
            "/api/profile/tailscale/unbind",
            json!({"stepUpToken":step}),
            Some(token),
            false
        )
        .await?
        .0,
        200
    );
    assert_eq!(
        call(&app, "/api/auth/tailscale/login", json!({}), None, true)
            .await?
            .0,
        401
    );
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn passkey_registration_and_login_verify_real_signatures_origins_uv_replays_and_revocation(
) -> Result<(), Box<dyn std::error::Error>> {
    let db = postgres_test_support::isolated_postgres_database("passkey_http")
        .await?
        .ok_or("database required")?;
    sqlx::query("INSERT INTO users(username,password_hash) VALUES('alice',$1)")
        .bind(bcrypt::hash("fixture-password", 4)?)
        .execute(&db.pool)
        .await?;
    let mut url = url::Url::parse(&std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?)?;
    url.set_path(&db.db_name);
    let app = build_router(HttpAppState::new(
        HttpShellConfig::default()
            .with_postgres_url(url.to_string())?
            .with_auth_jwt_secret("fixture-auth-secret")
            .with_public_base_url("https://bill.example"),
    )?);
    let (_, login) = call(
        &app,
        "/api/auth/login",
        json!({"loginName":"alice","password":"fixture-password"}),
        None,
        false,
    )
    .await?;
    let token = login["result"]["token"].as_str().ok_or("login failed")?;
    let (_, step) = call(
        &app,
        "/api/security/step-up/verify",
        json!({"password":"fixture-password"}),
        Some(token),
        false,
    )
    .await?;
    let step = step["result"]["stepUpToken"]
        .as_str()
        .ok_or("step failed")?;
    let auth = passkey_fixture::Authenticator::new();
    assert_eq!(
        call(
            &app,
            "/api/profile/passkeys/start",
            json!({"name":"Hello"}),
            Some(token),
            false
        )
        .await?
        .0,
        401
    );
    for (origin, uv, expected) in [
        ("https://evil.example", true, 401),
        ("https://bill.example", false, 401),
        ("https://bill.example", true, 200),
    ] {
        let (status, start) = call(
            &app,
            "/api/profile/passkeys/start",
            json!({"name":"Hello","stepUpToken":step}),
            Some(token),
            false,
        )
        .await?;
        assert_eq!(status, 200);
        let options = &start["result"];
        let challenge = options["options"]["publicKey"]["challenge"]
            .as_str()
            .ok_or("challenge missing")?;
        let payload = json!({"requestId":options["requestId"],"credential":auth.register(challenge,origin,uv)});
        assert_eq!(
            call(
                &app,
                "/api/profile/passkeys/finish",
                payload.clone(),
                Some(token),
                false
            )
            .await?
            .0,
            expected
        );
        assert_eq!(
            call(
                &app,
                "/api/profile/passkeys/finish",
                payload,
                Some(token),
                false
            )
            .await?
            .0,
            401
        );
    }
    let (_, list) = call(
        &app,
        "/api/profile/credentials",
        Value::Null,
        Some(token),
        false,
    )
    .await?;
    let credential_id = list["result"]["passkeys"][0]["id"]
        .as_str()
        .ok_or("passkey missing")?;
    assert!(list["result"]["passkeys"][0].get("credential").is_none());
    for (origin, uv, counter, expected) in [
        ("https://evil.example", true, 1, 401),
        ("https://bill.example", false, 1, 401),
        ("https://bill.example", true, 1, 200),
        ("https://bill.example", true, 1, 401),
    ] {
        let (status, start) = call(
            &app,
            "/api/auth/passkeys/start",
            json!({"loginName":"alice"}),
            None,
            false,
        )
        .await?;
        assert_eq!(status, 200);
        let options = &start["result"];
        let challenge = options["options"]["publicKey"]["challenge"]
            .as_str()
            .unwrap();
        let payload = json!({"requestId":options["requestId"],"credential":auth.authenticate(challenge,origin,counter,uv)});
        let (status, response) = call(
            &app,
            "/api/auth/passkeys/finish",
            payload.clone(),
            None,
            false,
        )
        .await?;
        assert_eq!(status, expected);
        if status == 200 {
            assert_eq!(response["result"]["need2FA"], false);
            assert!(response["result"]["token"].is_string());
        }
        assert_eq!(
            call(&app, "/api/auth/passkeys/finish", payload, None, false)
                .await?
                .0,
            401
        );
    }
    let (_, start) = call(
        &app,
        "/api/auth/passkeys/start",
        json!({"loginName":"alice"}),
        None,
        false,
    )
    .await?;
    let options = &start["result"];
    let challenge = options["options"]["publicKey"]["challenge"]
        .as_str()
        .unwrap();
    assert_eq!(
        call(
            &app,
            "/api/profile/passkeys/remove",
            json!({"id":credential_id,"stepUpToken":step}),
            Some(token),
            false
        )
        .await?
        .0,
        200
    );
    assert_eq!(call(&app,"/api/auth/passkeys/finish",json!({"requestId":options["requestId"],"credential":auth.authenticate(challenge,"https://bill.example",2,true)}),None,false).await?.0,401);
    db.cleanup().await?;
    Ok(())
}
