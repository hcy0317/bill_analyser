// 中文导读：HTTP 运行态层，负责 Axum 路由、认证上下文、请求 DTO 解析和前端当前响应投影。
// 维护重点：handler 只编排请求到 core/db 的调用，复杂 SQL、事务和跨表规则应下沉到 repository 或业务合同层。
// 不变式：所有 /api/... 路由保持 Rust-only 主链、user-scope 校验和既有 success/data 或 success/result envelope。

const CATEGORY_REFRESH_SCAN_LIMIT: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
struct CategoryRefreshResult {
    total: usize,
    categorized: usize,
    still_uncategorized: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CategoryRecategorizeResult {
    pub total: usize,
    pub updated: usize,
}

#[tracing::instrument(level = "debug", skip_all)]
async fn quick_add_category_rule_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    #[cfg(not(coverage))]
    tracing::info!(domain = "bills", operation = "quick_add_category_rule_handler", "business operation entered");
    let payload = match required_json_object_from_body(&body, "Request body is required") {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let Some(main_category) = value_string(payload.get("main_category")) else {
        return bad_request("main_category and rule_term are required");
    };
    let Some(rule_term) = value_string(payload.get("rule_term")) else {
        return bad_request("main_category and rule_term are required");
    };
    let sub_category = value_string(payload.get("sub_category"));
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(value) => value,
        Err(response) => return *response,
    };

    let runtime = match open_postgres_runtime(&state, "bills") {
        Ok(value) => value,
        Err(response) => return *response,
    };
    match quick_add_postgres_category_rule(
        runtime.pool(),
        user_id,
        &main_category,
        sub_category.as_deref(),
        &rule_term,
    )
    .await
    {
        Ok(true) => json_response(
            StatusCode::OK,
            json!({"success": true, "message": "Rule added successfully"}),
        ),
        Ok(false) => bad_request("Failed to add rule"),
        Err(error) => bill_internal_error_response(
            BillInternalErrorKind::Database,
            "quick_add_postgres_category_rule",
            error,
        ),
    }
}

/// Omission is the only way to request an implicit scan. Never discard invalid IDs.
fn category_refresh_ids(payload: &Value) -> Result<Option<Vec<i64>>, &'static str> {
    let mut values = ["bill_ids", "billIds", "ids"]
        .into_iter()
        .filter_map(|key| payload.get(key));
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err("provide only one bill ID list");
    }
    let ids = value
        .as_array()
        .filter(|ids| !ids.is_empty())
        .ok_or("bill_ids must be a non-empty list")?;
    let mut parsed = ids
        .iter()
        .map(|value| {
            value_to_i64(value)
                .filter(|id| *id > 0)
                .ok_or("bill_ids must contain positive integers")
        })
        .collect::<Result<Vec<_>, _>>()?;
    parsed.sort_unstable();
    parsed.dedup();
    Ok(Some(parsed))
}

#[tracing::instrument(level = "debug", skip_all)]
async fn refresh_bill_categories_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    #[cfg(not(coverage))]
    tracing::info!(domain = "bills", operation = "refresh_bill_categories_handler", "business operation entered");
    let payload = match optional_json_object_from_body(&body) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let bill_ids = match category_refresh_ids(&payload) {
        Ok(ids) => ids,
        Err(message) => return bad_request(message),
    };
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(value) => value,
        Err(response) => return *response,
    };

        let runtime = match open_postgres_runtime(&state, "bills") {
            Ok(value) => value,
            Err(response) => return *response,
        };
        return match refresh_category_for_bills_postgres(
            runtime.pool(),
            user_id,
            bill_ids.as_deref(),
        )
        .await
        {
            Ok(result) => json_response(
                StatusCode::OK,
                json!({
                    "success": true,
                    "result": {
                        "success": true,
                        "total": result.total,
                        "categorized": result.categorized,
                        "still_uncategorized": result.still_uncategorized,
                    },
                }),
            ),
            Err(error) => bill_internal_error_response(
                BillInternalErrorKind::Database,
                "refresh_category_for_bills_postgres",
                error,
            ),
        };
}

async fn quick_add_postgres_category_rule(
    pool: &PostgresPool,
    user_id: UserId,
    main_category: &str,
    sub_category: Option<&str>,
    rule_term: &str,
) -> bill_analyser_db::DbResult<bool> {
    let db_user_id = user_id.get() as i64;
    let sub_category = sub_category.unwrap_or("");
    let Some(category) =
        get_postgres_category_by_name(pool, main_category, sub_category, db_user_id).await?
    else {
        return Ok(false);
    };
    let category_id = record_i64(&category, "id").unwrap_or_default();
    if category_id <= 0 {
        return Ok(false);
    }
    let rule_expression = format!("OR={{{}}}", escape_rule_expression_term(rule_term));
    let existing_rules = list_postgres_category_rules(pool, db_user_id, Some(category_id), true).await?;
    if existing_rules.iter().any(|rule| record_text(rule, "rule_expression").trim() == rule_expression) {
        return Ok(false);
    }
    let created = create_postgres_category_rule(
        pool,
        &json!({
            "category_id": category_id,
            "name": format!("Quick add: {rule_term}"),
            "priority": 100,
            "rule_expression": rule_expression,
            "regex_enabled": false,
            "enabled": true
        }),
        db_user_id,
    )
    .await?;
    Ok(created.is_some())
}

async fn refresh_category_for_bills_postgres(
    pool: &PostgresPool,
    user_id: UserId,
    bill_ids: Option<&[i64]>,
) -> bill_analyser_db::DbResult<CategoryRefreshResult> {
    let rules = load_category_runtime_rules_postgres(pool, user_id).await?;
    let (total, categorized) =
        bill_analyser_db::taxonomy::postgres_reads::refresh_postgres_bill_categories(
            pool,
            user_id.get() as i64,
            bill_ids,
            CATEGORY_REFRESH_SCAN_LIMIT as i64,
            |bill| match_category_for_bill(bill, &rules),
        )
        .await?;
    Ok(CategoryRefreshResult {
        total,
        categorized,
        still_uncategorized: total - categorized,
    })
}

pub(crate) async fn recategorize_bills_with_category_rules_postgres(
    pool: &PostgresPool,
    user_id: UserId,
    force: bool,
) -> bill_analyser_db::DbResult<CategoryRecategorizeResult> {
    let rules = load_category_runtime_rules_postgres(pool, user_id).await?;
    let bills = load_all_category_refresh_bills_postgres(pool, user_id).await?;
    let total = bills.len();
    let mut updated = 0_usize;

    for bill in bills {
        if !force && !record_text(&bill, "main_category").trim().is_empty() {
            continue;
        }
        if apply_category_rule_match_postgres(pool, user_id, &bill, &rules).await? {
            updated += 1;
        }
    }

    Ok(CategoryRecategorizeResult { total, updated })
}

async fn apply_category_rule_match_postgres(
    pool: &PostgresPool,
    user_id: UserId,
    bill: &BillRecord,
    rules: &[CategoryRuleCandidate],
) -> bill_analyser_db::DbResult<bool> {
    let Some((main_category, sub_category)) = match_category_for_bill(bill, rules) else {
        return Ok(false);
    };
    let bill_id = record_i64(bill, "id").unwrap_or_default();
    let mut fields = Map::new();
    fields.insert("main_category".to_string(), Value::String(main_category));
    fields.insert("sub_category".to_string(), Value::String(sub_category));
    update_postgres_bill(
        pool,
        user_id.get() as i64,
        bill_id,
        &BillUpdateDraft {
            fields,
            tag_ids: None,
        },
    )
    .await
}

async fn load_category_runtime_rules_postgres(
    pool: &PostgresPool,
    user_id: UserId,
) -> bill_analyser_db::DbResult<Vec<CategoryRuleCandidate>> {
    let records = list_postgres_category_rules(pool, user_id.get() as i64, None, true).await?;
    let rules = records
        .iter()
        .filter_map(category_rule_runtime_record_from_postgres)
        .collect::<Vec<_>>();
    Ok(rules)
}

async fn load_all_category_refresh_bills_postgres(
    pool: &PostgresPool,
    user_id: UserId,
) -> bill_analyser_db::DbResult<Vec<BillRecord>> {
    list_postgres_bill_records_snapshot(
        pool,
        user_id.get() as i64,
        Some(CATEGORY_REFRESH_SCAN_LIMIT),
    )
    .await
}

fn category_rule_runtime_record_from_postgres(
    record: &CategoryRuleRecord,
) -> Option<CategoryRuleCandidate> {
    CategoryRuleCandidate::compile(CategoryRuleCandidateDraft {
        id: record_i64(record, "id")?,
        category_id: record_i64(record, "category_id")?,
        main_category: record_text(record, "main_category").trim().to_string(),
        sub_category: record_text(record, "sub_category").trim().to_string(),
        category_type: normalize_category_rule_type(
            record_i64(record, "category_type").and_then(|value| i32::try_from(value).ok()),
        )
        .unwrap_or(3),
        priority: record_i64(record, "priority")
            .and_then(|value| i32::try_from(value).ok())
            .unwrap_or(100),
        rule_expression: record_text(record, "rule_expression"),
        regex_enabled: record_i64(record, "regex_enabled").unwrap_or_default() != 0,
    })
}
fn match_category_for_bill(
    bill: &BillRecord,
    rules: &[CategoryRuleCandidate],
) -> Option<(String, String)> {
    let type_filter = category_rule_type_filter(bill);
    let combined_text = [
        record_text(bill, "counterparty"),
        record_text(bill, "description"),
        record_text(bill, "original_category"),
    ]
    .into_iter()
    .filter(|value| !value.is_empty())
    .collect::<Vec<_>>()
    .join(" ");

    select_category_rule_candidate(rules, &type_filter, &combined_text)
        .map(|rule| (rule.main_category.clone(), rule.sub_category.clone()))
}

pub(crate) fn category_rule_type_filter(bill: &BillRecord) -> Vec<i32> {
    let bill_type = record_text(bill, "type").to_lowercase();
    let amount_cents = record_i64(bill, "amount_cents").unwrap_or_default();
    let suppress_investment = bill_analyser_core::is_ordinary_bank_interest_income(bill, None);

    match bill_type.as_str() {
        "支出" | "expense" | "3" => expense_category_types(suppress_investment),
        "收入" | "income" | "2" => income_category_types(suppress_investment),
        "转账" | "transfer" | "4" => vec![4],
        "投资" | "investment" | "5" => vec![5],
        _ if amount_cents < 0 => expense_category_types(suppress_investment),
        _ if amount_cents > 0 => income_category_types(suppress_investment),
        _ => vec![2, 3, 5],
    }
}

fn expense_category_types(suppress_investment: bool) -> Vec<i32> {
    if suppress_investment {
        vec![3]
    } else {
        vec![3, 5]
    }
}

fn income_category_types(suppress_investment: bool) -> Vec<i32> {
    if suppress_investment {
        vec![2]
    } else {
        vec![2, 5]
    }
}

#[cfg(test)]
mod category_rule_selection_contracts {
    use super::*;

    fn category_rule_record(
        id: i64,
        category_id: i64,
        main_category: &str,
        sub_category: &str,
        priority: i64,
    ) -> CategoryRuleRecord {
        json!({
            "id": id,
            "category_id": category_id,
            "main_category": main_category,
            "sub_category": sub_category,
            "category_type": 3,
            "priority": priority,
            "rule_expression": "OR={咖啡}",
            "regex_enabled": 0,
        })
        .as_object()
        .expect("category rule object")
        .clone()
    }

    #[test]
    fn bill_category_type_filter_allows_transfer_only_for_explicit_transfer() {
        for (aliases, expected) in [
            (
                [
                    json!("支出"),
                    json!("expense"),
                    json!("3"),
                    json!(3),
                    json!(" EXPENSE "),
                ],
                vec![3, 5],
            ),
            (
                [
                    json!("收入"),
                    json!("income"),
                    json!("2"),
                    json!(2),
                    json!(" INCOME "),
                ],
                vec![2, 5],
            ),
            (
                [
                    json!("转账"),
                    json!("transfer"),
                    json!("4"),
                    json!(4),
                    json!(" TRANSFER "),
                ],
                vec![4],
            ),
            (
                [
                    json!("投资"),
                    json!("investment"),
                    json!("5"),
                    json!(5),
                    json!(" INVESTMENT "),
                ],
                vec![5],
            ),
        ] {
            for alias in aliases {
                for amount in [-100, 0, 100] {
                    let bill = json!({"type": alias, "amount_cents": amount});
                    let actual = category_rule_type_filter(bill.as_object().expect("bill object"));
                    assert_eq!(actual, expected, "{bill}");
                    assert_eq!(actual.contains(&4), expected.as_slice() == [4], "{bill}");
                }
            }
        }

        for bill_type in [json!("unknown"), json!(""), json!(null), json!(1)] {
            for (amount, expected) in [(-100, vec![3, 5]), (0, vec![2, 3, 5]), (100, vec![2, 5])] {
                let bill = json!({"type": bill_type, "amount_cents": amount});
                let actual = category_rule_type_filter(bill.as_object().expect("bill object"));
                assert_eq!(actual, expected, "{bill}");
                assert!(!actual.contains(&4), "{bill}");
            }
        }

        let bank_interest = json!({
            "type": "收入",
            "counterparty": "招商银行",
            "description": "活期结息 利息入账",
        });
        let bank_interest = bank_interest.as_object().expect("bank interest bill");
        assert!(bill_analyser_core::is_ordinary_bank_interest_income(bank_interest, None));
        assert_eq!(category_rule_type_filter(bank_interest), vec![2]);
    }

    #[test]
    fn postgres_rule_adapter_accepts_main_only_category_target() {
        let candidate =
            category_rule_runtime_record_from_postgres(&category_rule_record(7, 70, "餐饮", "", 1))
                .expect("main-only category rule");

        assert_eq!(candidate.main_category, "餐饮");
        assert!(candidate.sub_category.is_empty());
    }

    #[test]
    fn bill_category_match_requires_explicit_priority_for_conflicting_targets() {
        let later_id = category_rule_runtime_record_from_postgres(&category_rule_record(
            20, 1, "餐饮", "晚餐", 5,
        ))
        .expect("later rule");
        let mut earlier_id = category_rule_runtime_record_from_postgres(&category_rule_record(
            10, 999, "餐饮", "早餐", 5,
        ))
        .expect("earlier rule");
        let bill = json!({
            "type": "支出",
            "amount_cents": -2_000,
            "counterparty": "星巴克咖啡",
            "description": "",
            "original_category": "",
        })
        .as_object()
        .expect("bill object")
        .clone();

        assert!(match_category_for_bill(&bill, &[later_id.clone(), earlier_id.clone()]).is_none());
        assert!(match_category_for_bill(&bill, &[earlier_id.clone(), later_id.clone()]).is_none());
        earlier_id.priority = 1;
        assert_eq!(
            match_category_for_bill(&bill, &[later_id, earlier_id]),
            Some(("餐饮".to_string(), "早餐".to_string()))
        );
    }
}

#[tracing::instrument(level = "debug", skip_all)]
fn normalize_category_rule_type(value: Option<i32>) -> Option<i32> {
    match value {
        Some(1) => Some(3),
        Some(value @ 2..=5) => Some(value),
        _ => None,
    }
}
