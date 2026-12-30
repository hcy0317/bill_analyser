//! Tailscale OIDC trust boundary. Never surface provider payloads or request errors.
use super::{constant_time_eq, HttpAppState};
use crate::config::HttpShellConfig;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use chrono::Utc;
use reqwest::{Client, RequestBuilder};
use ring::signature;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use url::Url;

const CACHE_TTL: Duration = Duration::from_secs(300);
const REFRESH_COOLDOWN: Duration = Duration::from_secs(10);
const MAX_BODY: usize = 256 * 1024;

fn secure_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    let authority = value.split_once("://")?.1.split('/').next()?;
    let host = url.host_str()?;
    let secure = url.scheme() == "https"
        || (url.scheme() == "http" && matches!(host, "localhost" | "127.0.0.1" | "[::1]"));
    (secure
        && !authority.is_empty()
        && !authority.contains('@')
        && !value.contains('\\')
        && !value.chars().any(char::is_control)
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

pub(super) struct Provider<'a> {
    issuer: String,
    pub base: String,
    client_id: &'a str,
    secret: Option<&'a str>,
    allowed_tailnet: Option<&'a str>,
    scopes: &'a str,
}

impl<'a> Provider<'a> {
    pub fn configured(config: &'a HttpShellConfig) -> Option<Self> {
        let issuer = secure_url(config.tailscale_oidc_issuer_url.as_deref()?)?;
        let base = secure_url(config.public_base_url.as_deref()?)?;
        let client_id = config.tailscale_oidc_client_id.as_deref()?;
        let scopes = config
            .tailscale_oidc_scopes
            .as_deref()
            .unwrap_or("openid profile email");
        if base.path() != "/"
            || client_id.trim().is_empty()
            || !scopes.split_ascii_whitespace().any(|s| s == "openid")
        {
            return None;
        }
        Some(Self {
            issuer: issuer.as_str().trim_end_matches('/').into(),
            base: base.as_str().trim_end_matches('/').into(),
            client_id,
            secret: config.tailscale_oidc_client_secret.as_deref(),
            allowed_tailnet: config.tailscale_oidc_allowed_tailnet.as_deref(),
            scopes,
        })
    }

    fn redirect_uri(&self) -> String {
        format!("{}/api/auth/tailscale/oidc/callback", self.base)
    }

    pub async fn authorization_url(
        &self,
        app: &HttpAppState,
        state: &str,
        nonce: &str,
        verifier: &str,
    ) -> Result<String, VerifyError> {
        let cache = self.provider(app, None).await?;
        let mut url = Url::parse(&cache.discovery.authorization_endpoint)
            .map_err(|_| VerifyError::Discovery.warn("authorization_url", None))?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", self.client_id)
            .append_pair("redirect_uri", &self.redirect_uri())
            .append_pair("scope", self.scopes)
            .append_pair("state", state)
            .append_pair("nonce", nonce)
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &challenge(verifier));
        Ok(url.into())
    }

    pub async fn exchange(
        &self,
        app: &HttpAppState,
        code: &str,
        nonce: &str,
        verifier: &str,
    ) -> Result<Identity, VerifyError> {
        let cache = self.provider(app, None).await?;
        let request = self.token_request(&cache.client, &cache.discovery, code, verifier);
        let tokens: TokenResponse = fetch("token_exchange", request).await?;
        let token = SignedToken::parse(&tokens.id_token)
            .ok_or_else(|| VerifyError::TokenFormat.warn("token_parse", None))?;
        let keys = if let Some(kid) = token
            .header
            .kid
            .as_deref()
            .filter(|id| !cache.keys.contains(id))
        {
            self.provider(app, Some(kid)).await?.keys
        } else {
            cache.keys
        };
        let claims = token
            .verify(&keys)
            .map_err(|e| e.warn("token_verification", None))?;
        self.identity(claims, nonce)
    }

    fn token_request(
        &self,
        client: &Client,
        discovery: &Discovery,
        code: &str,
        verifier: &str,
    ) -> RequestBuilder {
        let redirect = self.redirect_uri();
        let mut form = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect.as_str()),
            ("code_verifier", verifier),
        ];
        let mut request = client.post(&discovery.token_endpoint);
        if let Some(secret) = self.secret {
            let methods = &discovery.token_endpoint_auth_methods_supported;
            if methods.iter().any(|s| s == "client_secret_post")
                && !methods.iter().any(|s| s == "client_secret_basic")
            {
                form.extend([("client_id", self.client_id), ("client_secret", secret)]);
            } else {
                // RFC 6749 §2.3.1: each component is form encoded before HTTP Basic.
                let encode = |s: &str| {
                    url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>()
                };
                request = request.basic_auth(encode(self.client_id), Some(encode(secret)));
            }
        } else {
            form.push(("client_id", self.client_id));
        }
        request.form(&form)
    }

    // Serialize misses and rotation so parallel callbacks cannot fan out JWKS requests.
    async fn provider(
        &self,
        app: &HttpAppState,
        missing_kid: Option<&str>,
    ) -> Result<OidcProviderCache, VerifyError> {
        let mut slot = app.oidc_provider.lock().await;
        if let Some(cache) = slot
            .as_mut()
            .filter(|c| c.discovery.issuer == self.issuer && c.loaded.elapsed() < CACHE_TTL)
        {
            if missing_kid.is_some_and(|id| !cache.keys.contains(id))
                && cache
                    .refreshed
                    .is_none_or(|t| t.elapsed() >= REFRESH_COOLDOWN)
            {
                cache.refreshed = Some(Instant::now());
                cache.keys = Arc::new(
                    fetch("jwks_refresh", cache.client.get(&cache.discovery.jwks_uri)).await?,
                );
            }
            return Ok(cache.clone());
        }
        let client = Client::builder()
            .user_agent(bill_analyser_core::outbound_user_agent::outbound_user_agent())
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| VerifyError::Client.warn("provider", None))?;
        let discovery: Discovery = fetch(
            "discovery",
            client.get(format!("{}/.well-known/openid-configuration", self.issuer)),
        )
        .await?;
        discovery
            .validate(&self.issuer)
            .ok_or_else(|| VerifyError::Discovery.warn("discovery_validation", None))?;
        let keys = Arc::new(fetch("jwks", client.get(&discovery.jwks_uri)).await?);
        let cache = OidcProviderCache {
            client,
            discovery: Arc::new(discovery),
            keys,
            loaded: Instant::now(),
            refreshed: None,
        };
        *slot = Some(cache.clone());
        Ok(cache)
    }
}

fn challenge(verifier: &str) -> String {
    B64.encode(Sha256::digest(verifier.as_bytes()))
}

/// Fixed reasons only: no errors from HTTP, JSON or the provider cross this boundary.
#[derive(Debug, Clone, Copy)]
pub(super) enum VerifyError {
    Client,
    Transport,
    HttpStatus,
    BodyTooLarge,
    BodyRead,
    InvalidJson,
    Discovery,
    TokenFormat,
    Signature,
    Claims,
    Issuer,
    Audience,
    AuthorizedParty,
    Expired,
    IssuedAt,
    NotBefore,
    Nonce,
    Subject,
    Tailnet,
}

impl VerifyError {
    fn warn(self, stage: &'static str, status: Option<u16>) -> Self {
        tracing::warn!(domain = "auth", operation = "tailscale_oidc", stage, reason = ?self, ?status, "OIDC verification failed");
        self
    }
}

async fn fetch<T: DeserializeOwned>(
    stage: &'static str,
    request: RequestBuilder,
) -> Result<T, VerifyError> {
    let mut response = request
        .send()
        .await
        .map_err(|e| VerifyError::Transport.warn(stage, e.status().map(|s| s.as_u16())))?;
    let status = Some(response.status().as_u16());
    if !response.status().is_success() {
        return Err(VerifyError::HttpStatus.warn(stage, status));
    }
    if response
        .content_length()
        .is_some_and(|len| len > MAX_BODY as u64)
    {
        return Err(VerifyError::BodyTooLarge.warn(stage, status));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| VerifyError::BodyRead.warn(stage, status))?
    {
        if body.len() + chunk.len() > MAX_BODY {
            return Err(VerifyError::BodyTooLarge.warn(stage, status));
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| VerifyError::InvalidJson.warn(stage, status))
}

#[derive(Debug, Clone)]
pub(crate) struct OidcProviderCache {
    client: Client,
    discovery: Arc<Discovery>,
    keys: Arc<KeySet>,
    loaded: Instant,
    refreshed: Option<Instant>,
}

#[derive(Debug, Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Vec<String>,
}

impl Discovery {
    fn validate(&self, issuer: &str) -> Option<()> {
        if self.issuer != issuer {
            return None;
        }
        let origin = secure_url(issuer)?.origin();
        for value in [
            &self.authorization_endpoint,
            &self.token_endpoint,
            &self.jwks_uri,
        ] {
            let endpoint = secure_url(value)?;
            if endpoint.scheme() != "https" && endpoint.origin() != origin {
                return None;
            }
        }
        Some(())
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    id_token: String,
}

#[derive(Debug, Deserialize)]
struct KeySet {
    keys: Vec<Jwk>,
}

impl KeySet {
    fn contains(&self, kid: &str) -> bool {
        self.keys.iter().any(|k| k.kid.as_deref() == Some(kid))
    }
}

#[derive(Debug, Deserialize)]
struct Jwk {
    kty: String,
    kid: Option<String>,
    alg: Option<String>,
    #[serde(rename = "use")]
    usage: Option<String>,
    crv: Option<String>,
    x: Option<String>,
    y: Option<String>,
    n: Option<String>,
    e: Option<String>,
}

#[derive(Deserialize)]
struct Header {
    alg: String,
    kid: Option<String>,
    crit: Option<Value>,
}

struct SignedToken<'a> {
    header: Header,
    signed: &'a str,
    payload: &'a str,
    signature: Vec<u8>,
}

impl<'a> SignedToken<'a> {
    fn parse(jwt: &'a str) -> Option<Self> {
        let (signed, sig) = jwt.rsplit_once('.')?;
        let (encoded, payload) = signed.split_once('.')?;
        let header: Header = serde_json::from_slice(&B64.decode(encoded).ok()?).ok()?;
        if payload.contains('.')
            || header.crit.is_some()
            || !matches!(
                header.alg.as_str(),
                "RS256" | "RS384" | "RS512" | "ES256" | "ES384" | "EdDSA"
            )
        {
            return None;
        }
        Some(Self {
            header,
            signed,
            payload,
            signature: B64.decode(sig).ok()?,
        })
    }

    fn verify(&self, keys: &KeySet) -> Result<Claims, VerifyError> {
        if !keys.keys.iter().any(|key| key.verify(self).is_some()) {
            return Err(VerifyError::Signature);
        }
        let bytes = B64.decode(self.payload).map_err(|_| VerifyError::Claims)?;
        serde_json::from_slice(&bytes).map_err(|_| VerifyError::Claims)
    }
}

fn coordinate(value: &str, width: usize) -> Option<Vec<u8>> {
    let data = B64.decode(value).ok()?;
    if data.is_empty() || data.len() > width {
        return None;
    }
    let mut bytes = vec![0; width - data.len()];
    bytes.extend(data);
    Some(bytes)
}

impl Jwk {
    fn verify(&self, token: &SignedToken<'_>) -> Option<()> {
        let alg = token.header.alg.as_str();
        if token.header.kid.is_some() && self.kid != token.header.kid
            || self.usage.as_deref().is_some_and(|u| u != "sig")
            || self.alg.as_deref().is_some_and(|a| a != alg)
        {
            return None;
        }
        let data = token.signed.as_bytes();
        let sig = &token.signature;
        match (alg, self.kty.as_str()) {
            ("RS256" | "RS384" | "RS512", "RSA") => {
                let params = match alg {
                    "RS256" => &signature::RSA_PKCS1_2048_8192_SHA256,
                    "RS384" => &signature::RSA_PKCS1_2048_8192_SHA384,
                    _ => &signature::RSA_PKCS1_2048_8192_SHA512,
                };
                signature::RsaPublicKeyComponents {
                    n: B64.decode(self.n.as_ref()?).ok()?,
                    e: B64.decode(self.e.as_ref()?).ok()?,
                }
                .verify(params, data, sig)
                .ok()
            }
            ("ES256" | "ES384", "EC") => {
                let (curve, width, params) = if alg == "ES256" {
                    ("P-256", 32, &signature::ECDSA_P256_SHA256_FIXED)
                } else {
                    ("P-384", 48, &signature::ECDSA_P384_SHA384_FIXED)
                };
                if self.crv.as_deref()? != curve {
                    return None;
                }
                let mut point = vec![4];
                point.extend(coordinate(self.x.as_deref()?, width)?);
                point.extend(coordinate(self.y.as_deref()?, width)?);
                signature::UnparsedPublicKey::new(params, point)
                    .verify(data, sig)
                    .ok()
            }
            ("EdDSA", "OKP") if self.crv.as_deref()? == "Ed25519" => {
                let key = B64.decode(self.x.as_ref()?).ok()?;
                signature::UnparsedPublicKey::new(&signature::ED25519, key)
                    .verify(data, sig)
                    .ok()
            }
            _ => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    Single(String),
    Multiple(Vec<String>),
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    sub: String,
    aud: Audience,
    azp: Option<String>,
    exp: i64,
    iat: i64,
    nbf: Option<i64>,
    nonce: String,
    tailnet: Option<String>,
    email: Option<String>,
    email_verified: Option<bool>,
    name: Option<String>,
    preferred_username: Option<String>,
    username: Option<String>,
}

pub(super) struct Identity {
    pub canonical_id: String,
    pub label: String,
    pub metadata: Value,
    pub email: Option<String>,
    pub email_verified: Option<bool>,
    pub username: Option<String>,
    pub display_name: Option<String>,
}

fn clean(s: Option<String>) -> Option<String> {
    let text: String = s?
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(256)
        .collect();
    (!text.is_empty()).then_some(text)
}

impl Provider<'_> {
    fn identity(&self, c: Claims, nonce: &str) -> Result<Identity, VerifyError> {
        let audience = match &c.aud {
            Audience::Single(id) => id == self.client_id,
            Audience::Multiple(ids) => {
                ids.iter().any(|id| id == self.client_id) && (ids.len() == 1 || c.azp.is_some())
            }
        };
        let now = Utc::now().timestamp();
        let reason = if c.iss != self.issuer {
            VerifyError::Issuer
        } else if !audience {
            VerifyError::Audience
        } else if c.azp.as_deref().is_some_and(|id| id != self.client_id) {
            VerifyError::AuthorizedParty
        } else if c.exp <= now - 60 {
            VerifyError::Expired
        } else if c.iat <= 0 || c.iat > now + 60 || c.iat >= c.exp {
            VerifyError::IssuedAt
        } else if c.nbf.is_some_and(|nbf| nbf > now + 60) {
            VerifyError::NotBefore
        } else if !constant_time_eq(c.nonce.as_bytes(), nonce.as_bytes()) {
            VerifyError::Nonce
        } else if c.sub.is_empty()
            || c.sub.len() > 256
            || !c.sub.bytes().all(|b| b.is_ascii_graphic())
        {
            VerifyError::Subject
        } else if self.allowed_tailnet.is_some_and(|allowed| {
            !c.tailnet
                .as_ref()
                .is_some_and(|t| t.eq_ignore_ascii_case(allowed))
        }) {
            VerifyError::Tailnet
        } else {
            return Ok(self.verified_identity(c));
        };
        Err(reason.warn("claims", None))
    }

    fn verified_identity(&self, c: Claims) -> Identity {
        let email = clean(c.email);
        let username = clean(c.preferred_username).or_else(|| clean(c.username));
        let tailnet = clean(c.tailnet);
        let mut label = email
            .as_ref()
            .or(username.as_ref())
            .unwrap_or(&c.sub)
            .clone();
        if let Some(t) = tailnet.as_ref().filter(|t| {
            email.is_none() && !label.to_ascii_lowercase().contains(&t.to_ascii_lowercase())
        }) {
            label.push_str(&format!(" ({t})"));
        }
        Identity {
            canonical_id: format!("{}#{}", self.issuer, c.sub),
            label,
            metadata: json!({"issuer":self.issuer,"sub":c.sub,"email":email,"email_verified":c.email_verified,"username":username,"tailnet":tailnet}),
            email_verified: c.email_verified,
            email,
            username,
            display_name: clean(c.name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::{rand::SystemRandom, signature::KeyPair};

    fn config() -> HttpShellConfig {
        HttpShellConfig::default()
            .with_public_base_url("https://bill.example/")
            .with_tailscale_oidc_issuer_url("https://id.example/")
            .with_tailscale_oidc_client_id("client")
            .with_tailscale_oidc_allowed_tailnet("Blue")
    }

    #[tokio::test]
    async fn provider_errors_report_only_stage_reason_and_status() {
        use axum::{routing::get, Router};
        use std::{io::Write, sync::Mutex};
        struct Log(Arc<Mutex<Vec<u8>>>);
        impl Write for Log {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().write(buf)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let capture = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::WARN)
            .with_writer({
                let capture = Arc::clone(&capture);
                move || Log(Arc::clone(&capture))
            })
            .finish();
        let dispatch = tracing::Dispatch::new(subscriber);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new()
            .route("/invalid", get(|| async { "private-body" }))
            .route("/oversize", get(|| async { vec![0u8; MAX_BODY + 1] }));
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = Client::new();
        for (path, expected) in [
            ("invalid", "InvalidJson"),
            ("oversize", "BodyTooLarge"),
            ("missing", "HttpStatus"),
        ] {
            let response = fetch::<Value>(
                "test_fetch",
                client.get(format!("{base}/{path}?code=private-request")),
            )
            .await;
            assert_eq!(format!("{:?}", response.unwrap_err()), expected);
        }
        task.abort();
        assert!(matches!(
            fetch::<Value>("test_transport", client.get("invalid url")).await,
            Err(VerifyError::Transport)
        ));
        tracing::dispatcher::with_default(&dispatch, || {
            tracing::callsite::rebuild_interest_cache();
            VerifyError::HttpStatus.warn("test_fetch", Some(404));
            VerifyError::InvalidJson.warn("test_fetch", Some(200));
            let cfg = config();
            let provider = Provider::configured(&cfg).unwrap();
            let mut body = claims();
            body["email"] = json!("private-email@example.test");
            assert!(matches!(
                provider.identity(serde_json::from_value(body).unwrap(), "private-nonce"),
                Err(VerifyError::Nonce)
            ));
        });
        let logs = String::from_utf8(capture.lock().unwrap().clone()).unwrap();
        for field in [
            "tailscale_oidc",
            "test_fetch",
            "InvalidJson",
            "Some(404)",
            "Nonce",
        ] {
            assert!(logs.contains(field), "missing log field: {field}");
        }
        assert!(!logs.contains("private-") && !logs.contains(&base));
    }

    #[test]
    fn email_verification_is_not_inferred_from_an_address() {
        let cfg = config();
        let provider = Provider::configured(&cfg).unwrap();
        for claim in [None, Some(false), Some(true)] {
            let mut body = claims();
            body["email"] = json!("alice@example.test");
            if let Some(value) = claim {
                body["email_verified"] = json!(value);
            }
            let identity = provider
                .identity(serde_json::from_value(body).unwrap(), "nonce")
                .unwrap();
            assert_eq!(identity.email_verified, claim);
            assert_eq!(identity.metadata["email_verified"], json!(claim));
        }
    }

    #[test]
    fn onboarding_fields_are_cleaned_and_blank_values_are_absent() {
        let cfg = config();
        let provider = Provider::configured(&cfg).unwrap();
        let mut body = claims();
        body["email"] = json!("  \t ");
        body["name"] = json!("  Alice\nDoe ");
        body["preferred_username"] = json!(" ");
        let identity = provider
            .identity(serde_json::from_value(body).unwrap(), "nonce")
            .unwrap();
        assert!(identity.email.is_none());
        assert_eq!(identity.display_name.as_deref(), Some("AliceDoe"));
        assert_eq!(identity.username.as_deref(), Some("other"));
    }

    #[test]
    fn configuration_discovery_and_pkce_fail_closed() {
        let cfg = HttpShellConfig::from_env_with(|name| {
            Some(
                match name {
                    "BILL_ANALYSER_RUNTIME_PROFILE" => "development",
                    "BILL_ANALYSER_PUBLIC_BASE_URL" => "https://bill.example/",
                    "BILL_ANALYSER_TAILSCALE_OIDC_ISSUER_URL" => "https://ID.example/",
                    "BILL_ANALYSER_TAILSCALE_OIDC_CLIENT_ID" => "client",
                    "BILL_ANALYSER_TAILSCALE_OIDC_CLIENT_SECRET" => "private-test-secret",
                    "BILL_ANALYSER_TAILSCALE_OIDC_ALLOWED_TAILNET" => "blue",
                    "BILL_ANALYSER_TAILSCALE_OIDC_SCOPES" => "openid email",
                    _ => return None,
                }
                .into(),
            )
        })
        .unwrap();
        let p = Provider::configured(&cfg).unwrap();
        assert_eq!(p.issuer, "https://id.example");
        assert_eq!(p.allowed_tailnet, Some("blue"));
        assert_eq!(p.secret, Some("private-test-secret"));
        assert_eq!(p.scopes, "openid email");
        assert!(!format!("{cfg:?}").contains("private-test-secret"));
        assert!(Provider::configured(&HttpShellConfig::default()).is_none());
        assert!(Provider::configured(&config().with_tailscale_oidc_client_id(" ")).is_none());
        assert!(Provider::configured(&config().with_tailscale_oidc_scopes("email")).is_none());
        let subpath = config().with_public_base_url("https://bill.example/app/");
        assert!(Provider::configured(&subpath).is_none());
        for bad in [
            "http://id.example",
            "https://id.example?q=1",
            "https://id.example#f",
            "https://a:b@id.example",
            "https://@id.example",
            "ftp://localhost",
            "bad",
        ] {
            assert!(Provider::configured(&config().with_public_base_url(bad)).is_none());
            assert!(Provider::configured(&config().with_tailscale_oidc_issuer_url(bad)).is_none());
        }
        for local in ["http://127.0.0.1:9000", "http://localhost", "http://[::1]"] {
            assert!(secure_url(local).is_some());
        }
        let mut discovery = discovery();
        assert!(discovery.validate(&p.issuer).is_some());
        assert!(discovery.validate("https://untrusted.example").is_none());
        discovery.jwks_uri = "http://localhost/keys".into();
        assert!(discovery.validate(&p.issuer).is_none());
        discovery.issuer = "http://localhost:42".into();
        assert!(discovery.validate(&discovery.issuer).is_none());
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    fn discovery() -> Discovery {
        serde_json::from_value(json!({"issuer":"https://id.example","authorization_endpoint":"https://id.example/a","token_endpoint":"https://id.example/t","jwks_uri":"https://id.example/k"})).unwrap()
    }

    #[test]
    fn token_client_authentication_respects_metadata() {
        let cfg = config();
        let mut p = Provider::configured(&cfg).unwrap();
        let mut discovery = discovery();
        let request = |p: &Provider, d: &Discovery| {
            p.token_request(&Client::new(), d, "code", "verifier")
                .build()
                .unwrap()
        };
        let public = request(&p, &discovery);
        let body = |r: &reqwest::Request| {
            String::from_utf8(r.body().unwrap().as_bytes().unwrap().to_vec()).unwrap()
        };
        assert!(body(&public).contains("client_id=client"));
        assert!(!body(&public).contains("client_secret"));
        p.secret = Some("a b:+");
        discovery
            .token_endpoint_auth_methods_supported
            .push("client_secret_post".into());
        let post = request(&p, &discovery);
        assert!(!post.headers().contains_key("authorization"));
        assert!(body(&post).contains("client_secret=a+b%3A%2B"));
        discovery
            .token_endpoint_auth_methods_supported
            .push("client_secret_basic".into());
        let basic = request(&p, &discovery);
        assert!(!body(&basic).contains("client_secret"));
        assert_eq!(
            basic.headers()["authorization"],
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode("client:a+b%3A%2B")
            )
        );
    }

    fn claims() -> Value {
        let now = Utc::now().timestamp();
        json!({"iss":"https://id.example","sub":"user:1","nonce":"nonce","aud":"client",
            "iat":now,"exp":now+120,"tailnet":"blue","preferred_username":" Alice ","username":"other"})
    }

    #[test]
    fn issued_at_is_required_and_must_precede_expiration_within_clock_skew() {
        let cfg = config();
        let provider = Provider::configured(&cfg).unwrap();
        let valid = |body| {
            serde_json::from_value(body)
                .ok()
                .and_then(|c| provider.identity(c, "nonce").ok())
                .is_some()
        };
        let mut body = claims();
        let now = body["iat"].as_i64().unwrap();
        body.as_object_mut().unwrap().remove("iat");
        assert!(!valid(body.clone()));
        for iat in [
            json!("123"),
            json!(1.5),
            json!(0),
            json!(-1),
            json!(now + 90),
        ] {
            body["iat"] = iat;
            assert!(!valid(body.clone()));
        }
        body["iat"] = json!(now + 60);
        assert!(valid(body.clone()));
        for exp in [now + 60, now + 59] {
            body["exp"] = json!(exp);
            assert!(!valid(body.clone()));
        }
    }

    fn signed(alg: &str, body: &Value) -> String {
        format!(
            "{}.{}",
            B64.encode(json!({"alg":alg,"kid":"kid"}).to_string()),
            B64.encode(body.to_string())
        )
    }

    fn verified(jwt: &str, key: Value) -> Option<Identity> {
        let keys = serde_json::from_value(json!({"keys":[key]})).unwrap();
        let claims = SignedToken::parse(jwt)?.verify(&keys).ok()?;
        Provider::configured(&config())?
            .identity(claims, "nonce")
            .ok()
    }

    #[test]
    fn rsa_and_ecdsa_signatures_require_matching_key_type_and_curve() {
        use openssl::{hash::MessageDigest, pkey::PKey, rsa::Rsa, sign::Signer};
        let rsa = Rsa::generate(2048).unwrap();
        let jwk = json!({"kid":"kid","kty":"RSA","n":B64.encode(rsa.n().to_vec()),"e":B64.encode(rsa.e().to_vec())});
        let key = PKey::from_rsa(rsa).unwrap();
        for (alg, digest) in [
            ("RS256", MessageDigest::sha256()),
            ("RS384", MessageDigest::sha384()),
            ("RS512", MessageDigest::sha512()),
        ] {
            let msg = signed(alg, &claims());
            let mut signer = Signer::new(digest, &key).unwrap();
            let sig = signer.sign_oneshot_to_vec(msg.as_bytes()).unwrap();
            let jwt = format!("{msg}.{}", B64.encode(sig));
            assert!(verified(&jwt, jwk.clone()).is_some());
        }
        let rng = SystemRandom::new();
        for (alg, curve, params, width) in [
            (
                "ES256",
                "P-256",
                &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
                32,
            ),
            (
                "ES384",
                "P-384",
                &signature::ECDSA_P384_SHA384_FIXED_SIGNING,
                48,
            ),
        ] {
            let doc = signature::EcdsaKeyPair::generate_pkcs8(params, &rng).unwrap();
            let key = signature::EcdsaKeyPair::from_pkcs8(params, doc.as_ref(), &rng).unwrap();
            let point = key.public_key().as_ref();
            let mut ec = json!({"kid":"kid","kty":"EC","crv":curve,"x":B64.encode(&point[1..1+width]),"y":B64.encode(&point[1+width..])});
            let msg = signed(alg, &claims());
            let jwt = format!(
                "{msg}.{}",
                B64.encode(key.sign(&rng, msg.as_bytes()).unwrap().as_ref())
            );
            assert!(verified(&jwt, ec.clone()).is_some());
            ec["crv"] = json!("wrong");
            assert!(verified(&jwt, ec).is_none());
            assert!(verified(&jwt, jwk.clone()).is_none());
        }
        assert_eq!(coordinate("AQ", 2), Some(vec![0, 1]));
        assert!(coordinate("AQI", 1).is_none());
    }

    #[test]
    fn ed25519_rejects_untrusted_jwks_signatures_and_invalid_claims() {
        let key = signature::Ed25519KeyPair::from_seed_unchecked(&[5; 32]).unwrap();
        let jwk = json!({"kid":"kid","kty":"OKP","crv":"Ed25519","x":B64.encode(key.public_key().as_ref()),"use":"sig","alg":"EdDSA"});
        let sign = |alg: &str, body: &Value| {
            let msg = signed(alg, body);
            format!("{msg}.{}", B64.encode(key.sign(msg.as_bytes())))
        };
        let jwt = sign("EdDSA", &claims());
        let id = verified(&jwt, jwk.clone()).unwrap();
        assert_eq!(id.canonical_id, "https://id.example#user:1");
        assert_eq!(id.label, "Alice (blue)");
        for (field, value) in [
            ("kid", "rotated"),
            ("use", "enc"),
            ("alg", "RS256"),
            ("crv", "X25519"),
        ] {
            let mut bad = jwk.clone();
            bad[field] = json!(value);
            assert!(verified(&jwt, bad).is_none());
        }
        for alg in ["none", "HS256", "ES512"] {
            assert!(SignedToken::parse(&sign(alg, &claims())).is_none());
        }
        for bad in [
            format!("{jwt}.x"),
            format!("{jwt}="),
            format!("{}.AA", signed("EdDSA", &claims())),
        ] {
            assert!(verified(&bad, jwk.clone()).is_none());
        }
        let now = Utc::now().timestamp();
        for (field, value) in [
            ("iss", json!("other")),
            ("aud", json!("other")),
            ("aud", json!(["client", "other"])),
            ("azp", json!("other")),
            ("exp", json!(now - 61)),
            ("nbf", json!(now + 120)),
            ("nonce", json!("wrong")),
            ("sub", json!("")),
            ("sub", json!("a b")),
            ("sub", json!("x".repeat(257))),
            ("tailnet", json!("red")),
            ("tailnet", Value::Null),
        ] {
            let mut bad = claims();
            bad[field] = value;
            assert!(
                verified(&sign("EdDSA", &bad), jwk.clone()).is_none(),
                "{field}"
            );
        }
        let mut good = claims();
        good["aud"] = json!(["client", "other"]);
        good["azp"] = json!("client");
        good["email"] = json!("alice@example.test");
        assert_eq!(
            verified(&sign("EdDSA", &good), jwk).unwrap().label,
            "alice@example.test"
        );
    }
}
