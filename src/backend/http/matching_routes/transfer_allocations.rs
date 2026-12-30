async fn transfer_allocation_context_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Path(bill_id): Path<i64>,
) -> Response {
    let user = match user_id_from_headers(&headers, &state.config) {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let runtime = match open_postgres_runtime(&state, "matching") {
        Ok(runtime) => runtime,
        Err(response) => return *response,
    };
    transfer_allocation_result(
        bill_analyser_db::matching::query_postgres_transfer_allocation_context(
            runtime.pool(),
            user,
            bill_id,
        )
        .await,
    )
}

async fn accept_transfer_allocation_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    payload: Option<Json<Value>>,
) -> Response {
    let user = match user_id_from_headers(&headers, &state.config) {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let request = match serde_json::from_value::<
        bill_analyser_db::matching::TransferAllocationCommand,
    >(payload.map(|payload| payload.0).unwrap_or(Value::Null))
    {
        Ok(request) => request,
        Err(_) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                "Invalid transfer allocation request",
            )
        }
    };
    let runtime = match open_postgres_runtime(&state, "matching") {
        Ok(runtime) => runtime,
        Err(response) => return *response,
    };
    transfer_allocation_result(
        bill_analyser_db::matching::accept_postgres_transfer_allocation(
            runtime.pool(),
            user,
            &request,
        )
        .await,
    )
}

async fn revoke_transfer_allocation_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Path(group_id): Path<i64>,
    payload: Option<Json<Value>>,
) -> Response {
    let user = match user_id_from_headers(&headers, &state.config) {
        Ok(user) => user,
        Err(response) => return *response,
    };
    let payload = payload
        .map(|payload| payload.0)
        .unwrap_or_else(|| json!({}));
    if !payload.is_object() {
        return error_response(
            StatusCode::BAD_REQUEST,
            "Invalid transfer allocation request",
        );
    }
    if payload
        .get("expectedGroupVersion")
        .is_none_or(Value::is_null)
    {
        return json_response(
            StatusCode::PRECONDITION_REQUIRED,
            json!({"success":false,"error":"Allocation version is required","code":"TRANSFER_ALLOCATION_VERSION_REQUIRED"}),
        );
    }
    let Some(version) = payload["expectedGroupVersion"]
        .as_i64()
        .filter(|version| *version > 0)
    else {
        return error_response(
            StatusCode::BAD_REQUEST,
            "Invalid transfer allocation version",
        );
    };
    let runtime = match open_postgres_runtime(&state, "matching") {
        Ok(runtime) => runtime,
        Err(response) => return *response,
    };
    transfer_allocation_result(
        bill_analyser_db::matching::revoke_postgres_transfer_allocation(
            runtime.pool(),
            user,
            group_id,
            version,
        )
        .await,
    )
}

fn transfer_allocation_result(
    result: bill_analyser_db::matching::MatchingResult<Value>,
) -> Response {
    match result {
        Ok(value) => success_data(StatusCode::OK, value),
        Err(MatchingRuntimeError::Conflict(message)) => json_response(
            StatusCode::CONFLICT,
            json!({"success":false,"error":message,"code":"TRANSFER_ALLOCATION_STATE_CONFLICT"}),
        ),
        Err(MatchingRuntimeError::Db(error)) => {
            tracing::error!(error=%error,"transfer allocation operation failed");
            error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Transfer allocation operation failed",
            )
        }
        Err(error) => matching_error_response(error),
    }
}
