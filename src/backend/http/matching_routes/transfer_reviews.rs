async fn matching_candidate_action_response(
    state: &HttpAppState, headers: &HeaderMap, candidate_id: String,
    action: &str, payload: Option<Json<Value>>,
) -> Response {
    let descriptor = bill_analyser_core::matching::parse_matching_candidate_id(&candidate_id);
    let Some(descriptor) = descriptor.filter(|value| value.scope == "bill" && value.kind == "transfer") else {
        return preview_matching_candidate_action_response(state, headers, candidate_id, action, payload);
    };
    let user = match user_id_from_headers(headers, &state.config) {
        Ok(user) => user,
        Err(response) => return *response,
    };
    if !matches!(action, "accept" | "reject" | "clear") {
        return error_response(StatusCode::BAD_REQUEST, "Invalid transfer review");
    }
    let value = payload.map(|value| value.0).unwrap_or_else(|| json!({}));
    if !value.is_object() {
        return error_response(StatusCode::BAD_REQUEST, "Invalid request");
    }
    let (Some(bill_id), Some(candidate_bill_id)) = (descriptor.bill_id, descriptor.candidate_bill_id) else {
        return error_response(StatusCode::BAD_REQUEST, "Invalid matching candidate");
    };
    if action == "clear" {
        let expected = match value.get("expectedTransferState").filter(|value| !value.is_null()) {
            Some(raw) => match serde_json::from_value::<bill_analyser_db::matching::TransferCandidateVersions>(raw.clone()) {
                Ok(expected) if expected.is_valid() => Some(expected),
                _ => return error_response(StatusCode::BAD_REQUEST, "Invalid transfer candidate versions"),
            },
            None => None,
        };
        let expected_suppression_id = match value.get("expectedSuppressionId").filter(|value| !value.is_null()) {
            Some(raw) => match raw.as_i64().filter(|id| *id > 0) {
                Some(id) => Some(id),
                None => return error_response(StatusCode::BAD_REQUEST, "Invalid transfer suppression identity"),
            },
            None => None,
        };
        let runtime = match open_postgres_runtime(state, "matching") {
            Ok(runtime) => runtime,
            Err(response) => return *response,
        };
        return match bill_analyser_db::matching::clear_postgres_transfer_candidate_suppression(
            runtime.pool(),
            user,
            bill_id,
            candidate_bill_id,
            expected.as_ref(),
            expected_suppression_id,
        )
        .await
        {
            Ok(result) => success_data(StatusCode::OK, result),
            Err(MatchingRuntimeError::Db(error)) => {
                tracing::error!(error = %error, "formal transfer suppression clear failed");
                error_response(StatusCode::INTERNAL_SERVER_ERROR, "Transfer review failed")
            }
            Err(MatchingRuntimeError::Conflict(message)) => json_response(
                StatusCode::CONFLICT,
                json!({
                    "success": false, "error": message, "code": "TRANSFER_CANDIDATE_STATE_CONFLICT"
                }),
            ),
            Err(error) => matching_error_response(error),
        };
    }
    let Some(expected) = value.get("expectedTransferState").filter(|value| !value.is_null()) else {
        return json_response(StatusCode::PRECONDITION_REQUIRED,json!({
            "success":false,"error":"Transfer candidate versions are required",
            "code":"TRANSFER_CANDIDATE_VERSION_REQUIRED"
        }));
    };
    let expected = match serde_json::from_value::<bill_analyser_db::matching::TransferCandidateVersions>(expected.clone()) {
        Ok(expected) if expected.is_valid() => expected,
        _ => return error_response(StatusCode::BAD_REQUEST, "Invalid transfer candidate versions"),
    };
    let runtime = match open_postgres_runtime(state, "matching") {
        Ok(runtime) => runtime,
        Err(response) => return *response,
    };
    match bill_analyser_db::matching::review_postgres_transfer_candidate(
        runtime.pool(),user,bill_id,candidate_bill_id,action,&expected,
    ).await {
        Ok(result) => success_data(StatusCode::OK,result),
        Err(MatchingRuntimeError::Db(error)) => {
            tracing::error!(error = %error, "formal transfer review failed");
            error_response(StatusCode::INTERNAL_SERVER_ERROR,"Transfer review failed")
        }
        Err(MatchingRuntimeError::Conflict(message)) => json_response(StatusCode::CONFLICT,json!({
            "success":false,"error":message,"code":"TRANSFER_CANDIDATE_STATE_CONFLICT"
        })),
        Err(error) => matching_error_response(error),
    }
}
