// 中文导读：HTTP 运行态层，负责 Axum 路由、认证上下文、请求 DTO 解析和前端当前响应投影。
// 维护重点：handler 只编排请求到 core/db 的调用，复杂 SQL、事务和跨表规则应下沉到 repository 或业务合同层。
// 不变式：所有 /api/... 路由保持 Rust-only 主链、user-scope 校验和既有 success/data 或 success/result envelope。

use axum::{
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use bill_analyser_core::{statistics::StatisticsContractError, UserId};
use bill_analyser_db::PostgresRepositoryRuntime;
use serde_json::{json, Value};

use crate::{config::HttpShellConfig, state::HttpAppState};

pub(super) type RouteResult<T> = Result<T, Box<Response>>;

pub(super) fn open_postgres_runtime(
    state: &HttpAppState,
) -> RouteResult<PostgresRepositoryRuntime> {
    crate::route_context::open_postgres_runtime(state, "statistics", error_response)
        .map_err(Box::new)
}

pub(super) fn user_id_from_headers(
    headers: &HeaderMap,
    config: &HttpShellConfig,
) -> RouteResult<UserId> {
    crate::route_context::resolve_authenticated_user_id(headers, config, error_response)
        .map_err(Box::new)
}

pub(super) fn success_result(status: StatusCode, result: Value) -> Response {
    json_response(
        status,
        Value::from_iter([("success", true.into()), ("result", result)]),
    )
}

pub(super) fn success_data(status: StatusCode, data: Value) -> Response {
    json_response(
        status,
        Value::from_iter([("success", true.into()), ("data", data)]),
    )
}

pub(super) fn asset_trends_response(mut payload: Value) -> Response {
    let items = payload
        .get_mut("items")
        .map(Value::take)
        .unwrap_or_else(|| json!([]));
    success_result(StatusCode::OK, items)
}

pub(super) fn bad_request(message: impl ToString) -> Response {
    error_response(StatusCode::BAD_REQUEST, message)
}

pub(super) fn internal_error(message: impl ToString) -> Response {
    error_response(StatusCode::INTERNAL_SERVER_ERROR, message)
}

pub(super) fn insights_error(message: impl ToString) -> Response {
    json_response(
        StatusCode::INTERNAL_SERVER_ERROR,
        json!({ "success": false, "message": message.to_string() }),
    )
}

pub(super) fn db_error_response() -> Response {
    error_response(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Rust statistics route runtime DB error",
    )
}

pub(super) fn statistics_error_response(
    error: StatisticsContractError,
    year_month: bool,
) -> Response {
    if year_month && error.error == "Invalid year-month format" {
        return bad_request(error.message);
    }
    json_response(
        StatusCode::BAD_REQUEST,
        json!({
            "success": false,
            "error": error.error,
            "message": error.message
        }),
    )
}

pub(super) fn asset_trends_error_response(error: StatisticsContractError) -> Response {
    if error.error == "资产趋势查询最多支持365天范围，请缩小时间范围" {
        return json_response(
            StatusCode::BAD_REQUEST,
            json!({
                "success": false,
                "error": error.error,
                "message": error.message,
                "errorCode": 400
            }),
        );
    }
    statistics_error_response(error, false)
}

pub(super) fn error_response(status: StatusCode, message: impl ToString) -> Response {
    json_response(
        status,
        json!({ "success": false, "error": message.to_string() }),
    )
}

pub(super) fn json_response(status: StatusCode, body: Value) -> Response {
    (status, Json(body)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::route_context::status_or_internal;
    use axum::body::to_bytes;

    async fn response_value(response: Response) -> (StatusCode, Value) {
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body bytes");
        (
            status,
            serde_json::from_slice(&body).expect("JSON response body"),
        )
    }

    #[tokio::test]
    async fn success_helpers_pin_result_and_data_envelopes() {
        let (status, result) =
            response_value(success_result(StatusCode::OK, json!({"items": [1]}))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(result, json!({"success": true, "result": {"items": [1]}}));

        let (status, data) =
            response_value(success_data(StatusCode::CREATED, json!({"rows": [2]}))).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(data, json!({"success": true, "data": {"rows": [2]}}));
    }

    #[tokio::test]
    async fn asset_success_preserves_present_values_and_defaults_only_missing_items() {
        for (payload, expected) in [
            (Value::Null, json!([])),
            (json!({"legend": ["hidden"]}), json!([])),
            (json!({"items": null}), Value::Null),
            (json!({"items": false}), json!(false)),
            (
                json!({"items": [{"accountId": "1", "accountClosingBalanceCents": -123}], "legend": []}),
                json!([{"accountId": "1", "accountClosingBalanceCents": -123}]),
            ),
        ] {
            let response = asset_trends_response(payload);
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers()["content-type"], "application/json");
            let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            assert_eq!(
                bytes.as_ref(),
                serde_json::to_vec(&json!({"success": true, "result": expected})).unwrap()
            );
        }
    }

    #[tokio::test]
    async fn error_helpers_pin_statistics_and_asset_error_shapes() {
        let (status, basic) = response_value(bad_request("bad query")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(basic, json!({"success": false, "error": "bad query"}));

        let contract_error = StatisticsContractError::new(
            "Invalid time range",
            "startTime must be less than or equal to endTime",
        );
        let (status, stats) =
            response_value(statistics_error_response(contract_error, false)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            stats,
            json!({
                "success": false,
                "error": "Invalid time range",
                "message": "startTime must be less than or equal to endTime"
            })
        );

        let invalid_year_month =
            StatisticsContractError::new("Invalid year-month format", "bad year month");
        let (status, year_month) =
            response_value(statistics_error_response(invalid_year_month, true)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            year_month,
            json!({"success": false, "error": "bad year month"})
        );

        let wide_asset = StatisticsContractError::new(
            "资产趋势查询最多支持365天范围，请缩小时间范围",
            "资产趋势查询最多支持365天范围，请缩小时间范围",
        );
        let (status, asset) = response_value(asset_trends_error_response(wide_asset)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(asset["errorCode"], 400);
        assert_eq!(
            asset["error"],
            "资产趋势查询最多支持365天范围，请缩小时间范围"
        );
    }

    #[test]
    fn invalid_status_falls_back_to_internal_server_error() {
        assert_eq!(status_or_internal(201), StatusCode::CREATED);
        assert_eq!(status_or_internal(42), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
