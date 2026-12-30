use crate::{AuthenticatedUser, HttpAppState};
use axum::{
    body::{to_bytes, Body, HttpBody},
    extract::{Path, State},
    http::{header, HeaderValue, Method, Request, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use bill_analyser_db::runtime_cluster::{
    self as repository, OperationAdmission, WriteOperationDraft,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const MAX_GUARDED_BODY: usize = 128 * 1024;
const MAX_RECEIPT_RESPONSE: usize = 256 * 1024;
pub fn runtime_cluster_router() -> Router<HttpAppState> {
    Router::new()
        .route("/api/system/cluster", get(cluster_status_handler))
        .route(
            "/api/system/write-operations",
            get(pending_operations_handler),
        )
        .route(
            "/api/system/write-operations/:operation_key",
            get(write_operation_handler),
        )
        .route(
            "/api/system/write-operations/:operation_key/review",
            post(review_operation_handler),
        )
}

async fn pending_operations_handler(
    State(state): State<HttpAppState>,
    Extension(auth): Extension<AuthenticatedUser>,
) -> Response {
    let Ok(user) = i64::try_from(auth.user_id.get()) else {
        return failure(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            None,
            "not-started",
        );
    };
    let runtime = match state.open_postgres_repository_runtime("write_receipt") {
        Ok(value) => value,
        Err(_) => {
            return failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "receipt_unavailable",
                None,
                "pending",
            )
        }
    };
    match repository::pending_write_operations(runtime.pool(), user).await {
        Ok(keys) => (StatusCode::OK, Json(json!({"success":true,"result":keys}))).into_response(),
        Err(_) => failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "receipt_unavailable",
            None,
            "pending",
        ),
    }
}
async fn review_operation_handler(
    State(state): State<HttpAppState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path(key): Path<String>,
) -> Response {
    if !valid_operation_key(&key) {
        return failure(
            StatusCode::BAD_REQUEST,
            "invalid_operation_key",
            None,
            "not-started",
        );
    }
    let Ok(user) = i64::try_from(auth.user_id.get()) else {
        return failure(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            None,
            "not-started",
        );
    };
    let runtime = match state.open_postgres_repository_runtime("write_receipt") {
        Ok(value) => value,
        Err(_) => {
            return failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "receipt_unavailable",
                Some(&key),
                "pending",
            )
        }
    };
    match repository::review_write_operation(runtime.pool(), user, &key).await {
        Ok(true) => (StatusCode::OK, Json(json!({"success":true,"result":true}))).into_response(),
        Ok(false) => failure(
            StatusCode::NOT_FOUND,
            "write_operation_not_found",
            Some(&key),
            "not-found",
        ),
        Err(_) => failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "receipt_unavailable",
            Some(&key),
            "pending",
        ),
    }
}
fn failure(status: StatusCode, code: &str, key: Option<&str>, outcome: &'static str) -> Response {
    let mut response=(status,Json(json!({"success":false,"error":{"code":code},"message":code,"operationKey":key,"outcome":outcome}))).into_response();
    response
        .headers_mut()
        .insert("x-bill-operation-state", HeaderValue::from_static(outcome));
    response
}
fn valid_operation_key(key: &str) -> bool {
    (16..=96).contains(&key.len())
        && key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriteReceiptPaths {
    roots: Vec<String>,
    excluded_prefixes: Vec<String>,
}

static WRITE_RECEIPT_PATHS: std::sync::LazyLock<WriteReceiptPaths> =
    std::sync::LazyLock::new(|| {
        let paths: WriteReceiptPaths =
            serde_json::from_str(include_str!("../../contracts/write-receipt-paths.json"))
                .expect("invalid embedded write receipt path contract");
        assert!(
            !paths.roots.is_empty()
                && paths
                    .roots
                    .iter()
                    .chain(&paths.excluded_prefixes)
                    .all(|path| path.starts_with("/api/") && !path.ends_with('/')),
            "invalid path in embedded write receipt contract"
        );
        paths
    });

pub fn guarded_json_write_path(path: &str) -> bool {
    let paths = &*WRITE_RECEIPT_PATHS;
    !paths
        .excluded_prefixes
        .iter()
        .any(|prefix| path.starts_with(prefix))
        && paths.roots.iter().any(|root| {
            path == root
                || path
                    .strip_prefix(root)
                    .is_some_and(|tail| tail.starts_with('/'))
        })
}

async fn cluster_status_handler(State(state): State<HttpAppState>) -> Response {
    let runtime = match state.open_postgres_repository_runtime("cluster") {
        Ok(value) => value,
        Err(_) => {
            return failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "cluster_unavailable",
                None,
                "not-started",
            )
        }
    };
    match repository::read_cluster_state(runtime.pool()).await {
        Ok(cluster) => {
            let writable =
                repository::cluster_node_writable(&cluster, state.config.node_id.as_deref());
            let role = if cluster.in_recovery {
                "standby"
            } else if writable {
                "primary"
            } else {
                "fenced"
            };
            (StatusCode::OK,Json(json!({"success":true,"result":{"ledgerId":cluster.ledger_id,"nodeId":state.config.node_id,"managed":cluster.managed,"activeNodeId":cluster.active_node_id,"epoch":cluster.epoch,"inRecovery":cluster.in_recovery,"writable":writable,"role":role,"publicOrigin":state.config.public_base_url,"automaticPromotion":false}}))).into_response()
        }
        Err(_) => failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "cluster_unavailable",
            None,
            "not-started",
        ),
    }
}
async fn write_operation_handler(
    State(state): State<HttpAppState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Path(key): Path<String>,
) -> Response {
    if !valid_operation_key(&key) {
        return failure(
            StatusCode::BAD_REQUEST,
            "invalid_operation_key",
            None,
            "not-started",
        );
    }
    let Ok(user) = i64::try_from(auth.user_id.get()) else {
        return failure(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            None,
            "not-started",
        );
    };
    let runtime = match state.open_postgres_repository_runtime("write_receipt") {
        Ok(value) => value,
        Err(_) => {
            return failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "receipt_unavailable",
                Some(&key),
                "pending",
            )
        }
    };
    match repository::read_write_operation(runtime.pool(), user, &key).await {
        Ok(value) => {
            let outcome = match value.as_ref() {
                None => "not-found",
                Some(row) if row.status_code.is_some() => "completed",
                Some(_) => "pending",
            };
            let reviewed = value.as_ref().is_some_and(|row| row.reviewed);
            let summary = value.map(
                |row| json!({"method":row.method,"path":row.path,"statusCode":row.status_code}),
            );
            let mut response = (
                StatusCode::OK,
                Json(json!({
                    "success": true,
                    "result": {
                        "operationKey": key,
                        "state": outcome,
                        "reviewed": reviewed,
                        "receipt": summary
                    }
                })),
            )
                .into_response();
            response
                .headers_mut()
                .insert("x-bill-operation-state", HeaderValue::from_static(outcome));
            response
        }
        Err(_) => failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "receipt_unavailable",
            Some(&key),
            "pending",
        ),
    }
}

/// Admission fencing and optional bounded JSON receipts; never retries a handler.
/// An interrupted pending receipt remains unknown rather than becoming a new write.
pub async fn write_guard_middleware(
    State(state): State<HttpAppState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    if matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    ) {
        return next.run(request).await;
    }
    let runtime = match state.open_postgres_repository_runtime("write_guard") {
        Ok(value) => value,
        Err(_) => {
            return failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "write_guard_unavailable",
                None,
                "not-started",
            )
        }
    };
    let cluster = match repository::read_cluster_state(runtime.pool()).await {
        Ok(value) => value,
        Err(_) => {
            return failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "write_guard_unavailable",
                None,
                "not-started",
            )
        }
    };
    if !repository::cluster_node_writable(&cluster, state.config.node_id.as_deref()) {
        return failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "node_not_writable",
            None,
            "not-started",
        );
    }
    let is_json = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(';')
                .next()
                .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"))
        });
    if !is_json || !guarded_json_write_path(request.uri().path()) {
        return next.run(request).await;
    }
    let Some(key) = request
        .headers()
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
    else {
        return next.run(request).await;
    };
    if !valid_operation_key(&key) {
        return failure(
            StatusCode::BAD_REQUEST,
            "invalid_operation_key",
            None,
            "not-started",
        );
    }
    let Some(user) = request
        .extensions()
        .get::<AuthenticatedUser>()
        .and_then(|auth| i64::try_from(auth.user_id.get()).ok())
    else {
        return failure(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            None,
            "not-started",
        );
    };
    let method = request.method().to_string();
    let path = request.uri().to_string();
    let (parts, body) = request.into_parts();
    let body = match to_bytes(body, MAX_GUARDED_BODY).await {
        Ok(value) => value,
        Err(_) => {
            return failure(
                StatusCode::PAYLOAD_TOO_LARGE,
                "guarded_write_too_large",
                Some(&key),
                "not-started",
            )
        }
    };
    let mut hash = Sha256::new();
    hash.update(method.as_bytes());
    hash.update(b"\n");
    hash.update(path.as_bytes());
    hash.update(b"\n");
    hash.update(&body);
    let fingerprint = format!("{:x}", hash.finalize());
    match repository::begin_write_operation(
        runtime.pool(),
        &WriteOperationDraft {
            user_id: user,
            key: &key,
            fingerprint: &fingerprint,
            method: &method,
            path: &path,
        },
    )
    .await
    {
        Ok(OperationAdmission::Fresh) => {}
        Ok(OperationAdmission::Existing(receipt)) => {
            if let (Some(status), Some(body)) = (receipt.status_code, receipt.response) {
                let status = StatusCode::from_u16(status as u16)
                    .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
                let mut response = (status, Json(body)).into_response();
                response.headers_mut().insert(
                    "x-bill-operation-state",
                    HeaderValue::from_static("completed"),
                );
                return response;
            }
            return failure(
                StatusCode::CONFLICT,
                "write_result_requires_review",
                Some(&key),
                "pending",
            );
        }
        Err(bill_analyser_db::DbError::InvalidOperation(_)) => {
            return failure(
                StatusCode::CONFLICT,
                "operation_key_conflict",
                Some(&key),
                "not-started",
            )
        }
        Err(_) => {
            return failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "write_receipt_unavailable",
                Some(&key),
                "not-started",
            )
        }
    }
    let response = next.run(Request::from_parts(parts, Body::from(body))).await;
    let status = response.status();
    if response
        .body()
        .size_hint()
        .upper()
        .is_none_or(|size| size > MAX_RECEIPT_RESPONSE as u64)
    {
        if repository::complete_write_operation(
            runtime.pool(),
            user,
            &key,
            i32::from(status.as_u16()),
            None,
        )
        .await
        .is_err()
        {
            return failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "write_outcome_unknown",
                Some(&key),
                "pending",
            );
        }
        return response;
    }
    let (parts, body) = response.into_parts();
    let body = match to_bytes(body, MAX_RECEIPT_RESPONSE).await {
        Ok(value) => value,
        Err(_) => {
            return failure(
                StatusCode::SERVICE_UNAVAILABLE,
                "write_outcome_unknown",
                Some(&key),
                "pending",
            )
        }
    };
    let value = serde_json::from_slice::<Value>(&body).ok();
    if repository::complete_write_operation(
        runtime.pool(),
        user,
        &key,
        i32::from(status.as_u16()),
        value.as_ref(),
    )
    .await
    .is_err()
    {
        return failure(
            StatusCode::SERVICE_UNAVAILABLE,
            "write_outcome_unknown",
            Some(&key),
            "pending",
        );
    }
    let mut response = Response::from_parts(parts, Body::from(body));
    response.headers_mut().insert(
        "x-bill-operation-state",
        HeaderValue::from_static("completed"),
    );
    response
}
