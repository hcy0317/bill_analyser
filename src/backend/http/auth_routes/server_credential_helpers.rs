use bill_analyser_db::auth_credentials::{self, AuthChallengeDraft, StoredPasskey};
use webauthn_rs::prelude::{
    Passkey, PasskeyAuthentication, PasskeyRegistration, PublicKeyCredential,
    RegisterPublicKeyCredential, Uuid, Webauthn, WebauthnBuilder,
};

fn credential_error() -> Box<Response> {
    Box::new(invalid_login_credentials_response())
}
fn credential_db_error(_: impl std::fmt::Display) -> Box<Response> {
    Box::new(db_error_response())
}
fn credential_result(result: RouteResult<Value>) -> Response {
    match result {
        Ok(value) => success_result(StatusCode::OK, value),
        Err(response) => *response,
    }
}
fn credential_user_id(user: UserId) -> RouteResult<i64> {
    i64::try_from(user.get()).map_err(|_| credential_error())
}
fn webauthn_runtime(state: &HttpAppState) -> RouteResult<Webauthn> {
    let origin = state
        .config
        .public_base_url
        .as_deref()
        .and_then(|value| url::Url::parse(value).ok())
        .ok_or_else(credential_error)?;
    let host = origin.host_str().ok_or_else(credential_error)?;
    let secure = origin.scheme() == "https"
        || (origin.scheme() == "http" && matches!(host, "localhost" | "127.0.0.1" | "[::1]"));
    if !secure
        || origin.path() != "/"
        || origin.query().is_some()
        || origin.fragment().is_some()
        || !origin.username().is_empty()
        || origin.password().is_some()
    {
        return Err(credential_error());
    }
    WebauthnBuilder::new(host, &origin)
        .and_then(|builder| {
            builder
                .rp_name("Bill Analyser")
                .timeout(std::time::Duration::from_secs(300))
                .build()
        })
        .map_err(|_| credential_error())
}

fn require_credential_step_up(
    state: &HttpAppState,
    user: UserId,
    body: &Map<String, Value>,
) -> RouteResult<()> {
    let token = body
        .get("stepUpToken")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if token.is_empty() {
        return Err(credential_error());
    }
    let payload = validate_action_jwt(token, state, "step_up", "Fresh verification required")?;
    let now = Utc::now().timestamp();
    if payload.get("user_id").and_then(Value::as_u64) != Some(user.get())
        || !payload
            .get("iat")
            .and_then(Value::as_i64)
            .is_some_and(|iat| iat <= now && now - iat <= 300)
    {
        return Err(credential_error());
    }
    Ok(())
}

async fn credential_current_user(
    state: &HttpAppState,
    headers: &HeaderMap,
) -> RouteResult<(PostgresRepositoryRuntime, AuthLoginUserRow, String)> {
    let auth = authenticated_user(headers, state)?;
    let token = parse_logout_bearer_token(headers)
        .map_err(|error| Box::new(auth_rest_error_response(error)))?;
    let runtime = open_postgres_runtime(state)?;
    let user = get_postgres_login_user_by_id(runtime.pool(), auth.user_id)
        .await
        .map_err(credential_db_error)?
        .ok_or_else(credential_error)?;
    if !user.is_active || login_lock_is_active(&user.locked_until) {
        return Err(credential_error());
    }
    Ok((runtime, user, sha256_hex(&token)))
}

fn new_credential_challenge_id() -> RouteResult<String> {
    let mut random = [0_u8; 32];
    SystemRandom::new()
        .fill(&mut random)
        .map_err(|_| credential_error())?;
    Ok(general_purpose::URL_SAFE_NO_PAD.encode(random))
}
fn decode_passkeys(rows: &[StoredPasskey]) -> RouteResult<Vec<Passkey>> {
    rows.iter()
        .map(|row| serde_json::from_value(row.credential.clone()).map_err(credential_db_error))
        .collect()
}
fn trusted_tailscale_identity(state: &HttpAppState, headers: &HeaderMap) -> Option<String> {
    let secret = state
        .config
        .tailscale_auth_proxy_secret
        .as_deref()
        .filter(|secret| secret.len() >= 32)?;
    let supplied = headers
        .get("x-bill-tailscale-proxy-secret")?
        .to_str()
        .ok()?;
    if supplied.len() > 1024 {
        return None;
    }
    let expected = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let candidate = hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, supplied.as_bytes()),
        b"bill-tailscale-ingress",
    );
    hmac::verify(&expected, b"bill-tailscale-ingress", candidate.as_ref()).ok()?;
    let identity = headers
        .get("tailscale-user-login")?
        .to_str()
        .ok()?
        .trim()
        .to_ascii_lowercase();
    (identity.len() >= 3 && identity.len() <= 256 && identity.bytes().all(|c| c.is_ascii_graphic()))
        .then_some(identity)
}

async fn credential_methods_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
) -> Response {
    success_result(
        StatusCode::OK,
        json!({
            "passkey": webauthn_runtime(&state).is_ok(),
            "tailscale": trusted_tailscale_identity(&state,&headers).is_some(),
            "tailscaleOidc": tailscale_oidc_verify::Provider::configured(&state.config).is_some(),
        }),
    )
}

async fn list_credentials_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
) -> Response {
    let result:RouteResult<Value>=async{
        let(runtime,user,_)=credential_current_user(&state,&headers).await?;let user_id=credential_user_id(user.profile.id)?;
        let rows=auth_credentials::list_passkeys(runtime.pool(),user_id).await.map_err(credential_db_error)?;
        let identity=auth_credentials::read_tailscale_identity(runtime.pool(),user_id).await.map_err(credential_db_error)?;
        let oidc_identity = auth_credentials::read_tailscale_oidc_identity(runtime.pool(),user_id).await.map_err(credential_db_error)?;
        Ok(json!({
            "passkeys": rows.into_iter().map(|row|json!({"id":row.credential_id,"name":row.name})).collect::<Vec<_>>(),
            "tailscaleIdentity": identity,
            "trustedTailscaleIdentity": trusted_tailscale_identity(&state,&headers),
            "passkeyAvailable": webauthn_runtime(&state).is_ok(),
            "tailscaleOidcIdentity": oidc_identity,
            "tailscaleOidcAvailable": tailscale_oidc_verify::Provider::configured(&state.config).is_some(),
        }))
    }.await;
    credential_result(result)
}

// 同 runtime_audit_helpers.rs：文件内容是 #[cfg(test)] 模块，必须按 test 配置门控，
// 避免 release 构建也要读 tests/ 下的文件。
#[cfg(test)]
include!("../../../../tests/backend/http/internal/server_credentials_helpers.rs");
