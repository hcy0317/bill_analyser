async fn run_import_recovery_activity(
    state: &HttpAppState,
    user_id: UserId,
    session_id: Option<&str>,
    kind: &str,
    work: impl std::future::Future<Output = Response>,
) -> Response {
    let Some(session_id) = session_id else {
        return work.await;
    };
    let runtime = match open_runtime(state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };
    let token = match bill_analyser_db::import_staging::begin_import_recovery_activity(
        runtime.pool(),
        session_id,
        user_id,
        kind,
    ) {
        Ok(token) => token,
        Err(DbError::InvalidOperation(message)) if message == "import session not found" => {
            return route_response(import_session_not_found_response());
        }
        Err(error) => return route_response(db_error_response(error)),
    };
    // No cleanup on future cancellation: the durable marker must fail closed
    // after an interrupted provider call or process restart.
    let response = work.await;
    match bill_analyser_db::import_staging::finish_import_recovery_activity(
        runtime.pool(),
        session_id,
        user_id,
        &token,
    ) {
        Ok(()) => response,
        Err(error) => route_response(db_error_response(error)),
    }
}
