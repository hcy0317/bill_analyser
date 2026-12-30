// 中文导读：HTTP 运行态层，负责 Axum 路由、认证上下文、请求 DTO 解析和前端当前响应投影。
// 维护重点：handler 只编排请求到 core/db 的调用，复杂 SQL、事务和跨表规则应下沉到 repository 或业务合同层。
// 不变式：所有 /api/... 路由保持 Rust-only 主链、user-scope 校验和既有 success/data 或 success/result envelope。

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use bill_analyser_core::budgets::{
    build_budget_execution_summary, build_budget_period_scope, calculate_avg_backtest_mape,
    calculate_budget_period_progress, parse_budget_csv_int_list, parse_budget_json_int_list,
    validate_budget_date_range, validate_budget_period_args, BudgetPeriodScopeInput,
};
use bill_analyser_core::UserId;
use bill_analyser_db::{
    create_postgres_budget, create_postgres_budget_execution_snapshots, delete_postgres_budget,
    export_postgres_budgets, get_postgres_budget_by_id, import_postgres_budgets,
    query_postgres_budget_execution_details, query_postgres_budget_execution_history,
    query_postgres_budget_forecast, query_postgres_budgets_for_listing, update_postgres_budget,
    BudgetCreateDraft, BudgetExecutionFilters, BudgetFilters, BudgetForecastFilters, BudgetRecord,
    BudgetUpdateDraft, PostgresRepositoryRuntime,
};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::{config::HttpShellConfig, state::HttpAppState};

type RouteResult<T> = Result<T, Box<Response>>;
include!("budget_routes/routes.rs");
include!("budget_routes/handlers.rs");
include!("budget_routes/payloads.rs");
include!("budget_routes/runtime_helpers.rs");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_payloads_accept_explicit_camel_cents_and_normalize_to_db_field() {
        let (imported, overwrite) = import_budget_records_from_payload(&json!([
            {
                "name": "餐饮月预算",
                "category": "餐饮",
                "period_type": "monthly",
                "amountCents": 12345,
                "start_date": "2026-06-01"
            }
        ]))
        .expect("import payload");
        assert!(overwrite);
        assert_eq!(imported[0].get("amount_cents"), Some(&json!(12345)));
        assert!(imported[0].get("amountCents").is_none());

        let created = create_fields_from_payload(&json!({
            "category": "餐饮",
            "period_type": "monthly",
            "amountCents": 23456,
            "start_date": "2026-06-01"
        }))
        .expect("create fields");
        assert_eq!(created.get("amount_cents"), Some(&json!(23456)));
        assert_eq!(created.get("enabled"), Some(&json!(true)));
        assert_eq!(created.get("alert_threshold"), Some(&json!(80)));

        let mut existing = BudgetRecord::new();
        existing.insert("start_date".to_string(), json!("2026-06-01"));
        let updated = update_fields_from_payload(&json!({"amountCents": 34567}), &existing)
            .expect("update fields");
        assert_eq!(updated.get("amount_cents"), Some(&json!(34567)));
        assert!(updated.get("updated_at").is_some());
    }

    #[test]
    fn budget_payloads_require_explicit_amount_cents_after_normalization() {
        assert!(validate_import_budget_record(
            &Map::from_iter([
                ("category".to_string(), json!("餐饮")),
                ("period_type".to_string(), json!("monthly")),
                ("start_date".to_string(), json!("2026-06-01")),
            ]),
            0,
        )
        .is_err());

        assert_eq!(
            forecast_amount_cents(&json!({"forecast_amount_cents": 9876})),
            9876
        );
        assert_eq!(forecast_amount_cents(&json!({})), 0);
    }

    #[test]
    fn explicit_clear_validates_without_old_end_and_ignores_forged_origin() {
        let existing = json!({"start_date":"2026-03-01", "end_date":"2026-03-31"});
        let row = existing.as_object().unwrap();
        for clear in [Value::Null, json!("")] {
            let fields = update_fields_from_payload(
                &json!({
                    "start_date":"2026-04-01", "end_date":clear,
                    "metadata":{"auto_derived":true}, "auto_derived":true
                }),
                row,
            )
            .unwrap();
            assert_eq!(fields.get("end_date"), Some(&Value::Null));
            assert!(!fields.contains_key("metadata") && !fields.contains_key("auto_derived"));
        }
        assert!(update_fields_from_payload(&json!({"start_date":"2026-04-01"}), row).is_err());
        assert!(update_fields_from_payload(&json!({"end_date":{}}), row).is_err());
        assert!(!update_fields_from_payload(&json!({"name":"update"}), row)
            .unwrap()
            .contains_key("end_date"));
    }

    #[test]
    fn budget_import_accepts_name_only_and_keeps_null_amounts_for_row_validation() {
        let mut row = json!({
            "category": null, "name": "legacy", "period_type": "monthly",
            "start_date": "2026-09-01", "amount_cents": 12345
        });
        let (rows, overwrite) = import_budget_records_from_payload(&json!([row])).unwrap();
        assert!(overwrite);
        assert_eq!(rows[0]["name"], "legacy");

        row.as_object_mut().unwrap().remove("category");
        let mut invalid = row.clone();
        invalid["amount_cents"] = Value::Null;
        for overwrite in [false, true] {
            let input = json!({"budgets": [invalid, row], "overwrite_existing": overwrite});
            let (rows, flag) = import_budget_records_from_payload(&input).unwrap();
            assert_eq!(flag, overwrite);
            assert_eq!(rows[0].get("amount_cents"), Some(&Value::Null));
            assert_eq!(rows[1]["amount_cents"], 12345);
        }

        row.as_object_mut().unwrap().remove("name");
        let error = import_budget_records_from_payload(&json!([row])).unwrap_err();
        assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn budget_import_envelope_rejects_invalid_shapes_and_non_boolean_flags() {
        for invalid in [
            json!(null),
            json!([]),
            json!({}),
            json!({"budgets":[1]}),
            json!({"budgets":[],"overwrite_existing":"true"}),
        ] {
            assert!(import_budget_records_from_payload(&invalid).is_err());
        }
        let row = json!({"name":"sample","amount_cents":101,"category":"rent","start_date":"2026-01-01","period_type":"daily","metadata":{"auto_derived":true},"auto_derived":true});
        for (input, expected) in [
            (json!([row]), true),
            (json!({"budgets":[row]}), false),
            (json!({"budgets":[row],"overwrite_existing":true}), true),
            (json!({"budgets":[row],"overwriteExisting":false}), false),
        ] {
            let (rows, overwrite) = import_budget_records_from_payload(&input).unwrap();
            assert_eq!(overwrite, expected);
            assert!(!rows[0].contains_key("metadata") && !rows[0].contains_key("auto_derived"));
        }
    }
}
