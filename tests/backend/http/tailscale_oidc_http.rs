//! Exercise both sides of OIDC over loopback, with real PostgreSQL sessions.
use axum::{
    extract::{Query, State},
    http::{header, HeaderMap, StatusCode},
    response::Redirect,
    routing::{get, post},
    Form, Json, Router,
};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD as B64},
    Engine,
};
use bill_analyser_http::{build_router, HttpAppState, HttpShellConfig};
use chrono::Utc;
use reqwest::{Client, Response};
use ring::{
    rand::SystemRandom,
    signature::{EcdsaKeyPair, Ed25519KeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering::SeqCst},
        Arc, Mutex,
    },
};
use tokio::net::TcpListener;
use url::Url;

#[path = "../db/postgres_test_support.rs"]
mod postgres_test_support;

const LOGIN: &str = "/api/auth/tailscale/oidc/start";
const CALLBACK: &str = "/api/auth/tailscale/oidc/callback";
const LINK: &str = "/api/auth/tailscale/oidc/link";
const COMPLETE: &str = "/api/auth/tailscale/oidc/complete";
const BIND: &str = "/api/profile/tailscale/oidc/start";
const UNBIND: &str = "/api/profile/tailscale/oidc/unbind";
const TX: &str = "bill_ts_oidc_tx";
const TICKET: &str = "bill_ts_oidc_ticket";
const CLIENT_ID: &str = "client:id";
const SECRET: &str = "mock +:secret";

type Params = HashMap<String, String>;
struct Idp {
    issuer: String,
    redirect: String,
    ed: Ed25519KeyPair,
    ec: EcdsaKeyPair,
    requests: Mutex<HashMap<String, Params>>,
    discovery: AtomicUsize,
    keys: AtomicUsize,
    mode: AtomicUsize,
    extra_claims: Mutex<Value>,
}

async fn discovery(State(idp): State<Arc<Idp>>) -> Json<Value> {
    idp.discovery.fetch_add(1, SeqCst);
    Json(json!({
        "issuer":idp.issuer,"authorization_endpoint":format!("{}/authorize",idp.issuer),
        "token_endpoint":format!("{}/token",idp.issuer),"jwks_uri":format!("{}/jwks.json",idp.issuer),
        "token_endpoint_auth_methods_supported":["client_secret_basic","client_secret_post"]
    }))
}

async fn jwks(State(idp): State<Arc<Idp>>) -> Json<Value> {
    let key = if idp.keys.fetch_add(1, SeqCst) == 0 {
        json!({"kty":"OKP","crv":"Ed25519","kid":"ed","x":B64.encode(idp.ed.public_key())})
    } else {
        let point = idp.ec.public_key().as_ref();
        json!({"kty":"EC","crv":"P-256","kid":"ec","x":B64.encode(&point[1..33]),"y":B64.encode(&point[33..])})
    };
    Json(json!({"keys":[key]}))
}

async fn authorize(State(idp): State<Arc<Idp>>, Query(params): Query<Params>) -> Redirect {
    assert_eq!(params["response_type"], "code");
    assert_eq!(params["scope"], "openid profile email");
    assert_eq!(params["client_id"], CLIENT_ID);
    assert_eq!(params["code_challenge_method"], "S256");
    assert_eq!(params["redirect_uri"], idp.redirect);
    assert_eq!(params["nonce"].len(), 43);
    let state = params["state"].clone();
    let code = format!("code-{state}");
    idp.requests.lock().unwrap().insert(code.clone(), params);
    Redirect::to(&format!("{}?state={state}&code={code}", idp.redirect))
}

async fn token(
    State(idp): State<Arc<Idp>>,
    headers: HeaderMap,
    Form(form): Form<Params>,
) -> Result<Json<Value>, StatusCode> {
    let params = idp
        .requests
        .lock()
        .unwrap()
        .remove(&form["code"])
        .ok_or(StatusCode::BAD_REQUEST)?;
    assert_eq!(
        headers[header::AUTHORIZATION],
        format!("Basic {}", STANDARD.encode("client%3Aid:mock+%2B%3Asecret"))
    );
    assert_eq!(
        headers[header::USER_AGENT],
        bill_analyser_core::outbound_user_agent::outbound_user_agent()
    );
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["redirect_uri"], idp.redirect);
    assert!(!form.contains_key("client_secret"));
    assert_eq!(
        B64.encode(Sha256::digest(form["code_verifier"].as_bytes())),
        params["code_challenge"]
    );
    let mode = idp.mode.load(SeqCst);
    let header = match mode {
        0 => json!({"alg":"EdDSA","kid":"ed"}),
        2 => json!({"alg":"ES256","kid":"unknown"}),
        _ => json!({"alg":"ES256","kid":"ec"}),
    };
    let now = Utc::now().timestamp();
    let mut claims = json!({"iss":idp.issuer,"aud":CLIENT_ID,"sub":"subject-42","email":"alice@example.test",
        "tailnet":if mode == 3 {"other"} else {"Blue"},"nonce":params["nonce"],"iat":now,"exp":now+90});
    if mode == 4 {
        return Err(StatusCode::BAD_GATEWAY);
    }
    for (name, value) in idp.extra_claims.lock().unwrap().as_object().unwrap() {
        claims[name] = value.clone();
    }
    if claims["sub"] == "use-request-state" {
        claims["sub"] = json!(params["state"]);
    }
    let msg = format!(
        "{}.{}",
        B64.encode(header.to_string()),
        B64.encode(claims.to_string())
    );
    let sig = if mode == 0 {
        idp.ed.sign(msg.as_bytes())
    } else {
        idp.ec.sign(&SystemRandom::new(), msg.as_bytes()).unwrap()
    };
    Ok(Json(
        json!({"id_token":format!("{msg}.{}",B64.encode(sig.as_ref())),"access_token":"never-forward"}),
    ))
}

async fn json_body(response: Response) -> Value {
    let value: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!(value["success"], true, "expected successful response");
    value["result"].clone()
}

fn cookie(response: &Response, name: &str, ttl: u32) -> String {
    let line = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .find(|line| line.starts_with(&format!("{name}=")))
        .unwrap();
    for attr in [
        "HttpOnly",
        "SameSite=Lax",
        "Path=/api/auth/tailscale/oidc",
        &format!("Max-Age={ttl}"),
    ] {
        assert!(line.contains(attr));
    }
    assert!(!line.contains("Secure"));
    line.split(';').next().unwrap().to_string()
}

fn location(response: &Response) -> String {
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let url = response.headers()[header::LOCATION].to_str().unwrap();
    assert!(
        !url.contains("never-forward")
            && !url.contains("refreshToken")
            && !url.contains("code=")
            && !url.contains("access_denied")
    );
    url.into()
}

struct Browser {
    client: Client,
    base: String,
    bearer: String,
}

impl Browser {
    async fn post(&self, path: &str, body: Value, cookie: &str) -> Response {
        let mut request = self
            .client
            .post(format!("{}{path}", self.base))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.to_string());
        if !self.bearer.is_empty() && !path.starts_with("/api/auth/") {
            request = request.bearer_auth(&self.bearer);
        }
        if !cookie.is_empty() {
            request = request.header(header::COOKIE, cookie);
        }
        request.send().await.unwrap()
    }

    async fn login_and_step_up(&mut self) -> Value {
        let login = json_body(
            self.post(
                "/api/auth/login",
                json!({"loginName":"alice","password":"fixture-password"}),
                "",
            )
            .await,
        )
        .await;
        self.bearer = login["token"].as_str().unwrap().into();
        json_body(
            self.post(
                "/api/security/step-up/verify",
                json!({"password":"fixture-password"}),
                "",
            )
            .await,
        )
        .await
    }

    async fn start(&self, path: &str, body: Value) -> (String, String) {
        let response = self.post(path, body, "").await;
        let tx = cookie(&response, TX, 300);
        let result = json_body(response).await;
        let url = result["authorizationUrl"].as_str().unwrap();
        assert!(!url.contains("secret") && !url.contains("verifier"));
        let redirect = self.client.get(url).send().await.unwrap();
        assert_eq!(redirect.status(), StatusCode::SEE_OTHER);
        let callback = redirect.headers()[header::LOCATION].to_str().unwrap();
        assert!(callback.starts_with(&format!("{}{CALLBACK}?", self.base)));
        (callback.into(), tx)
    }

    async fn callback(&self, url: &str, tx: &str) -> Response {
        let mut req = self.client.get(url);
        if !tx.is_empty() {
            req = req.header(header::COOKIE, tx);
        }
        let response = req.send().await.unwrap();
        assert_eq!(cookie(&response, TX, 0), format!("{TX}="));
        response
    }

    async fn flow(&self, path: &str, body: Value) -> Response {
        let (url, tx) = self.start(path, body).await;
        self.callback(&url, &tx).await
    }

    async fn complete(&self, ticket: &str, secret: &str, status: u16) -> Response {
        let response = self.post(COMPLETE, json!({"ticket":ticket}), secret).await;
        assert_eq!(cookie(&response, TICKET, 0), format!("{TICKET}="));
        assert_eq!(response.status(), status);
        response
    }

    async fn profile(&self, bearer: &str) -> Value {
        json_body(
            self.client
                .get(format!("{}/api/profile/credentials", self.base))
                .bearer_auth(bearer)
                .send()
                .await
                .unwrap(),
        )
        .await
    }
}

fn ticket(response: &Response) -> (String, String) {
    let url = Url::parse(&location(response)).unwrap();
    let query: Params = url.query_pairs().into_owned().collect();
    assert_eq!(query.len(), 1);
    (
        query["tailscaleOidcTicket"].clone(),
        cookie(response, TICKET, 60),
    )
}

struct Fixture {
    db: postgres_test_support::IsolatedPostgres,
    browser: Browser,
    idp: Arc<Idp>,
    tasks: tokio::task::JoinSet<()>,
}

impl Fixture {
    async fn cleanup(mut self) -> Result<(), Box<dyn std::error::Error>> {
        self.tasks.shutdown().await;
        self.db.cleanup().await
    }
}

async fn fixture(prefix: &str) -> Result<Fixture, Box<dyn std::error::Error>> {
    fixture_with_registration(prefix, true).await
}

async fn fixture_with_registration(
    prefix: &str,
    allow_registration: bool,
) -> Result<Fixture, Box<dyn std::error::Error>> {
    let db = postgres_test_support::isolated_postgres_database(prefix)
        .await?
        .ok_or("database required")?;
    sqlx::query(
        "INSERT INTO users(username,email,password_hash) VALUES('alice','alice@example.test',$1)",
    )
    .bind(bcrypt::hash("fixture-password", 4)?)
    .execute(&db.pool)
    .await?;
    let mut url = Url::parse(&std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?)?;
    url.set_path(&db.db_name);
    let server = TcpListener::bind("127.0.0.1:0").await?;
    let provider = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", server.local_addr()?);
    let issuer = format!("http://{}", provider.local_addr()?);
    let rng = SystemRandom::new();
    let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
    let idp = Arc::new(Idp {
        issuer: issuer.clone(),
        redirect: format!("{base}{CALLBACK}"),
        ed: Ed25519KeyPair::from_seed_unchecked(&[9; 32]).unwrap(),
        ec: EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, doc.as_ref(), &rng).unwrap(),
        requests: Mutex::default(),
        discovery: 0.into(),
        keys: 0.into(),
        mode: 0.into(),
        extra_claims: Mutex::new(json!({})),
    });
    let tsidp = Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/jwks.json", get(jwks))
        .route("/authorize", get(authorize))
        .route("/token", post(token))
        .with_state(idp.clone());
    let mut tasks = tokio::task::JoinSet::new();
    tasks.spawn(async move { axum::serve(provider, tsidp).await.unwrap() });
    let config = HttpShellConfig::default()
        .with_postgres_url(url.to_string())?
        .with_auth_jwt_secret("fixture-auth-secret")
        .with_public_base_url(&base)
        .with_tailscale_oidc_issuer_url(format!("{issuer}/"))
        .with_tailscale_oidc_client_id(CLIENT_ID)
        .with_tailscale_oidc_client_secret(SECRET)
        .with_tailscale_oidc_allowed_tailnet("blue")
        .with_auth_enable_user_registration(allow_registration);
    let app = build_router(HttpAppState::new(config)?);
    tasks.spawn(async move { axum::serve(server, app).await.unwrap() });
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .build()?;
    let browser = Browser {
        client,
        base,
        bearer: String::new(),
    };
    Ok(Fixture {
        db,
        browser,
        idp,
        tasks,
    })
}

#[tokio::test]
async fn generic_unlink_preserves_both_tailscale_bindings() -> Result<(), Box<dyn std::error::Error>>
{
    let mut fixture = fixture("ts_oidc_unlink").await?;
    let b = &mut fixture.browser;
    let step = b.login_and_step_up().await;
    let bound = b
        .flow(BIND, json!({"stepUpToken":step["stepUpToken"]}))
        .await;
    assert!(location(&bound).contains("tailscaleOidcBind=success"));
    let pool = &fixture.db.pool;
    let user: i64 = sqlx::query_scalar("SELECT id FROM users WHERE username = 'alice'")
        .fetch_one(pool)
        .await?;
    bill_analyser_db::auth_credentials::bind_tailscale_identity(pool, user, "proxy@example.test")
        .await?;
    for kind in ["tailscale", "tailscale_oidc"] {
        let response = b
            .post(
                "/api/profile/external-auths/unlink",
                json!({"externalAuthType":kind,"password":"fixture-password"}),
                "",
            )
            .await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{kind}");
    }
    let bindings: Vec<(String, String)> = sqlx::query_as(
        "SELECT external_auth_type, external_user_id FROM user_external_auths
         WHERE user_id = $1 ORDER BY external_auth_type",
    )
    .bind(user)
    .fetch_all(pool)
    .await?;
    assert_eq!(
        bindings,
        vec![
            ("tailscale".into(), "proxy@example.test".into()),
            (
                "tailscale_oidc".into(),
                format!("{}#subject-42", fixture.idp.issuer)
            ),
        ]
    );
    fixture.cleanup().await
}

#[tokio::test]
async fn bind_callback_rejects_expired_active_session() -> Result<(), Box<dyn std::error::Error>> {
    let mut fixture = fixture("ts_oidc_expiry").await?;
    let b = &mut fixture.browser;
    let step = b.login_and_step_up().await;
    let (url, tx) = b
        .start(BIND, json!({"stepUpToken":step["stepUpToken"]}))
        .await;
    let updated = sqlx::query(
        "UPDATE token_sessions SET expires_at = now() - interval '1 minute'
         WHERE is_active = TRUE AND token_hash =
           (SELECT state->>'session' FROM oidc_auth_transactions WHERE purpose = 'bind')",
    )
    .execute(&fixture.db.pool)
    .await?;
    assert_eq!(updated.rows_affected(), 1);
    assert!(location(&b.callback(&url, &tx).await).contains("tailscaleOidcBind=error"));
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM user_external_auths WHERE external_auth_type = 'tailscale_oidc'",
    )
    .fetch_one(&fixture.db.pool)
    .await?;
    assert_eq!(count, 0);
    fixture.cleanup().await
}

#[tokio::test]
async fn explicit_binding_cookie_bound_tickets_rotation_revocation_and_totp(
) -> Result<(), Box<dyn std::error::Error>> {
    let mut fixture = fixture("ts_oidc").await?;
    let b = &mut fixture.browser;
    let base = b.base.clone();
    let db = &fixture.db;
    let idp = &fixture.idp;
    let issuer = &idp.issuer;
    let methods = json_body(
        b.client
            .get(format!("{base}/api/auth/methods"))
            .send()
            .await?,
    )
    .await;
    assert_eq!(methods["tailscaleOidc"], true);
    for path in ["/api/runtime", "/api/health"] {
        assert!(!b
            .client
            .get(format!("{base}{path}"))
            .send()
            .await?
            .text()
            .await?
            .contains(SECRET));
    }
    let fail = format!("{base}/desktop.html?tailscaleOidcError=session_expired#/login");
    let provider_fail = format!("{base}/desktop.html?tailscaleOidcError=provider_error#/login");
    let mobile_fail = format!("{base}/mobile.html?tailscaleOidcError=provider_error");
    let pending = b.flow(LOGIN, json!({})).await;
    assert!(location(&pending).contains("tailscaleOidcLink="));
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT NOT EXISTS (SELECT 1 FROM user_external_auths)")
            .fetch_one(&db.pool)
            .await?
    );
    assert_eq!(b.post(BIND, json!({}), "").await.status(), 401);
    assert_eq!(b.post(UNBIND, json!({}), "").await.status(), 401);
    let step = b.login_and_step_up().await;
    assert_eq!(b.post(BIND, json!({}), "").await.status(), 401);
    assert_eq!(b.post(UNBIND, json!({}), "").await.status(), 401);
    let bind = json!({"stepUpToken":step["stepUpToken"]});
    let (url, tx) = b.start(BIND, bind.clone()).await;
    let cancelled = format!("{url}&error=access_denied");
    assert_eq!(
        location(&b.callback(&cancelled, &tx).await),
        format!("{base}/desktop.html?tailscaleOidcBind=error#/user/settings?tab=securitySetting")
    );
    assert_eq!(location(&b.callback(&url, &tx).await), fail);
    let bound = b.flow(BIND, bind.clone()).await;
    assert_eq!(
        location(&bound),
        format!("{base}/desktop.html?tailscaleOidcBind=success#/user/settings?tab=securitySetting")
    );
    let profile = b.profile(&b.bearer).await;
    assert_eq!(profile["tailscaleOidcIdentity"], "alice@example.test");
    assert_eq!(profile["tailscaleOidcAvailable"], true);
    assert_eq!(profile["tailscaleIdentity"], Value::Null);
    let (identity,metadata):(String,Value) = sqlx::query_as("SELECT external_user_id,metadata FROM user_external_auths WHERE external_auth_type='tailscale_oidc'").fetch_one(&db.pool).await?;
    assert_eq!(identity, format!("{issuer}#subject-42"));
    assert_eq!(
        metadata,
        json!({"issuer":issuer,"sub":"subject-42","email":"alice@example.test","email_verified":null,"username":null,"tailnet":"Blue"})
    );
    assert_eq!(b.post(BIND, bind.clone(), "").await.status(), 401);
    let (old_ticket, old_cookie) = ticket(&b.flow(LOGIN, json!({})).await);
    for expected in [true, false] {
        assert_eq!(
            json_body(b.post(UNBIND, bind.clone(), "").await).await,
            expected
        );
    }
    assert!(b.profile(&b.bearer).await["tailscaleOidcIdentity"].is_null());
    b.complete(&old_ticket, &old_cookie, 401).await;
    let mobile_bind = json!({"platform":"mobile","stepUpToken":step["stepUpToken"]});
    assert_eq!(
        location(&b.flow(BIND, mobile_bind).await),
        format!("{base}/mobile.html?tailscaleOidcBind=success#!/user/profile")
    );

    // Rotate the provider key without expiring discovery; a second unknown kid is throttled.
    idp.mode.store(1, SeqCst);
    let desktop = "d".repeat(43);
    let (url, tx) = b
        .start(
            LOGIN,
            json!({"desktopRequest":desktop,"platform":"desktop"}),
        )
        .await;
    assert_eq!(location(&b.callback(&url, "").await), fail);
    assert_eq!(
        location(&b.callback(&url, &format!("{TX}={}", "w".repeat(43))).await),
        fail
    );
    let redirect = b.callback(&url, &tx).await;
    let (t, secret) = ticket(&redirect);
    assert_eq!(
        location(&redirect),
        format!("{base}/desktop.html?tailscaleOidcTicket={t}#/login?desktopRequest={desktop}")
    );
    assert_eq!(location(&b.callback(&url, &tx).await), fail);
    assert_eq!(idp.keys.load(SeqCst), 2);
    idp.mode.store(2, SeqCst);
    assert_eq!(
        location(&b.flow(LOGIN, json!({"platform":"mobile"})).await),
        mobile_fail
    );
    assert_eq!(idp.keys.load(SeqCst), 2);
    idp.mode.store(3, SeqCst);
    assert_eq!(
        location(
            &b.flow(LOGIN, json!({"desktopRequest":"bad&next=other"}))
                .await
        ),
        provider_fail
    );
    idp.mode.store(1, SeqCst);
    let (cancel, tx) = b.start(LOGIN, json!({"desktopRequest":desktop})).await;
    assert_eq!(
        location(
            &b.callback(&format!("{cancel}&error=access_denied"), &tx)
                .await
        ),
        format!("{provider_fail}?desktopRequest={desktop}")
    );
    b.complete(&t, "", 401).await;
    b.complete(&t, &format!("{TICKET}={}", "w".repeat(43)), 401)
        .await;
    let session = json_body(b.complete(&t, &secret, 200).await).await;
    assert_eq!(session["need2FA"], false);
    assert!(session["refreshToken"].is_string());
    assert_eq!(
        b.profile(session["token"].as_str().unwrap()).await["tailscaleOidcIdentity"],
        "alice@example.test"
    );
    b.complete(&t, &secret, 401).await;

    for status in [
        json!({"is_active":false}),
        json!({"locked_until":"2099-01-01T00:00:00"}),
    ] {
        let (t, secret) = ticket(&b.flow(LOGIN, json!({})).await);
        sqlx::query("UPDATE users SET metadata=$1")
            .bind(status)
            .execute(&db.pool)
            .await?;
        b.complete(&t, &secret, 401).await;
        assert_eq!(
            location(&b.flow(LOGIN, json!({})).await),
            format!("{base}/desktop.html?tailscaleOidcError=account_unavailable#/login")
        );
        sqlx::query("UPDATE users SET metadata='{}'")
            .execute(&db.pool)
            .await?;
    }
    sqlx::query("UPDATE users SET metadata=$1")
        .bind(json!({"two_factor_enabled":true}))
        .execute(&db.pool)
        .await?;
    let redirect = b.flow(LOGIN, json!({"platform":"mobile"})).await;
    let (t, secret) = ticket(&redirect);
    assert_eq!(
        location(&redirect),
        format!("{base}/mobile.html?tailscaleOidcTicket={t}")
    );
    let pending = json_body(b.complete(&t, &secret, 200).await).await;
    assert_eq!(pending["need2FA"], true);
    assert!(pending.get("refreshToken").is_none());
    let payload: Value = serde_json::from_slice(
        &B64.decode(
            pending["token"]
                .as_str()
                .unwrap()
                .split('.')
                .nth(1)
                .unwrap(),
        )?,
    )?;
    assert_eq!(payload["type"], "pending_2fa");
    assert_eq!(idp.discovery.load(SeqCst), 1);
    fixture.cleanup().await
}

fn pending_link(response: &Response) -> (String, String) {
    let url = Url::parse(&location(response)).unwrap();
    let query: Params = url.query_pairs().into_owned().collect();
    assert_eq!(query.len(), 1);
    (
        query["tailscaleOidcLink"].clone(),
        cookie(response, TICKET, 300),
    )
}

async fn error_code(response: Response) -> String {
    assert_eq!(response.status(), 401);
    let body: Value = serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    assert_eq!(body["success"], false);
    body["error"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn email_link_requires_cookie_password_and_single_use_even_for_totp(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = fixture("ts_oidc_link").await?;
    let b = &fixture.browser;
    let pool = &fixture.db.pool;
    sqlx::query("UPDATE users SET email='ALICE@Example.TEST',display_name='Alice L.'")
        .execute(pool)
        .await?;
    let desktop = "x".repeat(43);
    for totp in [false, true] {
        sqlx::query("UPDATE users SET metadata=$1")
            .bind(json!({"two_factor_enabled":totp}))
            .execute(pool)
            .await?;
        let response = b.flow(LOGIN, json!({"desktopRequest":desktop})).await;
        let (t, secret) = pending_link(&response);
        assert_eq!(
            location(&response),
            format!(
                "{}/desktop.html?tailscaleOidcLink={t}#/login?desktopRequest={desktop}",
                b.base
            )
        );
        let data: Value = sqlx::query_scalar(
            "SELECT state FROM oidc_auth_transactions WHERE purpose='link' AND id=$1",
        )
        .bind(&t)
        .fetch_one(pool)
        .await?;
        assert!(data.get("desktop").is_none());
        assert_eq!(data["failed_attempts"], 0);
        let inspect = json!({"action":"inspect","ticket":t});
        let confirm = json!({"action":"confirm","ticket":t,"password":"fixture-password"});
        for action in ["inspect", "confirm", "cancel"] {
            assert_eq!(
                b.post(LINK, json!({"ticket":t,"action":action}), "")
                    .await
                    .status(),
                401
            );
            assert_eq!(
                b.post(
                    LINK,
                    json!({"ticket":t,"action":action}),
                    &format!("{TICKET}={}", "q".repeat(43))
                )
                .await
                .status(),
                401
            );
        }
        b.complete(&t, &secret, 401).await;
        for _ in 0..2 {
            let info = json_body(b.post(LINK, inspect.clone(), &secret).await).await;
            assert_eq!(
                info,
                json!({"email":"alice@example.test","identityLabel":"alice@example.test",
                "existingUsername":"alice","existingDisplayName":"Alice L.","requiresPassword":true})
            );
        }
        let retry = b
            .post(
                LINK,
                json!({"action":"confirm","ticket":t,"password":"wrong"}),
                &secret,
            )
            .await;
        assert!(!retry.headers().contains_key(header::SET_COOKIE));
        assert_eq!(error_code(retry).await, "invalid_password");
        let result = b.post(LINK, confirm.clone(), &secret).await;
        assert_eq!(cookie(&result, TICKET, 0), format!("{TICKET}="));
        let session = json_body(result).await;
        assert_eq!(session["need2FA"], totp);
        assert!(session["token"].is_string());
        assert_eq!(session["refreshToken"].is_string(), !totp);
        if !totp {
            assert_eq!(
                b.profile(session["token"].as_str().unwrap()).await["tailscaleOidcIdentity"],
                "alice@example.test"
            );
        }
        assert_eq!(
            error_code(b.post(LINK, confirm, &secret).await).await,
            "oidc_link_expired"
        );
        assert_eq!(
            sqlx::query(
                "DELETE FROM user_external_auths WHERE external_auth_type='tailscale_oidc'"
            )
            .execute(pool)
            .await?
            .rows_affected(),
            1
        );
    }
    fixture.cleanup().await
}

#[tokio::test]
async fn link_cancel_expiry_and_concurrent_fifth_failure_revoke_cookie(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = fixture("ts_oidc_limit").await?;
    let b = &fixture.browser;
    let pool = &fixture.db.pool;
    for action in ["cancel", "expire", "confirm"] {
        let response = b.flow(LOGIN, json!({"platform":"mobile"})).await;
        let (t, secret) = pending_link(&response);
        assert_eq!(
            location(&response),
            format!("{}/mobile.html?tailscaleOidcLink={t}", b.base)
        );
        let body = json!({"action":action,"ticket":t});
        if action == "cancel" {
            let result = b.post(LINK, body, &secret).await;
            assert_eq!(cookie(&result, TICKET, 0), format!("{TICKET}="));
            assert_eq!(json_body(result).await, json!({"cancelled":true}));
        } else if action == "expire" {
            sqlx::query("UPDATE oidc_auth_transactions SET expires_at=now() WHERE id=$1")
                .bind(&t)
                .execute(pool)
                .await?;
            let expired = b
                .post(LINK, json!({"action":"cancel","ticket":t}), &secret)
                .await;
            assert_eq!(cookie(&expired, TICKET, 0), format!("{TICKET}="));
            assert_eq!(error_code(expired).await, "oidc_link_expired");
        } else {
            let (a, bad, c, d) = tokio::join!(
                b.post(LINK, body.clone(), &secret),
                b.post(LINK, body.clone(), &secret),
                b.post(LINK, body.clone(), &secret),
                b.post(LINK, body.clone(), &secret)
            );
            for retry in [a, bad, c, d] {
                assert_eq!(error_code(retry).await, "invalid_password");
            }
            let last = b.post(LINK, body, &secret).await;
            assert_eq!(cookie(&last, TICKET, 0), format!("{TICKET}="));
            assert_eq!(error_code(last).await, "oidc_link_expired");
        }
        assert_eq!(
            b.post(LINK, json!({"action":"inspect","ticket":t}), &secret)
                .await
                .status(),
            401
        );
        assert_eq!(
            b.post(
                LINK,
                json!({"action":"confirm","ticket":t,"password":"fixture-password"}),
                &secret
            )
            .await
            .status(),
            401
        );
    }
    fixture.cleanup().await
}

#[tokio::test]
async fn callback_classifies_failures_and_confirmation_rechecks_account(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = fixture("ts_oidc_guard").await?;
    let b = &fixture.browser;
    let pool = &fixture.db.pool;
    let desktop = "z".repeat(43);
    let expected = |code: &str| {
        format!(
            "{}/desktop.html?tailscaleOidcError={code}#/login?desktopRequest={desktop}",
            b.base
        )
    };
    let params = json!({"desktopRequest":desktop});
    for metadata in [
        json!({"is_active":false}),
        json!({"locked_until":"2099-01-01T00:00:00"}),
    ] {
        sqlx::query("UPDATE users SET metadata='{}'")
            .execute(pool)
            .await?;
        let (t, secret) = pending_link(&b.flow(LOGIN, json!({})).await);
        let confirm = json!({"action":"confirm","ticket":t,"password":"fixture-password"});
        sqlx::query("UPDATE users SET metadata=$1")
            .bind(metadata)
            .execute(pool)
            .await?;
        assert_eq!(
            location(&b.flow(LOGIN, params.clone()).await),
            expected("account_unavailable")
        );
        assert_link_expired(b.post(LINK, confirm, &secret).await, &fixture, &t).await;
    }
    sqlx::query("UPDATE users SET metadata='{}'")
        .execute(pool)
        .await?;
    let (t, secret) = pending_link(&b.flow(LOGIN, json!({})).await);
    let confirm = json!({"action":"confirm","ticket":t,"password":"fixture-password"});
    sqlx::query("UPDATE users SET metadata='{}',email='new@example.test'")
        .execute(pool)
        .await?;
    assert_link_expired(b.post(LINK, confirm, &secret).await, &fixture, &t).await;
    sqlx::query("UPDATE users SET email='alice@example.test',password_hash=NULL")
        .execute(pool)
        .await?;
    let (nopass, c) = pending_link(&b.flow(LOGIN, json!({})).await);
    assert_eq!(
        json_body(
            b.post(LINK, json!({"ticket":nopass,"action":"inspect"}), &c)
                .await
        )
        .await["requiresPassword"],
        false
    );
    let confirm = json!({"action":"confirm","ticket":nopass,"password":"fixture-password"});
    let blocked = b.post(LINK, confirm.clone(), &c).await;
    assert_eq!(blocked.status(), 400);
    assert!(blocked.text().await?.contains("原登录方式"));
    // Password cleared between inspect (requiresPassword=true) and confirm must also return 400 password_unavailable.
    sqlx::query("UPDATE users SET password_hash=$1 WHERE username='alice'")
        .bind(bcrypt::hash("fixture-password", 4)?)
        .execute(pool)
        .await?;
    let (cleared_ticket, cleared_cookie) = pending_link(&b.flow(LOGIN, json!({})).await);
    assert_eq!(
        json_body(
            b.post(
                LINK,
                json!({"ticket":cleared_ticket,"action":"inspect"}),
                &cleared_cookie
            )
            .await
        )
        .await["requiresPassword"],
        true
    );
    sqlx::query("UPDATE users SET password_hash=NULL WHERE username='alice'")
        .execute(pool)
        .await?;
    let cleared_res = b
        .post(
            LINK,
            json!({"action":"confirm","ticket":cleared_ticket,"password":"fixture-password"}),
            &cleared_cookie,
        )
        .await;
    assert_eq!(cleared_res.status(), 400);
    assert_eq!(cookie(&cleared_res, TICKET, 0), format!("{TICKET}="));
    let cleared_body: Value = serde_json::from_slice(&cleared_res.bytes().await?).unwrap();
    assert_eq!(cleared_body["success"], false);
    assert_eq!(cleared_body["error"], "password_unavailable");
    let cleared_exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM oidc_auth_transactions WHERE id=$1)")
            .bind(&cleared_ticket)
            .fetch_one(pool)
            .await?;
    assert!(!cleared_exists);
    sqlx::query("INSERT INTO users(username,email) VALUES ('alice2','ALICE@example.test')")
        .execute(pool)
        .await?;
    assert_eq!(
        location(&b.flow(LOGIN, params.clone()).await),
        expected("email_conflict")
    );
    sqlx::query("DELETE FROM users WHERE username='alice2'")
        .execute(pool)
        .await?;
    let id: i64 = sqlx::query_scalar("SELECT id FROM users")
        .fetch_one(pool)
        .await?;
    bill_analyser_db::auth_credentials::bind_tailscale_oidc_identity(
        pool,
        id,
        "other",
        "label",
        &json!({}),
    )
    .await?;
    assert_eq!(
        location(&b.flow(LOGIN, params.clone()).await),
        expected("already_bound")
    );
    assert_link_expired(b.post(LINK, confirm, &c).await, &fixture, &nopass).await;
    fixture.idp.mode.store(4, SeqCst);
    assert_eq!(
        location(&b.flow(LOGIN, params.clone()).await),
        expected("provider_error")
    );
    assert!(
        location(&b.callback(&format!("{}{CALLBACK}", b.base), "").await)
            .contains("tailscaleOidcError=session_expired")
    );
    fixture.idp.mode.store(0, SeqCst);
    let (url, tx) = b.start(LOGIN, params).await;
    sqlx::query("UPDATE oidc_auth_transactions SET state='{}' WHERE purpose='login'")
        .execute(pool)
        .await?;
    assert!(location(&b.callback(&url, &tx).await).contains("tailscaleOidcError=failed"));
    fixture.cleanup().await
}

#[tokio::test]
async fn auto_registration_seeds_defaults_and_rolls_back_concurrent_loser(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = fixture("ts_oidc_new").await?;
    let b = &fixture.browser;
    let pool = &fixture.db.pool;
    *fixture.idp.extra_claims.lock().unwrap() =
        json!({"email":"new@example.test", "preferred_username":"alice", "name":" Alice Doe "});
    let (a, c) = tokio::join!(b.flow(LOGIN, json!({})), b.flow(LOGIN, json!({})));
    for response in [a, c] {
        let (t, secret) = ticket(&response);
        let session = json_body(b.complete(&t, &secret, 200).await).await;
        assert_eq!(session["need2FA"], false);
        assert!(session["refreshToken"].is_string());
    }
    let (id,username,display,password,metadata):(i64,String,String,String,Value) = sqlx::query_as("SELECT id,username,display_name,COALESCE(password_hash,''),metadata FROM users WHERE email='new@example.test'").fetch_one(pool).await?;
    assert_ne!(username, "alice");
    assert!(username
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_'));
    assert_eq!(display, "Alice Doe");
    assert!(password.is_empty());
    assert_eq!(metadata["email_verified"], false);
    assert_eq!(metadata["language"], "zh_Hans");
    assert_eq!(metadata["default_currency"], "CNY");
    assert_eq!(metadata["first_day_of_week"], 1);
    assert!(metadata["default_account_id"].is_number());
    for (table, min) in [
        ("accounts", 3),
        ("categories", 31),
        ("account_rules", 9),
        ("category_rules", 31),
    ] {
        let count: i64 =
            sqlx::query_scalar(&format!("SELECT count(*) FROM {table} WHERE user_id=$1"))
                .bind(id)
                .fetch_one(pool)
                .await?;
        assert!(count >= min, "{table}: {count}");
    }
    for action in ["register_success", "tailscale_oidc_bound"] {
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM business_audit_events WHERE user_id=$1 AND action=$2",
        )
        .bind(id)
        .bind(action)
        .fetch_one(pool)
        .await?;
        assert_eq!(count, 1);
    }
    *fixture.idp.extra_claims.lock().unwrap() = json!({"sub":"mail-less", "email":null});
    let (t, secret) = ticket(&b.flow(LOGIN, json!({"platform":"mobile"})).await);
    b.complete(&t, &secret, 200).await;
    let canonical = format!("{}#mail-less", fixture.idp.issuer);
    let winner = bill_analyser_db::auth_credentials::tailscale_oidc_identity_user(pool, &canonical)
        .await?
        .unwrap();
    let verified: bool =
        sqlx::query_scalar("SELECT (metadata->>'email_verified')::boolean FROM users WHERE id=$1")
            .bind(winner)
            .fetch_one(pool)
            .await?;
    assert!(!verified);
    // Force the unique-index conflict even if the web requests were scheduled sequentially.
    use bill_analyser_db::auth_postgres::{OidcProvisionDraft, OidcProvisionResult};
    let collision = bill_analyser_db::create_and_bind_tailscale_oidc_user(
        pool,
        OidcProvisionDraft {
            identity: &canonical,
            label: "same",
            metadata: &json!({}),
            email: None,
            email_verified: None,
            username: Some("unused"),
            display_name: None,
        },
    )
    .await?;
    assert_eq!(collision, OidcProvisionResult::Bound(winner));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM users")
            .fetch_one(pool)
            .await?,
        3
    );
    fixture.cleanup().await
}

async fn assert_link_expired(response: Response, fixture: &Fixture, ticket: &str) {
    assert_eq!(cookie(&response, TICKET, 0), format!("{TICKET}="));
    assert_eq!(error_code(response).await, "oidc_link_expired");
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM oidc_auth_transactions WHERE id=$1)")
            .bind(ticket)
            .fetch_one(&fixture.db.pool)
            .await
            .unwrap();
    assert!(!exists);
}

async fn assert_password_lock(fixture: &Fixture) {
    let pool = &fixture.db.pool;
    let metadata: Value = sqlx::query_scalar("SELECT metadata FROM users WHERE username='alice'")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(metadata["failed_login_attempts"], 5);
    assert!(!metadata["locked_until"].as_str().unwrap().is_empty());
    let failures: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM business_audit_events WHERE action='login_failed' AND actor='alice'
         AND metadata->>'success'='false' AND metadata->>'error_message'='Invalid password'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(failures, 5);
    assert!(location(&fixture.browser.flow(LOGIN, json!({})).await)
        .contains("tailscaleOidcError=account_unavailable"));
}

#[tokio::test]
async fn failed_link_passwords_lock_the_account_across_tickets(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = fixture("ts_oidc_lock").await?;
    let b = &fixture.browser;
    let (stale, cookie) = pending_link(&b.flow(LOGIN, json!({})).await);
    for password in ["wrong", "", "bad", "invalid", "retry"] {
        let (t, secret) = pending_link(&b.flow(LOGIN, json!({})).await);
        let response = b
            .post(
                LINK,
                json!({"action":"confirm","ticket":t,"password":password}),
                &secret,
            )
            .await;
        assert_eq!(error_code(response).await, "invalid_password");
    }
    assert_password_lock(&fixture).await;
    let response = b
        .post(
            LINK,
            json!({"action":"confirm","ticket":stale,"password":"fixture-password"}),
            &cookie,
        )
        .await;
    assert_link_expired(response, &fixture, &stale).await;
    fixture.cleanup().await
}

#[tokio::test]
async fn parallel_wrong_passwords_spend_at_most_five_attempts(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = fixture("ts_oidc_attempts").await?;
    let b = &fixture.browser;
    let (t, secret) = pending_link(&b.flow(LOGIN, json!({})).await);
    let attempt = || {
        b.post(
            LINK,
            json!({"action":"confirm","ticket":t,"password":"not-the-password"}),
            &secret,
        )
    };
    let (a, b, c, d, e, f, g, h) = tokio::join!(
        attempt(),
        attempt(),
        attempt(),
        attempt(),
        attempt(),
        attempt(),
        attempt(),
        attempt()
    );
    let mut retries = 0;
    for response in [a, b, c, d, e, f, g, h] {
        if response.headers().contains_key(header::SET_COOKIE) {
            assert_link_expired(response, &fixture, &t).await;
        } else {
            assert_eq!(error_code(response).await, "invalid_password");
            retries += 1;
        }
    }
    assert_eq!(retries, 4);
    assert_password_lock(&fixture).await;
    fixture.cleanup().await
}

#[tokio::test]
async fn concurrent_confirmation_of_one_identity_for_two_users_consumes_both_links(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = fixture("ts_oidc_conflict").await?;
    let pool = &fixture.db.pool;
    let b = &fixture.browser;
    sqlx::query("INSERT INTO users(username,email,password_hash) SELECT 'bob','bob@example.test',password_hash FROM users WHERE username='alice'")
        .execute(pool).await?;
    let (first, one) = pending_link(&b.flow(LOGIN, json!({})).await);
    *fixture.idp.extra_claims.lock().unwrap() = json!({"email":"bob@example.test"});
    let (second, two) = pending_link(&b.flow(LOGIN, json!({})).await);
    let confirm =
        |ticket: &str| json!({"action":"confirm","ticket":ticket,"password":"fixture-password"});
    let (a, c) = tokio::join!(
        b.post(LINK, confirm(&first), &one),
        b.post(LINK, confirm(&second), &two)
    );
    let (winner, loser, ticket) = if a.status().is_success() {
        (a, c, second)
    } else {
        (c, a, first)
    };
    assert!(json_body(winner).await["token"].is_string());
    assert_link_expired(loser, &fixture, &ticket).await;
    let bindings: i64 = sqlx::query_scalar("SELECT count(*) FROM user_external_auths")
        .fetch_one(pool)
        .await?;
    assert_eq!(bindings, 1);
    fixture.cleanup().await
}

#[tokio::test]
async fn logout_clears_both_browser_secrets() -> Result<(), Box<dyn std::error::Error>> {
    let mut fixture = fixture("ts_oidc_logout").await?;
    let b = &mut fixture.browser;
    b.login_and_step_up().await;
    let response = b
        .client
        .post(format!("{}/api/auth/logout", b.base))
        .bearer_auth(&b.bearer)
        .send()
        .await?;
    assert_eq!(response.status(), 200);
    for name in [TX, TICKET] {
        assert_eq!(cookie(&response, name, 0), format!("{name}="));
    }
    fixture.cleanup().await
}

async fn wait_for_email_writers(pool: &bill_analyser_db::PostgresPool, expected: i64) {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_locks WHERE database=(SELECT oid FROM pg_database WHERE datname=current_database())
                 AND locktype='advisory' AND NOT granted",
            ).fetch_one(pool).await.unwrap();
            if waiting >= expected { break; }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }).await.expect("email writers reached the same lock");
}

#[tokio::test]
async fn register_and_profile_recheck_email_after_concurrent_oidc_registration(
) -> Result<(), Box<dyn std::error::Error>> {
    let mut fixture = fixture("ts_oidc_writers").await?;
    fixture.browser.login_and_step_up().await;
    let b = &fixture.browser;
    let pool = &fixture.db.pool;
    *fixture.idp.extra_claims.lock().unwrap() = json!({"email":"race@example.test"});
    let mut gate = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('race@example.test', 47810252))")
        .execute(&mut *gate)
        .await?;
    // Queue OIDC first, then release all three writers after both preflight checks passed.
    let competing_writes =
        async {
            wait_for_email_writers(pool, 1).await;
            let register = b.post("/api/auth/register", json!({
            "username":"other", "email":"RACE@example.test", "password":"Example-Password!25"
        }), "");
            let update = b
                .client
                .put(format!("{}/api/profile", b.base))
                .bearer_auth(&b.bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(json!({"email":"race@EXAMPLE.test"}).to_string())
                .send();
            let unlock = async {
                wait_for_email_writers(pool, 3).await;
                gate.commit().await.unwrap();
            };
            tokio::join!(register, update, unlock)
        };
    let (winner, (registration, profile, ())) =
        tokio::join!(b.flow(LOGIN, json!({})), competing_writes);
    ticket(&winner);
    assert_eq!(registration.status(), 409);
    assert_eq!(profile?.status(), 409);
    let users: i64 =
        sqlx::query_scalar("SELECT count(*) FROM users WHERE LOWER(email)='race@example.test'")
            .fetch_one(pool)
            .await?;
    assert_eq!(users, 1);
    fixture.cleanup().await
}

#[tokio::test]
async fn concurrent_distinct_subjects_with_one_email_redirect_the_loser_to_link(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = fixture("ts_oidc_race").await?;
    let b = &fixture.browser;
    let pool = &fixture.db.pool;
    *fixture.idp.extra_claims.lock().unwrap() =
        json!({"email":"race@example.test","sub":"use-request-state"});
    // Hold the shared email lock until both callbacks have missed their initial email lookup.
    let mut gate = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('race@example.test', 47810252))")
        .execute(&mut *gate)
        .await?;
    let unlock = async {
        wait_for_email_writers(pool, 2).await;
        gate.commit().await.unwrap();
    };
    let (a, c, ()) = tokio::join!(b.flow(LOGIN, json!({})), b.flow(LOGIN, json!({})), unlock);
    let (winner, loser) = if location(&a).contains("tailscaleOidcTicket=") {
        (a, c)
    } else {
        (c, a)
    };
    let (t, secret) = ticket(&winner);
    b.complete(&t, &secret, 200).await;
    let (t, secret) = pending_link(&loser);
    let info = json_body(
        b.post(LINK, json!({"action":"inspect","ticket":t}), &secret)
            .await,
    )
    .await;
    assert_eq!(info["email"], "race@example.test");
    assert_eq!(info["requiresPassword"], false);
    let users: i64 =
        sqlx::query_scalar("SELECT count(*) FROM users WHERE LOWER(email)='race@example.test'")
            .fetch_one(pool)
            .await?;
    assert_eq!(users, 1);
    fixture.cleanup().await
}

#[tokio::test]
async fn registration_respects_explicit_email_verification_claims(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = fixture("ts_oidc_verified").await?;
    for verified in [false, true] {
        let email = format!("verified-{verified}@example.test");
        *fixture.idp.extra_claims.lock().unwrap() =
            json!({"sub":format!("subject-{verified}"),"email":email,"email_verified":verified});
        let (t, secret) = ticket(&fixture.browser.flow(LOGIN, json!({})).await);
        fixture.browser.complete(&t, &secret, 200).await;
        let row: (bool, bool) = sqlx::query_as(
            "SELECT (u.metadata->>'email_verified')::boolean, (e.metadata->>'email_verified')::boolean
             FROM users u JOIN user_external_auths e ON e.user_id=u.id WHERE u.email=$1",
        ).bind(email).fetch_one(&fixture.db.pool).await?;
        assert_eq!(row, (verified, verified));
    }
    fixture.cleanup().await
}

#[tokio::test]
async fn disabled_registration_blocks_auto_create_but_allows_bound_and_same_email_link(
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture = fixture_with_registration("ts_oidc_noreg", false).await?;
    let b = &fixture.browser;
    let pool = &fixture.db.pool;
    *fixture.idp.extra_claims.lock().unwrap() =
        json!({"sub":"brand-new-sub","email":"stranger@example.test"});
    assert!(location(&b.flow(LOGIN, json!({})).await)
        .contains("tailscaleOidcError=registration_disabled"));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM users")
            .fetch_one(pool)
            .await?,
        1
    );
    // Existing same-email account can still link via password confirmation and subsequently sign in.
    *fixture.idp.extra_claims.lock().unwrap() =
        json!({"sub":"alice-sub","email":"alice@example.test"});
    let (link_ticket, link_cookie) = pending_link(&b.flow(LOGIN, json!({})).await);
    let linked = json_body(
        b.post(
            LINK,
            json!({"action":"confirm","ticket":link_ticket,"password":"fixture-password"}),
            &link_cookie,
        )
        .await,
    )
    .await;
    assert!(linked["token"].is_string());
    let (direct_ticket, direct_cookie) = ticket(&b.flow(LOGIN, json!({})).await);
    let direct = json_body(b.complete(&direct_ticket, &direct_cookie, 200).await).await;
    assert!(direct["token"].is_string());
    fixture.cleanup().await
}
