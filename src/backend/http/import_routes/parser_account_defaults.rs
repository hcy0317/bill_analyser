use axum::{
    body::Bytes,
    extract::{rejection::BytesRejection, State},
    http::HeaderMap,
    response::Response,
};
use bill_analyser_db::{
    app_settings::{load_postgres_parser_default_accounts, store_postgres_parser_default_account},
    DbError,
};
use bill_analyser_parsers::{find_dedicated_parser_info, parser_registry, ParserInfo};
use serde::{Deserialize, Serialize};

use super::{
    db_error_response, import_v2_data_response, import_v2_error_response, open_postgres_runtime,
    route_response, user_id_from_headers, user_id_i64_value, HttpAppState,
};

// The untagged struct variant accepts an object, not a positional array.
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum ParserAccountDefaultUpdate {
    Update {
        parser_id: String,
        // The key is required even though its value may be null (clear).
        #[serde(deserialize_with = "Deserialize::deserialize")]
        source_account_id: Option<i64>,
    },
}

#[derive(Serialize)]
struct ParserAccountDefault {
    parser_id: &'static str,
    name: &'static str,
    source_account_id: Option<i64>,
}

impl ParserAccountDefault {
    fn new(parser: &ParserInfo, source_account_id: Option<i64>) -> Self {
        Self {
            parser_id: parser.id,
            name: parser.name,
            source_account_id,
        }
    }
}

#[tracing::instrument(level = "debug", skip_all)]
#[allow(clippy::result_large_err)] // Axum handlers return this response directly on auth or validation failure.
pub(super) async fn get_parser_account_defaults(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let user_id = user_id_from_headers(&headers, &state.config)
        .and_then(user_id_i64_value)
        .map_err(route_response)?;
    let runtime = open_postgres_runtime(&state).map_err(route_response)?;
    let defaults = load_postgres_parser_default_accounts(runtime.pool(), user_id)
        .await
        .map_err(|error| route_response(db_error_response(error)))?;
    let data = parser_registry()
        .iter()
        .map(|parser| ParserAccountDefault::new(parser, defaults.get(parser.id).copied()))
        .collect::<Vec<_>>();
    Ok(route_response(import_v2_data_response(data)))
}

#[tracing::instrument(level = "debug", skip_all)]
#[allow(clippy::result_large_err)] // Axum handlers return this response directly on auth or validation failure.
pub(super) async fn put_parser_account_default(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Result<Response, Response> {
    let user_id = user_id_from_headers(&headers, &state.config)
        .and_then(user_id_i64_value)
        .map_err(route_response)?;
    // Unlike Axum 0.7's Json extractor, from_slice rejects trailing data.
    let ParserAccountDefaultUpdate::Update {
        parser_id,
        source_account_id,
    } = body
        .ok()
        .and_then(|body| serde_json::from_slice(&body).ok())
        .ok_or_else(|| {
            route_response(import_v2_error_response(
                400,
                "Expected parser_id and an explicit source_account_id (positive integer or null)",
            ))
        })?;
    let parser = find_dedicated_parser_info(&parser_id).ok_or_else(|| {
        route_response(import_v2_error_response(400, "Invalid dedicated parser_id"))
    })?;
    if source_account_id.is_some_and(|id| id <= 0) {
        return Err(route_response(import_v2_error_response(
            400,
            "source_account_id must be a positive integer or null",
        )));
    }
    let runtime = open_postgres_runtime(&state).map_err(route_response)?;
    store_postgres_parser_default_account(runtime.pool(), user_id, parser.id, source_account_id)
        .await
        .map_err(|error| match error {
            DbError::InvalidOperation(_) => route_response(import_v2_error_response(
                400,
                "source_account_id must identify an active account owned by the current user",
            )),
            error => route_response(db_error_response(error)),
        })?;
    Ok(route_response(import_v2_data_response(
        ParserAccountDefault::new(parser, source_account_id),
    )))
}
