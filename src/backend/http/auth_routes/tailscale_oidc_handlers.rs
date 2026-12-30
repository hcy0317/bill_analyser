use super::{
    tailscale_oidc_verify::{Identity, Provider},
    *,
};
use axum::{
    extract::rejection::{BytesRejection, QueryRejection},
    response::Redirect,
};
use bill_analyser_db::{
    auth_credentials::OidcTransactionDraft, get_postgres_authoritative_access_session_id,
    PostgresPool,
};
use serde::{Deserialize, Serialize};

const TX_COOKIE: &str = "bill_ts_oidc_tx";
const TICKET_COOKIE: &str = "bill_ts_oidc_ticket";

fn cookie_hash(headers: &HeaderMap, name: &str) -> Option<String> {
    let mut values = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .flat_map(|line| line.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .filter_map(|(key, value)| (key == name).then_some(value));
    let value = values.next()?;
    (desktop_id(value) && values.next().is_none()).then(|| sha256_hex(value))
}

fn cookie(response: &mut Response, base: &str, name: &str, value: &str, ttl: u32) {
    let secure = if base.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    let header = format!("{name}={value}; HttpOnly; SameSite=Lax; Path=/api/auth/tailscale/oidc; Max-Age={ttl}{secure}");
    let headers = response.headers_mut();
    headers.append(
        header::SET_COOKIE,
        HeaderValue::from_str(&header).expect("base64url cookie"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
}

#[derive(Serialize, Deserialize)]
struct Flow {
    nonce: String,
    verifier: String,
    source_hash: String,
    session: Option<String>,
    mobile: bool,
    desktop_request: Option<String>,
}

pub(super) async fn login_start(
    State(state): State<HttpAppState>,
    peer: Option<ConnectInfo<SocketAddr>>,
    body: Bytes,
) -> Response {
    start(&state, &HeaderMap::new(), peer, &body, false)
        .await
        .unwrap_or_else(|e| *e)
}

pub(super) async fn bind_start(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    peer: Option<ConnectInfo<SocketAddr>>,
    body: Bytes,
) -> Response {
    start(&state, &headers, peer, &body, true)
        .await
        .unwrap_or_else(|e| *e)
}

async fn start(
    state: &HttpAppState,
    headers: &HeaderMap,
    peer: Option<ConnectInfo<SocketAddr>>,
    body: &[u8],
    bind: bool,
) -> RouteResult<Response> {
    let provider = Provider::configured(&state.config).ok_or_else(credential_error)?;
    let body: Map<String, Value> = serde_json::from_slice(body).map_err(|_| credential_error())?;
    let mobile = match body.get("platform").map(Value::as_str) {
        None | Some(Some("desktop")) => false,
        Some(Some("mobile")) => true,
        _ => return Err(credential_error()),
    };
    let (runtime, user_id, session) = if bind {
        let (runtime, user, session) = credential_current_user(state, headers).await?;
        require_credential_step_up(state, user.profile.id, &body)?;
        let id = credential_user_id(user.profile.id)?;
        if auth_credentials::read_tailscale_oidc_identity(runtime.pool(), id)
            .await
            .map_err(credential_db_error)?
            .is_some()
        {
            return Err(credential_error());
        }
        (runtime, Some(id), Some(session))
    } else {
        (open_postgres_runtime(state)?, None, None)
    };
    let id = new_credential_challenge_id()?;
    let browser = new_credential_challenge_id()?;
    let flow = Flow {
        nonce: new_credential_challenge_id()?,
        verifier: new_credential_challenge_id()?,
        session,
        source_hash: sha256_hex(
            &peer
                .map(|ConnectInfo(p)| p.ip().to_string())
                .unwrap_or_else(|| "proxy".into()),
        ),
        mobile,
        desktop_request: body
            .get("desktopRequest")
            .and_then(Value::as_str)
            .filter(|v| desktop_id(v))
            .map(str::to_owned),
    };
    let url = provider
        .authorization_url(state, &id, &flow.nonce, &flow.verifier)
        .await
        .map_err(|_| credential_error())?;
    auth_credentials::store_oidc_transaction(
        runtime.pool(),
        &OidcTransactionDraft {
            id: &id,
            purpose: if bind { "bind" } else { "login" },
            user_id,
            session_hash: &sha256_hex(&browser),
            source_hash: &flow.source_hash,
            state: json!(flow),
            ttl_secs: 300,
        },
    )
    .await
    .map_err(|e| match e {
        DbError::InvalidOperation(_) => Box::new(auth_rest_error_response(AuthRestError::new(
            429,
            "Too Many Requests",
            "Too many pending authorizations",
        ))),
        _ => credential_db_error(e),
    })?;
    let mut response = success_result(StatusCode::OK, json!({"authorizationUrl":url}));
    cookie(&mut response, &provider.base, TX_COOKIE, &browser, 300);
    Ok(response)
}

pub(super) async fn unbind(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    credential_result(
        async {
            let (runtime, user, _) = credential_current_user(&state, &headers).await?;
            require_credential_step_up(&state, user.profile.id, &request_body_object(&body))?;
            let removed = auth_credentials::unbind_tailscale_oidc_identity(
                runtime.pool(),
                credential_user_id(user.profile.id)?,
            )
            .await
            .map_err(credential_db_error)?;
            Ok(json!(removed))
        }
        .await,
    )
}

#[derive(Deserialize)]
pub(super) struct Callback {
    state: String,
    code: Option<String>,
    error: Option<String>,
}

#[derive(Clone, Copy)]
struct Failure {
    stage: &'static str,
    reason: &'static str,
    code: &'static str,
}

impl Failure {
    fn new(stage: &'static str, reason: &'static str, code: &'static str) -> Self {
        Self {
            stage,
            reason,
            code,
        }
    }
    fn db(stage: &'static str) -> Self {
        Self::new(stage, "database", "failed")
    }
    fn redirect(self, base: &str, flow: Option<&Flow>, bind: bool) -> Response {
        tracing::warn!(
            domain = "auth",
            operation = "tailscale_oidc",
            stage = self.stage,
            reason = self.reason,
            "OIDC callback rejected"
        );
        if bind {
            return bind_redirect(base, flow.is_some_and(|f| f.mobile), false);
        }
        login_redirect(base, flow, &format!("tailscaleOidcError={}", self.code))
    }
}

pub(super) async fn callback(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    query: Result<Query<Callback>, QueryRejection>,
) -> Response {
    let provider = Provider::configured(&state.config);
    let base = provider.as_ref().map_or("", |p| &p.base);
    let mut response = match (provider.as_ref(), query) {
        (Some(p), Ok(Query(query))) => finish_callback(&state, p, &headers, query).await,
        (None, _) => Err(Failure::new("configuration", "unavailable", "failed")),
        _ => Err(Failure::new("query", "malformed", "session_expired")),
    }
    .unwrap_or_else(|e| e.redirect(base, None, false));
    cookie(&mut response, base, TX_COOKIE, "", 0);
    response
}

fn login_redirect(base: &str, flow: Option<&Flow>, result: &str) -> Response {
    let location = if flow.is_some_and(|f| f.mobile) {
        format!("{base}/mobile.html?{result}")
    } else {
        let request = flow
            .and_then(|f| f.desktop_request.as_deref())
            .filter(|v| desktop_id(v))
            .map(|v| format!("?desktopRequest={v}"))
            .unwrap_or_default();
        format!("{base}/desktop.html?{result}#/login{request}")
    };
    Redirect::to(&location).into_response()
}

fn bind_redirect(base: &str, mobile: bool, success: bool) -> Response {
    let result = if success { "success" } else { "error" };
    let location = if mobile {
        format!("{base}/mobile.html?tailscaleOidcBind={result}#!/user/profile")
    } else {
        format!("{base}/desktop.html?tailscaleOidcBind={result}#/user/settings?tab=securitySetting")
    };
    Redirect::to(&location).into_response()
}

fn available(user: &AuthLoginUserRow) -> bool {
    user.is_active && !login_lock_is_active(&user.locked_until)
}

async fn active_user(pool: &PostgresPool, id: i64) -> Result<AuthLoginUserRow, Failure> {
    let unavailable = Failure::new("account", "inactive_or_locked", "account_unavailable");
    let user_id = UserId::new(id.try_into().map_err(|_| unavailable)?).map_err(|_| unavailable)?;
    get_postgres_login_user_by_id(pool, user_id)
        .await
        .map_err(|_| Failure::db("account"))?
        .filter(available)
        .ok_or(unavailable)
}

async fn finish_callback(
    state: &HttpAppState,
    p: &Provider<'_>,
    headers: &HeaderMap,
    query: Callback,
) -> Result<Response, Failure> {
    let hash = cookie_hash(headers, TX_COOKIE).ok_or(Failure::new(
        "session",
        "browser_mismatch",
        "session_expired",
    ))?;
    let runtime = open_postgres_runtime(state).map_err(|_| Failure::db("runtime"))?;
    let pool = runtime.pool();
    let (purpose, user_id, stored) =
        auth_credentials::consume_oidc_transaction(pool, &query.state, &["login", "bind"], &hash)
            .await
            .map_err(|_| Failure::db("session"))?
            .ok_or(Failure::new(
                "session",
                "expired_or_invalid",
                "session_expired",
            ))?;
    let flow: Flow = serde_json::from_value(stored)
        .map_err(|_| Failure::new("session", "invalid_flow", "failed"))?;
    let bind = purpose == "bind";
    let result = async {
        let code = query
            .code
            .as_deref()
            .filter(|s| !s.is_empty() && query.error.is_none())
            .ok_or(Failure::new(
                "authorization",
                "denied_or_missing",
                "provider_error",
            ))?;
        let identity = p
            .exchange(state, code, &flow.nonce, &flow.verifier)
            .await
            .map_err(|_| Failure::new("exchange", "verification_failed", "provider_error"))?;
        if bind {
            let expired = Failure::new("bind", "session_unavailable", "session_expired");
            let id = user_id.ok_or(expired)?;
            let user = active_user(pool, id).await?;
            get_postgres_authoritative_access_session_id(
                pool,
                flow.session.as_deref().ok_or(expired)?,
                user.profile.id,
            )
            .await
            .map_err(|_| Failure::db("bind_session"))?
            .ok_or(expired)?;
            auth_credentials::bind_tailscale_oidc_identity(
                pool,
                id,
                &identity.canonical_id,
                &identity.label,
                &identity.metadata,
            )
            .await
            .map_err(|_| Failure::db("bind"))?;
            return Ok(bind_redirect(&p.base, flow.mobile, true));
        }
        let (id, link) =
            resolve_login(pool, &identity, state.config.auth_enable_user_registration).await?;
        let (purpose, param, ttl, data) = match link {
            Some(data) => ("link", "tailscaleOidcLink", 300, data),
            None => {
                active_user(pool, id).await?;
                (
                    "ticket",
                    "tailscaleOidcTicket",
                    60,
                    json!({"key":identity.canonical_id}),
                )
            }
        };
        let random = || {
            new_credential_challenge_id()
                .map_err(|_| Failure::new("ticket", "randomness", "failed"))
        };
        let ticket = random()?;
        let browser = random()?;
        auth_credentials::store_oidc_transaction(
            pool,
            &OidcTransactionDraft {
                id: &ticket,
                purpose,
                user_id: Some(id),
                session_hash: &sha256_hex(&browser),
                source_hash: &flow.source_hash,
                state: data,
                ttl_secs: ttl,
            },
        )
        .await
        .map_err(|_| Failure::db("store_ticket"))?;
        let mut response = login_redirect(&p.base, Some(&flow), &format!("{param}={ticket}"));
        cookie(&mut response, &p.base, TICKET_COOKIE, &browser, ttl as u32);
        Ok(response)
    }
    .await;
    Ok(result.unwrap_or_else(|e: Failure| e.redirect(&p.base, Some(&flow), bind)))
}

async fn resolve_login(
    pool: &PostgresPool,
    identity: &Identity,
    allow_registration: bool,
) -> Result<(i64, Option<Value>), Failure> {
    let key = &identity.canonical_id;
    let bound_user = || async {
        auth_credentials::tailscale_oidc_identity_user(pool, key)
            .await
            .map_err(|_| Failure::db("identity_lookup"))
    };
    if let Some(id) = bound_user().await? {
        return Ok((id, None));
    }
    if let Some(email) = identity.email.as_deref() {
        let users = bill_analyser_db::find_postgres_login_users_by_email_ci(pool, email)
            .await
            .map_err(|_| Failure::db("email_lookup"))?;
        if users.len() > 1 {
            return Err(Failure::new(
                "email_lookup",
                "multiple_matches",
                "email_conflict",
            ));
        }
        if let Some(user) = users.first() {
            if !available(user) {
                return Err(Failure::new(
                    "account",
                    "inactive_or_locked",
                    "account_unavailable",
                ));
            }
            let id = credential_user_id(user.profile.id)
                .map_err(|_| Failure::new("account", "invalid_id", "failed"))?;
            if auth_credentials::read_tailscale_oidc_identity(pool, id)
                .await
                .map_err(|_| Failure::db("existing_binding"))?
                .is_some()
            {
                // Another callback may have completed the same registration between the two reads.
                if let Some(winner) = bound_user().await? {
                    return Ok((winner, None));
                }
                return Err(Failure::new(
                    "existing_binding",
                    "different_identity",
                    "already_bound",
                ));
            }
            return Ok((id, Some(link_state(identity, user))));
        }
    }
    if !allow_registration {
        return Err(Failure::new(
            "registration",
            "registration_disabled",
            "registration_disabled",
        ));
    }
    use bill_analyser_db::auth_postgres::{OidcProvisionDraft, OidcProvisionResult};
    let result = bill_analyser_db::create_and_bind_tailscale_oidc_user(
        pool,
        OidcProvisionDraft {
            identity: key,
            label: &identity.label,
            metadata: &identity.metadata,
            email: identity.email.as_deref(),
            email_verified: identity.email_verified,
            username: identity.username.as_deref(),
            display_name: identity.display_name.as_deref(),
        },
    )
    .await
    .map_err(|_| Failure::db("registration"))?;
    match result {
        OidcProvisionResult::Bound(id) => Ok((id, None)),
        OidcProvisionResult::ExistingEmailUser(id) => {
            let user = active_user(pool, id).await?;
            Ok((id, Some(link_state(identity, &user))))
        }
    }
}

fn link_state(identity: &Identity, user: &AuthLoginUserRow) -> Value {
    json!({
        "canonical_id":identity.canonical_id, "label":identity.label, "metadata":identity.metadata, "email":identity.email,
        "existing_username":user.profile.username, "existing_display_name":user.profile.nickname,
        "requires_password":!user.password_hash.is_empty(), "failed_attempts":0,
    })
}

async fn external_login(
    state: &HttpAppState,
    headers: &HeaderMap,
    user: AuthLoginUserRow,
) -> Response {
    if user.two_factor_enabled {
        return match issue_action_token(&user, "pending_2fa", 1, state) {
            Ok(token) => success_result(StatusCode::OK, json!({"token":token,"need2FA":true})),
            Err(e) => *e,
        };
    }
    complete_verified_login(
        state,
        &user,
        &header_value(headers, header::USER_AGENT.as_str()),
        "tailscale_oidc",
    )
    .await
}

pub(super) fn clear_oidc_cookies(response: &mut Response, config: &crate::config::HttpShellConfig) {
    let base = config.public_base_url.as_deref().unwrap_or_default();
    for name in [TX_COOKIE, TICKET_COOKIE] {
        cookie(response, base, name, "", 0);
    }
}

fn link_expired(base: &str) -> Box<Response> {
    let mut response = auth_rest_error_response(AuthRestError::new(
        401,
        "oidc_link_expired",
        "绑定请求已失效，请重新登录",
    ));
    cookie(&mut response, base, TICKET_COOKIE, "", 0);
    Box::new(response)
}

pub(super) async fn link(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    peer: Option<ConnectInfo<SocketAddr>>,
    body: Bytes,
) -> Response {
    let Some(provider) = Provider::configured(&state.config) else {
        return *link_expired(state.config.public_base_url.as_deref().unwrap_or_default());
    };
    let result = link_action(
        &state,
        &headers,
        &request_body_object(&body),
        &provider.base,
        peer.map(|ConnectInfo(addr)| addr),
    )
    .await;
    let mut response = result.unwrap_or_else(|e| *e);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn link_action(
    state: &HttpAppState,
    headers: &HeaderMap,
    body: &Map<String, Value>,
    base: &str,
    peer: Option<SocketAddr>,
) -> RouteResult<Response> {
    let expired = || link_expired(base);
    let ticket = body
        .get("ticket")
        .and_then(Value::as_str)
        .filter(|id| desktop_id(id))
        .ok_or_else(expired)?;
    let hash = cookie_hash(headers, TICKET_COOKIE).ok_or_else(expired)?;
    let runtime = open_postgres_runtime(state)?;
    let pool = runtime.pool();
    let action = body.get("action").and_then(Value::as_str);
    let clear = |mut response: Response| {
        cookie(&mut response, base, TICKET_COOKIE, "", 0);
        response
    };
    let consume = || auth_credentials::consume_oidc_transaction(pool, ticket, &["link"], &hash);
    match action {
        Some("cancel") => {
            consume()
                .await
                .map_err(credential_db_error)?
                .ok_or_else(expired)?;
            return Ok(clear(success_result(
                StatusCode::OK,
                json!({"cancelled":true}),
            )));
        }
        Some("inspect") => {
            let (_, _, data) =
                auth_credentials::peek_oidc_transaction(pool, ticket, &["link"], &hash)
                    .await
                    .map_err(credential_db_error)?
                    .ok_or_else(expired)?;
            return Ok(success_result(
                StatusCode::OK,
                json!({
                    "email":data["email"], "identityLabel":data["label"], "existingUsername":data["existing_username"],
                    "existingDisplayName":data["existing_display_name"], "requiresPassword":data["requires_password"],
                }),
            ));
        }
        Some("confirm") => (),
        _ => {
            return Ok(auth_rest_error_response(AuthRestError::invalid_request(
                "Unknown link action",
            )))
        }
    }
    let (user_id, data) = auth_credentials::reserve_oidc_link_attempt(pool, ticket, &hash)
        .await
        .map_err(credential_db_error)?
        .ok_or_else(expired)?;
    let Some(id) = user_id else {
        consume().await.map_err(credential_db_error)?;
        return Err(expired());
    };
    let user = match active_user(pool, id).await {
        Ok(user) => user,
        Err(failure) if failure.reason == "database" => return Err(Box::new(db_error_response())),
        Err(_) => {
            consume().await.map_err(credential_db_error)?;
            return Err(expired());
        }
    };
    if data["email"]
        .as_str()
        .is_none_or(|email| user.profile.email.to_lowercase() != email.to_lowercase())
        || auth_credentials::read_tailscale_oidc_identity(pool, id)
            .await
            .map_err(credential_db_error)?
            .is_some()
    {
        consume().await.map_err(credential_db_error)?;
        return Err(expired());
    }
    if user.password_hash.is_empty() {
        consume().await.map_err(credential_db_error)?;
        return Ok(clear(auth_rest_error_response(AuthRestError::new(
            400,
            "password_unavailable",
            "该账号没有本地密码，请使用原登录方式登录后在安全设置中绑定",
        ))));
    }
    let password = body
        .get("password")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let password_hash = user.password_hash.clone();
    let valid = !password.is_empty()
        && tokio::task::spawn_blocking(move || {
            bcrypt::verify(password, &password_hash).unwrap_or(false)
        })
        .await
        .map_err(credential_db_error)?;
    if !valid {
        record_password_failure(
            state,
            pool,
            &user,
            &header_value(headers, header::USER_AGENT.as_str()),
            &login_client_ip(headers, peer),
        )
        .await
        .map_err(credential_db_error)?;
        if data["failed_attempts"].as_u64().is_none_or(|n| n >= 5) {
            consume().await.map_err(credential_db_error)?;
            return Err(expired());
        }
        return Ok(auth_rest_error_response(AuthRestError::new(
            401,
            "invalid_password",
            "密码不正确，请重试",
        )));
    }
    if !bill_analyser_db::auth_postgres::confirm_tailscale_oidc_link(pool, ticket, &hash, &user)
        .await
        .map_err(credential_db_error)?
    {
        return Err(expired());
    }
    Ok(clear(external_login(state, headers, user).await))
}

async fn consume_ticket(
    state: &HttpAppState,
    headers: &HeaderMap,
    body: Bytes,
) -> Option<AuthLoginUserRow> {
    let runtime = open_postgres_runtime(state).ok()?;
    let pool = runtime.pool();
    let body = request_body_object(&body);
    let ticket = body.get("ticket")?.as_str().filter(|t| desktop_id(t))?;
    let hash = cookie_hash(headers, TICKET_COOKIE)?;
    let (_, user, stored) =
        auth_credentials::consume_oidc_transaction(pool, ticket, &["ticket"], &hash)
            .await
            .ok()??;
    let id = user?;
    // Unlinking while the browser is redirecting must revoke outstanding tickets.
    if auth_credentials::tailscale_oidc_identity_user(pool, stored["key"].as_str()?)
        .await
        .ok()??
        != id
    {
        return None;
    }
    active_user(pool, id).await.ok()
}

pub(super) async fn complete(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let provider = Provider::configured(&state.config);
    let user = match (provider.as_ref(), body) {
        (Some(_), Ok(body)) => consume_ticket(&state, &headers, body).await,
        _ => None,
    };
    let mut response = match user {
        None => invalid_login_credentials_response(),
        Some(user) => external_login(&state, &headers, user).await,
    };
    cookie(
        &mut response,
        provider.as_ref().map_or("", |p| &p.base),
        TICKET_COOKIE,
        "",
        0,
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_requires_unique_browser_secret_and_secure_origin_sets_secure() {
        let mut headers = HeaderMap::new();
        let value = "x".repeat(43);
        let pair = HeaderValue::from_str(&format!("a=b; {TX_COOKIE}={value}; other=123")).unwrap();
        headers.append(header::COOKIE, pair.clone());
        assert_eq!(cookie_hash(&headers, TX_COOKIE), Some(sha256_hex(&value)));
        assert!(cookie_hash(&headers, TICKET_COOKIE).is_none());
        headers.append(header::COOKIE, pair);
        assert!(cookie_hash(&headers, TX_COOKIE).is_none());
        let mut response = StatusCode::OK.into_response();
        cookie(
            &mut response,
            "https://bill.example",
            TX_COOKIE,
            &value,
            300,
        );
        assert!(response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .ends_with("; Secure"));
    }
}
