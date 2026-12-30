//! Resolve route identity and open the shared pool independently. Anonymous auth
//! endpoints need only the pool; each domain owns its HTTP error envelope.

use axum::http::{HeaderMap, StatusCode};
use bill_analyser_core::UserId;
use bill_analyser_db::PostgresRepositoryRuntime;

use crate::{auth, HttpAppState, HttpShellConfig, RouteRepositoryRuntimeError};

pub(crate) const TRUSTED_USER_SECRET_HEADER: &str = "x-bill-analyser-trusted-user-secret";

pub(crate) fn resolve_authenticated_user_id<E>(
    headers: &HeaderMap,
    config: &HttpShellConfig,
    respond: impl FnOnce(StatusCode, String) -> E,
) -> Result<UserId, E> {
    auth::resolve_user_id_from_headers(headers, config, TRUSTED_USER_SECRET_HEADER)
        .map_err(|error| respond(status_or_internal(error.status), error.message))
}

pub(crate) fn open_postgres_runtime<E>(
    state: &HttpAppState,
    runtime_label: &'static str,
    respond: impl FnOnce(StatusCode, String) -> E,
) -> Result<PostgresRepositoryRuntime, E> {
    state
        .open_postgres_repository_runtime(runtime_label)
        .map_err(|error| runtime_error_response(error, respond))
}

pub(crate) fn runtime_error_response<E>(
    error: RouteRepositoryRuntimeError,
    respond: impl FnOnce(StatusCode, String) -> E,
) -> E {
    tracing::error!(error = %error, "PostgreSQL repository runtime open failed");
    respond(
        status_or_internal(error.http_status_code()),
        error.public_message(),
    )
}

pub(crate) fn status_or_internal(status: u16) -> StatusCode {
    StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::Request,
        response::Response,
    };
    use serde_json::{json, Value};
    use tower::ServiceExt;

    fn state_with_invalid_url() -> HttpAppState {
        let mut config = HttpShellConfig::default().with_trusted_user_header_secret("trusted");
        // A malformed port fails lazy pool creation without contacting a database.
        config.postgres_url =
            Some("postgres://admin:supersecret@10.0.0.99:bad-port/prod_db".into());
        HttpAppState::new(config).unwrap()
    }

    async fn assert_public(response: Response, status: StatusCode, expected: Value) {
        assert_eq!(response.status(), status);
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        for detail in [
            "supersecret",
            "10.0.0.99",
            "prod_db",
            "password authentication failed",
        ] {
            assert!(!text.contains(detail));
        }
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), expected);
    }

    #[tokio::test]
    async fn domains_preserve_identity_errors_before_sanitized_runtime_errors() {
        let state = state_with_invalid_url();
        for (router, path, auth_key) in [
            (crate::budget_runtime_router(), "/api/budgets", "error"),
            (crate::bill_runtime_router(), "/api/bills", "error"),
            (crate::bill_runtime_router(), "/api/bills/1", "error"),
            (crate::taxonomy_runtime_router(), "/api/tags", "error"),
            (
                crate::statistics_runtime_router(),
                "/api/statistics/category-statistics",
                "error",
            ),
            (
                crate::import_routes::import_runtime_router(),
                "/api/learning/rules",
                "error",
            ),
            (
                crate::matching_recurring_calendar_networth_runtime_router(),
                "/api/matching/pairs",
                "message",
            ),
        ] {
            let app = router.with_state(state.clone());
            let request = |user_id| {
                Request::get(path)
                    .header(TRUSTED_USER_SECRET_HEADER, "trusted")
                    .header("x-user-id", user_id)
                    .body(Body::empty())
                    .unwrap()
            };
            let unauthorized = app.clone().oneshot(request("supersecret")).await.unwrap();
            assert_public(
                unauthorized,
                StatusCode::UNAUTHORIZED,
                json!({"success":false, (auth_key):"Invalid Rust route user id"}),
            )
            .await;
            let unavailable = app.oneshot(request("7")).await.unwrap();
            assert_public(
                unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"success":false,"error":"Database service is temporarily unavailable"}),
            )
            .await;
        }
    }

    #[tokio::test]
    async fn anonymous_login_opens_pool_without_requiring_user_headers() {
        let request = Request::post("/api/auth/login")
            .body(Body::from(
                r#"{"loginName":"demo","password":"supersecret"}"#,
            ))
            .unwrap();
        let response = crate::auth_token_runtime_router()
            .with_state(state_with_invalid_url())
            .oneshot(request)
            .await
            .unwrap();
        assert_public(
            response,
            StatusCode::SERVICE_UNAVAILABLE,
            json!({
                "success":false, "error":"Service Unavailable",
                "message":"Database service is temporarily unavailable"
            }),
        )
        .await;
    }
}
