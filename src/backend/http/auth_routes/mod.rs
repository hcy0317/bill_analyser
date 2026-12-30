// 中文导读：HTTP 运行态层，负责 Axum 路由、认证上下文、请求 DTO 解析和前端当前响应投影。
// 维护重点：handler 只编排请求到 core/db 的调用，复杂 SQL、事务和跨表规则应下沉到 repository 或业务合同层。
// 不变式：所有 /api/... 路由保持 Rust-only 主链、user-scope 校验和既有 success/data 或 success/result envelope。

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::SocketAddr,
};

use axum::{
    body::{Body, Bytes},
    extract::{connect_info::ConnectInfo, Path, Query, State},
    http::{header, HeaderMap, HeaderValue, Method, Request, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use base64::{engine::general_purpose, Engine as _};
use bill_analyser_core::{
    adapters::transaction::serialize_optional_export_cell,
    auth::{
        infer_token_type_from_user_agent, json_object_or_empty, parse_user_agent_device_name,
        validate_refresh_token_claims, AuthRestError, TokenKind,
    },
    build_user_investment_keyword_settings, parse_comma_separated_ints,
    parse_export_timestamp_millis, serialize_keyword_list, user_data_statistics_response,
    UserDataClearKind, UserId,
};
use bill_analyser_db::{
    cleanup_postgres_expired_sessions, clear_postgres_user_data, clear_postgres_user_transactions,
    consume_postgres_two_factor_recovery_code, count_postgres_auth_events_since,
    count_postgres_recent_token_password_failures, create_postgres_auth_log,
    create_postgres_auth_log_under_event_limit, create_postgres_registered_user_with_defaults,
    create_postgres_token_session, create_postgres_user_data_audit_event,
    delete_postgres_application_cloud_settings, delete_postgres_user_external_auth,
    disable_postgres_two_factor_and_clear_recovery_codes,
    enable_postgres_two_factor_with_recovery_codes_and_session,
    get_postgres_active_refresh_session, get_postgres_active_session_id_by_token_hash,
    get_postgres_auth_token_user, get_postgres_auth_user_profile,
    get_postgres_auth_user_two_factor_enabled, get_postgres_login_user_by_id,
    get_postgres_login_user_by_login_name, get_postgres_user_data_statistics,
    get_postgres_user_external_auth, increment_postgres_failed_login,
    invalidate_other_postgres_user_sessions, invalidate_postgres_session_by_id,
    invalidate_postgres_session_by_token_hash, list_postgres_application_cloud_settings,
    list_postgres_user_data_categories, list_postgres_user_external_auths,
    list_postgres_user_sessions, load_postgres_user_data_export,
    postgres_auth_account_belongs_to_user, postgres_auth_category_belongs_to_user,
    postgres_auth_email_exists, postgres_auth_email_exists_for_other_user,
    postgres_auth_username_exists, replace_postgres_two_factor_recovery_codes,
    rotate_postgres_refresh_token_session, set_postgres_user_email_verified,
    update_postgres_application_cloud_settings, update_postgres_auth_user_profile,
    update_postgres_auth_user_profile_with_auth_log, update_postgres_user_last_login,
    update_postgres_user_password_hash, ApplicationCloudSettingDraft, ApplicationCloudSettingRow,
    AuthLogDraft, AuthLoginUserRow, AuthUserProfileRow, AuthUserProfileUpdate, BillCategoryFilter,
    BillFilters, CreateTokenSessionDraft, DbError, ExternalAuthRow, PostgresRepositoryRuntime,
    PostgresUserDataAuditEvent, RegisterDefaultSeedPackage, RegisterDefaultSeedSummary,
    RegisterPresetCategory, RegisterPresetSubCategory, RegisterUserDraft, TokenSessionRow,
    UserDataExportBundle, UserDataExportCategory,
};
use chrono::{Duration as ChronoDuration, Local, NaiveDateTime, TimeZone, Utc};
use qrcodegen::{QrCode, QrCodeEcc};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::{
    auth::{
        jwt_hmac_algorithm, normalize_jwt_algorithm, resolve_authenticated_user_from_headers,
        AuthenticatedUser, RustRouteAuthError,
    },
    sensitive_operation_password::verify_sensitive_operation_password,
    state::HttpAppState,
};

const TRUSTED_USER_SECRET_HEADER: &str = "x-bill-analyser-trusted-user-secret";
const TOKEN_PASSWORD_FAILURE_LIMIT: i64 = 5;
const TOKEN_PASSWORD_FAILURE_WINDOW_MINUTES: i64 = 15;
const SENSITIVE_AUTH_FAILURE_LIMIT: i64 = 5;
const SENSITIVE_AUTH_FAILURE_WINDOW_MINUTES: i64 = 15;
const STEP_UP_AUTH_FAILED_EVENT: &str = "step_up_auth_failed";
const USER_DATA_CLEAR_AUTH_FAILED_EVENT: &str = "user_data_clear_auth_failed";
const PROFILE_VERIFICATION_RESEND_LIMIT: i64 = 3;
const PROFILE_VERIFICATION_RESEND_WINDOW_MINUTES: i64 = 5;
const MAX_AVATAR_BYTES: usize = 2 * 1024 * 1024;
const FALLBACK_CLIENT_IP: &str = "127.0.0.1";
const AUTH_ALLOWED_CORS_ORIGINS: &[&str] = &["http://localhost:8081", "http://127.0.0.1:8081"];
const BILL_ANALYSER_APP_VERSION: &str = "1.0.0";

type RouteResult<T> = Result<T, Box<Response>>;

pub const AUTH_TOKEN_ROUTE_PATTERNS: &[(&str, &str)] = &[
    ("GET", "/api/auth/methods"),
    ("GET", "/api/profile/credentials"),
    ("POST", "/api/profile/passkeys/start"),
    ("POST", "/api/profile/passkeys/finish"),
    ("POST", "/api/profile/passkeys/remove"),
    ("POST", "/api/auth/passkeys/start"),
    ("POST", "/api/auth/passkeys/finish"),
    ("POST", "/api/auth/tailscale/login"),
    ("POST", "/api/profile/tailscale/bind"),
    ("POST", "/api/profile/tailscale/unbind"),
    ("POST", "/api/auth/tailscale/oidc/start"),
    ("GET", "/api/auth/tailscale/oidc/callback"),
    ("POST", "/api/auth/tailscale/oidc/complete"),
    ("POST", "/api/auth/tailscale/oidc/link"),
    ("POST", "/api/profile/tailscale/oidc/start"),
    ("POST", "/api/profile/tailscale/oidc/unbind"),
    ("POST", "/api/auth/desktop/start"),
    ("POST", "/api/auth/desktop/status"),
    ("POST", "/api/auth/desktop/exchange"),
    ("POST", "/api/auth/desktop/approve"),
    ("GET", "/api/auth/desktop/request"),
    ("GET", "/api/tokens"),
    ("DELETE", "/api/tokens"),
    ("DELETE", "/api/tokens/{token_id}"),
    ("POST", "/api/tokens/api"),
    ("POST", "/api/tokens/mcp"),
    ("POST", "/api/tokens/refresh"),
    ("POST", "/api/auth/login"),
    ("POST", "/api/auth/register"),
    ("GET", "/api/auth/registration-defaults"),
    ("POST", "/api/auth/logout"),
    ("POST", "/api/auth/email/verify"),
    ("POST", "/api/auth/email/resend-verification"),
    ("POST", "/api/auth/password/forgot"),
    ("POST", "/api/auth/password/reset"),
    ("POST", "/api/auth/oauth2/authorize"),
    ("GET", "/api/profile"),
    ("PUT", "/api/profile"),
    ("POST", "/api/profile/avatar"),
    ("DELETE", "/api/profile/avatar"),
    ("POST", "/api/profile/email/resend-verification"),
    ("GET", "/api/profile/cloud-settings"),
    ("PUT", "/api/profile/cloud-settings"),
    ("DELETE", "/api/profile/cloud-settings"),
    ("GET", "/api/profile/external-auths"),
    ("POST", "/api/profile/external-auths/unlink"),
    ("GET", "/api/system/version"),
    ("GET", "/api/data/statistics"),
    ("GET", "/api/data/export.{file_type}"),
    ("POST", "/api/data/clear/transactions"),
    ("POST", "/api/data/clear/all"),
    ("POST", "/api/security/step-up/verify"),
    ("GET", "/api/2fa/status"),
    ("POST", "/api/2fa/verify"),
    ("POST", "/api/2fa/enable/request"),
    ("POST", "/api/2fa/enable/confirm"),
    ("POST", "/api/2fa/disable"),
    ("POST", "/api/2fa/recovery/regenerate"),
    ("POST", "/api/2fa/recovery/verify"),
];

#[tracing::instrument(level = "debug", skip_all)]
pub fn auth_token_runtime_router() -> Router<HttpAppState> {
    Router::new()
        .route("/api/auth/methods", get(credential_methods_handler))
        .route("/api/profile/credentials", get(list_credentials_handler))
        .route(
            "/api/profile/passkeys/start",
            post(passkey_registration_start_handler),
        )
        .route(
            "/api/profile/passkeys/finish",
            post(passkey_registration_finish_handler),
        )
        .route("/api/profile/passkeys/remove", post(passkey_remove_handler))
        .route(
            "/api/auth/passkeys/start",
            post(passkey_authentication_start_handler),
        )
        .route(
            "/api/auth/passkeys/finish",
            post(passkey_authentication_finish_handler),
        )
        .route("/api/auth/tailscale/login", post(tailscale_login_handler))
        .route("/api/profile/tailscale/bind", post(tailscale_bind_handler))
        .route(
            "/api/profile/tailscale/unbind",
            post(tailscale_unbind_handler),
        )
        .route(
            "/api/auth/tailscale/oidc/start",
            post(tailscale_oidc_handlers::login_start),
        )
        .route(
            "/api/auth/tailscale/oidc/callback",
            get(tailscale_oidc_handlers::callback),
        )
        .route(
            "/api/auth/tailscale/oidc/complete",
            post(tailscale_oidc_handlers::complete),
        )
        .route(
            "/api/auth/tailscale/oidc/link",
            post(tailscale_oidc_handlers::link),
        )
        .route(
            "/api/profile/tailscale/oidc/start",
            post(tailscale_oidc_handlers::bind_start),
        )
        .route(
            "/api/profile/tailscale/oidc/unbind",
            post(tailscale_oidc_handlers::unbind),
        )
        .route("/api/auth/desktop/start", post(desktop_start_handler))
        .route("/api/auth/desktop/status", post(desktop_status_handler))
        .route("/api/auth/desktop/exchange", post(desktop_exchange_handler))
        .route("/api/auth/desktop/approve", post(desktop_approve_handler))
        .route("/api/auth/desktop/request", get(desktop_request_handler))
        .route(
            "/api/auth/login",
            post(login_handler).options(login_options_handler),
        )
        .route(
            "/api/auth/register",
            post(register_handler).options(register_options_handler),
        )
        .route(
            "/api/auth/registration-defaults",
            get(registration_defaults_handler).options(auth_options_handler),
        )
        .route(
            "/api/auth/oauth2/authorize",
            post(authorize_oauth2_callback_handler).options(auth_options_handler),
        )
        .route(
            "/api/auth/email/verify",
            post(verify_email_handler).options(auth_options_handler),
        )
        .route(
            "/api/auth/email/resend-verification",
            post(resend_public_verification_email_handler).options(auth_options_handler),
        )
        .route(
            "/api/auth/password/forgot",
            post(forgot_password_handler).options(auth_options_handler),
        )
        .route(
            "/api/auth/password/reset",
            post(reset_password_handler).options(auth_options_handler),
        )
        .route("/api/tokens/api", post(generate_api_token_handler))
        .route("/api/tokens/mcp", post(generate_mcp_token_handler))
        .route("/api/tokens/refresh", post(refresh_token_handler))
        .route("/api/auth/logout", post(logout_handler))
        .route(
            "/api/profile",
            get(get_profile_handler)
                .put(update_profile_handler)
                .options(auth_options_handler),
        )
        .route(
            "/api/profile/avatar",
            post(update_profile_avatar_handler)
                .delete(remove_profile_avatar_handler)
                .options(auth_options_handler),
        )
        .route(
            "/api/profile/email/resend-verification",
            post(resend_profile_verification_email_handler).options(auth_options_handler),
        )
        .route(
            "/api/profile/cloud-settings",
            get(get_profile_cloud_settings_handler)
                .put(update_profile_cloud_settings_handler)
                .delete(delete_profile_cloud_settings_handler)
                .options(auth_options_handler),
        )
        .route(
            "/api/profile/external-auths",
            get(list_profile_external_auths_handler).options(auth_options_handler),
        )
        .route(
            "/api/profile/external-auths/unlink",
            post(unlink_profile_external_auth_handler).options(auth_options_handler),
        )
        .route(
            "/api/system/version",
            get(system_version_handler).options(auth_options_handler),
        )
        .route(
            "/api/data/statistics",
            get(get_user_data_statistics_handler).options(auth_options_handler),
        )
        .route(
            "/api/data/export.:file_type",
            get(export_user_data_handler).options(auth_options_handler),
        )
        .route(
            "/api/data/clear/transactions",
            post(clear_user_transactions_handler).options(auth_options_handler),
        )
        .route(
            "/api/data/clear/all",
            post(clear_all_user_data_handler).options(auth_options_handler),
        )
        .route(
            "/api/security/step-up/verify",
            post(verify_security_step_up_handler).options(auth_options_handler),
        )
        .route(
            "/api/2fa/status",
            get(get_two_factor_status_handler).options(auth_options_handler),
        )
        .route(
            "/api/2fa/verify",
            post(verify_two_factor_login_handler).options(auth_options_handler),
        )
        .route(
            "/api/2fa/enable/request",
            post(request_two_factor_enable_handler).options(auth_options_handler),
        )
        .route(
            "/api/2fa/enable/confirm",
            post(confirm_two_factor_enable_handler).options(auth_options_handler),
        )
        .route(
            "/api/2fa/disable",
            post(disable_two_factor_handler).options(auth_options_handler),
        )
        .route(
            "/api/2fa/recovery/regenerate",
            post(regenerate_two_factor_recovery_codes_handler).options(auth_options_handler),
        )
        .route(
            "/api/2fa/recovery/verify",
            post(verify_two_factor_recovery_login_handler).options(auth_options_handler),
        )
        .route(
            "/api/tokens",
            get(list_tokens_handler).delete(revoke_other_tokens_handler),
        )
        .route("/api/tokens/:token_id", delete(revoke_token_handler))
        .layer(middleware::from_fn(auth_cors_middleware))
}

include!("public_auth_handlers.rs");
include!("desktop_handlers.rs");
include!("server_credential_helpers.rs");
include!("passkey_handlers.rs");
include!("tailscale_handlers.rs");
mod tailscale_oidc_handlers;
pub(crate) mod tailscale_oidc_verify;
include!("profile_data_handlers.rs");
include!("two_factor_handlers.rs");
include!("token_session_handlers.rs");
include!("jwt_totp_helpers.rs");
include!("data_export_helpers.rs");
include!("profile_payload_helpers.rs");
include!("runtime_audit_helpers.rs");

#[cfg(test)]
mod data_export_helper_tests {
    use super::*;

    #[test]
    fn user_data_export_serializes_explicit_amount_cents() {
        let bundle = UserDataExportBundle {
            bills: vec![[
                ("id".to_string(), json!(1)),
                ("date".to_string(), json!("2026-06-12")),
                ("type".to_string(), json!("支出")),
                ("amount_cents".to_string(), json!(-1234)),
                ("main_category".to_string(), json!("餐饮")),
                ("sub_category".to_string(), json!("午餐")),
                ("source_account_id".to_string(), json!(10)),
                ("destination_account_id".to_string(), json!(0)),
                ("counterparty".to_string(), json!("食堂")),
                ("payment_method".to_string(), json!("现金")),
                ("description".to_string(), json!("午餐")),
                ("comment".to_string(), json!("")),
                ("created_at".to_string(), json!("2026-06-12T00:00:00Z")),
                ("updated_at".to_string(), json!("2026-06-12T00:00:00Z")),
            ]
            .into_iter()
            .collect()],
            account_names: BTreeMap::from([(10, "现金账户".to_string())]),
            tag_names_by_bill: BTreeMap::new(),
        };

        let csv = render_user_data_export(&bundle, b',').expect("csv");

        assert!(csv.starts_with("id,date,type,amount_cents,"));
        assert!(csv.contains("1,2026-06-12,支出,-1234,餐饮,午餐,现金账户,"));
        assert!(!csv.starts_with("id,date,type,amount,"));
    }

    #[test]
    fn register_default_package_parser_accepts_only_supported_selectors() {
        assert_eq!(
            register_default_package_from_body(&Map::new()).expect("missing default package"),
            RegisterDefaultSeedPackage::None
        );

        let mut body = Map::new();
        body.insert("defaultPackage".to_string(), Value::Null);
        assert_eq!(
            register_default_package_from_body(&body).expect("null default package"),
            RegisterDefaultSeedPackage::None
        );

        body.insert("defaultPackage".to_string(), json!("none"));
        assert_eq!(
            register_default_package_from_body(&body).expect("none default package"),
            RegisterDefaultSeedPackage::None
        );

        body.insert("defaultPackage".to_string(), json!("standard_daily_v1"));
        assert_eq!(
            register_default_package_from_body(&body).expect("standard package"),
            RegisterDefaultSeedPackage::StandardDailyV1
        );

        for selector in ["standard_accounts_v1", "standard_categories_v1"] {
            body.insert("defaultPackage".to_string(), json!(selector));
            assert_eq!(
                register_default_package_from_body(&body)
                    .unwrap()
                    .package_name(),
                Some(selector)
            );
        }
        body.insert(
            "defaultPackage".to_string(),
            json!("custom-unknown-package"),
        );
        let error = register_default_package_from_body(&body).expect_err("unknown package");
        assert_eq!(error.status, 400);

        body.insert("defaultPackage".to_string(), json!(true));
        let error = register_default_package_from_body(&body).expect_err("non-string package");
        assert_eq!(error.status, 400);
    }

    #[test]
    fn register_default_seed_response_uses_public_camel_case_contract() {
        let summary = RegisterDefaultSeedSummary {
            package: Some("standard_daily_v1".to_string()),
            categories_created: 11,
            categories_skipped: 1,
            rules_created: 22,
            rules_skipped: 2,
            rules_missing_categories: 0,
            accounts_created: 7,
            accounts_skipped: 2,
            account_rules_created: 9,
            account_rules_skipped: 0,
            rules_missing_targets: 0,
        };

        let value = register_default_seed_response(&summary).expect("seed response");

        assert_eq!(value["package"], "standard_daily_v1");
        assert_eq!(value["categoriesCreated"], 11);
        assert_eq!(value["categoriesSkipped"], 1);
        assert_eq!(value["categoryRulesCreated"], 22);
        assert_eq!(value["categoryRulesSkipped"], 2);
        assert_eq!(value["accountsCreated"], 7);
        assert_eq!(value["accountsSkipped"], 2);
        assert_eq!(value["accountRulesCreated"], 9);
        assert_eq!(value["accountRulesSkipped"], 0);
        assert_eq!(value["rulesMissingTargets"], 0);
        assert!(value.get("rulesCreated").is_none());

        assert!(
            register_default_seed_response(&RegisterDefaultSeedSummary::empty(
                RegisterDefaultSeedPackage::None
            ))
            .is_none()
        );
    }
}
