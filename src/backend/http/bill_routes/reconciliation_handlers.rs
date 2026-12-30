// 中文导读：HTTP 运行态层，负责 Axum 路由、认证上下文、请求 DTO 解析和前端当前响应投影。
// 维护重点：handler 只编排请求到 core/db 的调用，复杂 SQL、事务和跨表规则应下沉到 repository 或业务合同层。
// 不变式：所有 /api/... 路由保持 Rust-only 主链、user-scope 校验和既有 success/data 或 success/result envelope。

#[tracing::instrument(level = "debug", skip_all)]
async fn reconciliation_statements_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Query(query): Query<ReconciliationStatementsQuery>,
) -> Response {
    #[cfg(not(coverage))]
    tracing::info!(domain = "bills", operation = "reconciliation_statements_handler", "business operation entered");
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let params = match parse_reconciliation_query(
        query.account_id.as_deref(),
        query.start_time,
        query.end_time,
        query.category_ids.as_deref(),
        query.transaction_type,
        query.keyword.as_deref(),
    ) {
        Ok(value) => value,
        Err(error) => return reconciliation_query_error_response(error),
    };

    let runtime = match open_postgres_runtime(&state, "bills") {
        Ok(value) => value,
        Err(response) => return *response,
    };
    match reconciliation_statement_payload_postgres(runtime.pool(), user_id, &params).await {
        Ok(Some(result)) => success_result(StatusCode::OK, result),
        Ok(None) => not_found("Account not found"),
        Err(error) => reconciliation_internal_error_response(
            "reconciliation_statement_payload_postgres",
            error,
        ),
    }
}

fn reconciliation_query_error_response(error: RuntimeError) -> Response {
    match error.code {
        ErrorCode::InvalidInput => bad_request(error.message),
        ErrorCode::SerializationError | ErrorCode::InternalError => {
            reconciliation_internal_error_response("parse_reconciliation_query", error)
        }
    }
}

fn reconciliation_internal_error_response(
    operation: &'static str,
    error: impl std::fmt::Display,
) -> Response {
    json_response(
        StatusCode::INTERNAL_SERVER_ERROR,
        json!({
            "success": false,
            "error": bill_internal_error_public_message(
                BillInternalErrorKind::Reconciliation,
                operation,
                error,
            ),
            "message": "Failed to retrieve reconciliation statements",
        }),
    )
}

const RECONCILIATION_QUERY_LIMIT: usize = 10_000;

async fn reconciliation_statement_payload_postgres(
    pool: &PostgresPool,
    user_id: UserId,
    params: &ReconciliationQueryParams,
) -> bill_analyser_db::DbResult<Option<Value>> {
    let Some(account) = get_postgres_reconciliation_account(
        pool,
        user_id.get() as i64,
        params.account_id_int,
    )
    .await?
    else {
        return Ok(None);
    };
    let categories = list_postgres_reconciliation_categories(pool, user_id.get() as i64).await?;
    let category_filters =
        reconciliation_category_filters(params.category_ids.as_deref(), &categories);
    let current_filters = BillFilters {
        date_from: params.start_date.clone(),
        date_to: params.end_date.clone(),
        transaction_type: reconciliation_type_filter(params.transaction_type_code)
            .map(ToString::to_string),
        keyword: non_empty_string(params.keyword.as_ref()),
        account_ids: vec![params.account_id_int],
        categories: category_filters
            .iter()
            .map(|category| BillCategoryFilter {
                main: category.main.clone(),
                sub: non_empty_string(Some(&category.sub)),
            })
            .collect(),
        ..BillFilters::default()
    };
    let opening_filters = params.start_date.as_ref().map(|start_date| BillFilters {
        date_before: Some(start_date.clone()),
        account_ids: vec![params.account_id_int],
        ..BillFilters::default()
    });
    let windows = list_postgres_reconciliation_bill_windows(
        pool,
        user_id.get() as i64,
        RECONCILIATION_QUERY_LIMIT,
        &current_filters,
        opening_filters.as_ref(),
    )
    .await?;
    let opening_snapshots = reconciliation_opening_snapshots(
        windows.opening,
        params.account_id_int,
        account.initial_balance,
    )?;
    let mut bills = windows.current;
    let opening_balance =
        reconciliation_opening_balance(params, account.initial_balance, &opening_snapshots);
    let reconciliation_bills = bills
        .iter()
        .map(|row| row.ledger_bill.clone())
        .collect::<Vec<_>>();
    let summary = calculate_reconciliation_summary(
        params.account_id_int,
        opening_balance,
        &reconciliation_bills,
    )
    .map_err(runtime_error)?;
    bills.retain(|bill| summary.balance_history.contains_key(&bill.bill_id.to_string()));
    let bill_ids = bills.iter().map(|bill| bill.bill_id).collect::<Vec<_>>();
    let tags_by_bill = get_postgres_bill_tags_by_ids(pool, user_id.get() as i64, &bill_ids).await?;
    let mut frontend_transactions = Vec::with_capacity(bills.len());
    for bill in bills {
        let tags = tags_by_bill.get(&bill.bill_id).cloned().unwrap_or_default();
        let category_id = value_string(bill.frontend_record.get("category_id"));
        frontend_transactions.push(record_to_frontend_value_with_related(
            bill.frontend_record,
            tags,
            category_id,
        )?);
    }
    let transactions =
        build_reconciliation_transactions(frontend_transactions, &summary.balance_history);
    reconciliation_result_payload(params, account.name, &summary, transactions)
        .map(Some)
        .map_err(runtime_error)
}

fn reconciliation_opening_snapshots(
    previous_bills: Vec<ReconciliationBill>,
    account_id: i64,
    initial_balance: Money,
) -> bill_analyser_db::DbResult<Vec<ReconciliationOpeningBalanceSnapshot>> {
    if previous_bills.is_empty() {
        return Ok(Vec::new());
    }
    let summary = calculate_reconciliation_summary(account_id, initial_balance, &previous_bills)
        .map_err(runtime_error)?;
    Ok(vec![ReconciliationOpeningBalanceSnapshot {
        account_balance: summary.closing_balance,
    }])
}

#[cfg(test)]
mod reconciliation_response_tests {
    use super::*;
    use axum::body::to_bytes;

    async fn response_value(response: Response) -> (StatusCode, Value) {
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("reconciliation response bytes");
        (
            status,
            serde_json::from_slice(&body).expect("reconciliation response JSON"),
        )
    }

    #[tokio::test]
    async fn reconciliation_query_errors_preserve_public_status_and_envelope() {
        let missing = parse_reconciliation_query(None, Some(0), Some(0), None, None, None)
            .expect_err("missing account id");
        let (status, body) = response_value(reconciliation_query_error_response(missing)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            body,
            json!({
                "success": false,
                "error": "Missing required parameters: account_id, start_time, end_time"
            })
        );

        let invalid = parse_reconciliation_query(
            Some("abc"),
            Some(i64::MAX),
            Some(0),
            None,
            None,
            None,
        )
        .expect_err("timestamp validation must precede account id parsing");
        let (status, body) = response_value(reconciliation_query_error_response(invalid)).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            body,
            json!({
                "success": false,
                "error": "Rust bills reconciliation runtime error",
                "message": "Failed to retrieve reconciliation statements"
            })
        );
        assert!(!body.to_string().contains("invalid reconciliation start_time"));

        let invalid_account =
            parse_reconciliation_query(Some("abc"), Some(0), Some(0), None, None, None)
                .expect_err("invalid account id");
        let (status, body) =
            response_value(reconciliation_query_error_response(invalid_account)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            body,
            json!({"success": false, "error": "Invalid account_id: abc"})
        );
    }

    #[tokio::test]
    async fn reconciliation_internal_error_preserves_compatibility_message() {
        let (status, body) = response_value(reconciliation_internal_error_response(
            "reconciliation_test",
            "reconciliation boom",
        ))
        .await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            body,
            json!({
                "success": false,
                "error": "Rust bills reconciliation runtime error",
                "message": "Failed to retrieve reconciliation statements"
            })
        );
        assert!(!body.to_string().contains("reconciliation boom"));
    }
}
