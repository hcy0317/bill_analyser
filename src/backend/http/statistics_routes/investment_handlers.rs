use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{delete, get, post, put},
    Json, Router,
};
use bill_analyser_core::UserId;
use bill_analyser_db::{investment::*, PostgresRepositoryRuntime};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::query::timezone_offset_minutes;
use super::response::{
    error_response, open_postgres_runtime, success_result, user_id_from_headers, RouteResult,
};
use crate::state::HttpAppState;

pub(super) fn investment_runtime_router() -> Router<HttpAppState> {
    Router::new()
        .route("/api/statistics/investment-scopes", get(list).post(create))
        .route(
            "/api/statistics/investment-scopes/:scope_id",
            delete(remove_scope),
        )
        .route(
            "/api/statistics/investment-scopes/:scope_id/report",
            get(report),
        )
        .route(
            "/api/statistics/investment-scopes/:scope_id/snapshots",
            put(save_snapshot),
        )
        .route(
            "/api/statistics/investment-scopes/:scope_id/snapshots/:as_of_time",
            delete(remove_snapshot),
        )
        .route(
            "/api/statistics/investment-scopes/:scope_id/fees/:bill_id",
            put(save_fee).delete(remove_fee),
        )
        .route(
            "/api/statistics/investment-scopes/:scope_id/close",
            post(close),
        )
        .route(
            "/api/statistics/investment-scopes/:scope_id/reopen",
            post(reopen),
        )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReportQuery {
    start_time: Option<i64>,
    end_time: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Version {
    expected_version: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FeeRequest {
    expected_version: i64,
    already_included: bool,
}

fn context(
    state: &HttpAppState,
    headers: &HeaderMap,
) -> RouteResult<(UserId, PostgresRepositoryRuntime)> {
    Ok((
        user_id_from_headers(headers, &state.config)?,
        open_postgres_runtime(state)?,
    ))
}

fn respond<T: Serialize>(result: InvestmentResult<T>, success: StatusCode) -> Response {
    match result {
        Ok(result) => success_result(success, json!(result)),
        Err(InvestmentError::NotFound) => {
            error_response(StatusCode::NOT_FOUND, "Investment record not found")
        }
        Err(InvestmentError::Conflict) => error_response(
            StatusCode::CONFLICT,
            "Investment record changed; reload before retrying",
        ),
        Err(InvestmentError::Invalid(message)) => error_response(StatusCode::BAD_REQUEST, message),
        Err(InvestmentError::Contract(error)) => {
            error_response(StatusCode::BAD_REQUEST, error.to_string())
        }
        Err(InvestmentError::Database(_)) => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Investment data could not be read or saved",
        ),
    }
}

async fn list(State(state): State<HttpAppState>, headers: HeaderMap) -> Response {
    let (user, runtime) = match context(&state, &headers) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    respond(
        list_investment_scopes(runtime.pool(), user).await,
        StatusCode::OK,
    )
}

async fn create(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Json(draft): Json<InvestmentScopeDraft>,
) -> Response {
    let (user, runtime) = match context(&state, &headers) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    respond(
        create_investment_scope(runtime.pool(), user, &draft).await,
        StatusCode::CREATED,
    )
}

async fn report(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(query): Query<ReportQuery>,
) -> Response {
    let (user, runtime) = match context(&state, &headers) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    let utc_offset_minutes = match timezone_offset_minutes(&headers, None) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    respond(
        get_investment_report_with_offset(
            runtime.pool(),
            user,
            id,
            query.start_time,
            query.end_time,
            utc_offset_minutes,
        )
        .await,
        StatusCode::OK,
    )
}

async fn save_snapshot(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(draft): Json<InvestmentSnapshotDraft>,
) -> Response {
    let (user, runtime) = match context(&state, &headers) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    respond(
        put_investment_snapshot(runtime.pool(), user, id, &draft).await,
        StatusCode::OK,
    )
}

async fn remove_scope(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(version): Query<Version>,
) -> Response {
    let (user, runtime) = match context(&state, &headers) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    respond(
        delete_investment_scope(runtime.pool(), user, id, version.expected_version).await,
        StatusCode::OK,
    )
}

async fn remove_snapshot(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Path((id, time)): Path<(i64, i64)>,
    Query(version): Query<Version>,
) -> Response {
    let (user, runtime) = match context(&state, &headers) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    respond(
        delete_investment_snapshot(runtime.pool(), user, id, time, version.expected_version).await,
        StatusCode::OK,
    )
}

async fn save_fee(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Path((id, bill)): Path<(i64, i64)>,
    Json(draft): Json<FeeRequest>,
) -> Response {
    let (user, runtime) = match context(&state, &headers) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    respond(
        set_investment_fee(
            runtime.pool(),
            user,
            id,
            bill,
            draft.already_included,
            draft.expected_version,
        )
        .await,
        StatusCode::OK,
    )
}

async fn remove_fee(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Path((id, bill)): Path<(i64, i64)>,
    Query(version): Query<Version>,
) -> Response {
    let (user, runtime) = match context(&state, &headers) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    respond(
        remove_investment_fee(runtime.pool(), user, id, bill, version.expected_version).await,
        StatusCode::OK,
    )
}

async fn close(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(draft): Json<InvestmentCloseRequest>,
) -> Response {
    let (user, runtime) = match context(&state, &headers) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    let utc_offset_minutes = match timezone_offset_minutes(&headers, None) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    respond(
        close_investment_scope_with_offset(runtime.pool(), user, id, &draft, utc_offset_minutes)
            .await,
        StatusCode::OK,
    )
}

async fn reopen(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(version): Json<Version>,
) -> Response {
    let (user, runtime) = match context(&state, &headers) {
        Ok(value) => value,
        Err(error) => return *error,
    };
    respond(
        reopen_investment_scope(runtime.pool(), user, id, version.expected_version).await,
        StatusCode::OK,
    )
}
