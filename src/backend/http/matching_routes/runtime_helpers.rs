fn open_postgres_runtime(
    state: &HttpAppState,
    label: &'static str,
) -> RouteResult<PostgresRepositoryRuntime> {
    crate::route_context::open_postgres_runtime(state, label, error_response).map_err(Box::new)
}

fn user_id_from_headers(headers: &HeaderMap, config: &HttpShellConfig) -> RouteResult<UserId> {
    crate::route_context::resolve_authenticated_user_id(headers, config, message_response)
        .map_err(Box::new)
}

fn required_date(value: Option<&str>, name: &str) -> RouteResult<NaiveDate> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Err(Box::new(message_response(
            StatusCode::BAD_REQUEST,
            "start_date and end_date are required",
        )));
    };
    NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|_| {
        Box::new(message_response(
            StatusCode::BAD_REQUEST,
            format!("{name} must use YYYY-MM-DD format"),
        ))
    })
}

#[tracing::instrument(level = "debug", skip_all)]
fn parse_limit(value: Option<&str>) -> RouteResult<usize> {
    let limit = match value.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => value.parse::<usize>().map_err(|error| {
            Box::new(message_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                error.to_string(),
            ))
        })?,
        None => 200,
    };
    Ok(limit.min(1000))
}

#[tracing::instrument(level = "debug", skip_all)]
fn parse_offset(value: Option<&str>) -> RouteResult<usize> {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => value.parse::<usize>().map_err(|error| {
            Box::new(message_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                error.to_string(),
            ))
        }),
        None => Ok(0),
    }
}
