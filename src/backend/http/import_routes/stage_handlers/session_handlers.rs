#[tracing::instrument(level = "debug", skip_all)]
pub async fn import_session_runtime_handler(
    State(state): State<HttpAppState>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    #[cfg(not(coverage))]
    tracing::debug!(domain = "import_parser", operation = "import_session_runtime_handler", "business operation entered");
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(user_id) => user_id,
        Err(response) => return route_response(response),
    };
    let runtime = match open_runtime(&state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };
    if let Err(response) = init_import_runtime_schema(&runtime) {
        return route_response(response);
    }
    match load_import_session_summary(&runtime, &session_id, user_id) {
        Ok(Some(session)) => route_response(import_session_success(session)),
        Ok(None) => route_response(import_session_not_found_response()),
        Err(error) => route_response(db_error_response(error)),
    }
}

fn load_import_session_summary(
    runtime: &ImportRuntime,
    session_id: &str,
    user_id: UserId,
) -> Result<Option<ImportSessionSummary>, DbError> {
    get_import_session(runtime.connection(), session_id, user_id)
        .map(|session| session.map(import_session_summary))
}

fn import_session_summary(session: ImportSessionRow) -> ImportSessionSummary {
    let session_version = session.session_version();
    ImportSessionSummary {
        session_id: session.session_id,
        session_version,
        status: session.status,
        created_at: session.created_at,
        parsed_count: non_negative_usize(session.total_parsed),
        preview_count: non_negative_usize(session.total_preview),
        file_paths: json!([]),
    }
}

#[tracing::instrument(level = "debug", skip_all)]
pub async fn import_sessions_recovery_runtime_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
) -> Response {
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(user_id) => user_id,
        Err(response) => return route_response(response),
    };
    let runtime = match open_runtime(&state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };
    if let Err(response) = init_import_runtime_schema(&runtime) {
        return route_response(response);
    }
    match list_recoverable_import_sessions(runtime.connection(), user_id) {
        Ok(sessions) => route_response(import_v2_data_response(
            sessions
                .into_iter()
                .map(import_session_summary)
                .collect::<Vec<_>>(),
        )),
        Err(error) => route_response(db_error_response(error)),
    }
}

pub async fn import_session_creation_plan_runtime_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
) -> Response {
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(user_id) => user_id,
        Err(response) => return route_response(response),
    };
    let runtime = match open_runtime(&state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };
    match bill_analyser_db::import_staging::import_recovery_creation_plan(runtime.pool(), user_id) {
        Ok(plan) => route_response(import_v2_data_response(plan)),
        Err(error) => route_response(db_error_response(error)),
    }
}

#[tracing::instrument(level = "debug", skip_all)]
pub async fn import_session_cancel_runtime_handler(
    State(state): State<HttpAppState>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    #[cfg(not(coverage))]
    tracing::debug!(domain = "import_parser", operation = "import_session_cancel_runtime_handler", "business operation entered");
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(user_id) => user_id,
        Err(response) => return route_response(response),
    };
    let mut runtime = match open_runtime(&state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };
    if let Err(response) = init_import_runtime_schema(&runtime) {
        return route_response(response);
    }
    match get_import_session(runtime.connection(), &session_id, user_id) {
        Ok(Some(_)) => match clear_session_data(runtime.connection_mut(), &session_id, user_id) {
            Ok(_) => route_response(import_session_cancel_success_response()),
            Err(error) => route_response(db_error_response(error)),
        },
        Ok(None) => route_response(import_session_cancel_missing_response()),
        Err(error) => route_response(db_error_response(error)),
    }
}
