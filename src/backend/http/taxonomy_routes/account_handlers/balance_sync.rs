#[tracing::instrument(level = "debug", skip_all)]
// 中文说明：账户余额同步入口，重新按账单流水计算账户余额并返回差异明细。
async fn sync_account_balances_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
) -> Response {
    #[cfg(not(coverage))]
    tracing::info!(domain = "taxonomy", operation = "sync_account_balances_handler", "business operation entered");
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let runtime = match open_postgres_runtime(&state, "taxonomy accounts") {
        Ok(value) => value,
        Err(response) => return *response,
    };

    match sync_all_postgres_account_balances(runtime.pool(), db_user_id(user_id)).await {
        Ok(result) => success_result(
            StatusCode::OK,
            format_sync_account_balances_response(result),
        ),
        Err(error) => balance_rebuild_error_response(error),
    }
}

fn balance_rebuild_error_response(error: bill_analyser_db::DbError) -> Response {
    if error.is_ledger_snapshot_conflict() {
        return json_response(StatusCode::CONFLICT, json!({
            "success": false,
            "code": "ACCOUNT_BALANCE_SNAPSHOT_CONFLICT",
            "error": "Concurrent ledger changes prevented this operation; no changes were committed. Refresh and retry."
        }));
    }
    if let bill_analyser_db::DbError::InvalidOperation(message) = error {
        return error_response(StatusCode::UNPROCESSABLE_ENTITY, message);
    }
    db_error_response()
}
