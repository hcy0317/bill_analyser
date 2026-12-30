// 中文导读：核心业务合同层，负责把金额、时间、分类、导入、匹配、预算、统计等规则从 HTTP/DB 细节中隔离。
// 维护重点：在这里记录跨路由复用的业务不变式，避免 handler 或 repository 重复推导。
// 不变式：金额单位、用户可见类型和API payload 在进入或离开本层时必须显式转换。


#[tracing::instrument(level = "debug", skip_all)]
pub fn calculate_avg_backtest_mape(items: &[Value]) -> Option<f64> {
    let mut values = Vec::new();
    for item in items {
        if let Some(value) = item.get("backtest_mape").and_then(value_to_f64) {
            values.push(value);
        }
    }
    average(&values).map(round2)
}

#[tracing::instrument(level = "debug", skip_all)]
pub fn select_budget_detail_items(items: &[Value]) -> Vec<Value> {
    select_budget_items(items, true)
}

#[tracing::instrument(level = "debug", skip_all)]
pub fn select_budget_summary_items(items: &[Value]) -> Vec<Value> {
    select_budget_items(items, false)
}

#[tracing::instrument(level = "debug", skip_all)]
pub fn build_budget_execution_summary(items: &[Value]) -> Value {
    #[cfg(not(coverage))]
    tracing::info!(domain = "budget", operation = "build_budget_execution_summary", "business operation entered");
    let selected = select_budget_summary_items(items);
    let currency = selected.first().and_then(|item| item["currency"].as_str())
        .filter(|currency| selected.iter().all(|item| item["currency"].as_str() == Some(*currency)));
    let sum = |field: &str| selected.iter().try_fold(0_i64, |total, item| {
        total.checked_add(value_to_i64(item.get(field))?)
    });
    let total_budget_cents = (selected.is_empty() || currency.is_some()).then(|| sum("budget_amount_cents")).flatten();
    let total_spent_cents = total_budget_cents.and_then(|_| sum("spent_amount_cents"));
    let total_remaining_cents = total_budget_cents.zip(total_spent_cents)
        .and_then(|(budget, spent)| budget.checked_sub(spent));
    let overall_execution_rate = total_budget_cents.zip(total_spent_cents)
        .filter(|(budget, _)| *budget > 0)
        .map(|(budget, spent)| round2((spent as f64 / budget as f64) * 100.0));

    json!({
        "currency": currency,
        "complete": total_remaining_cents.is_some(),
        "total_budget_cents": total_budget_cents,
        "total_spent_cents": total_spent_cents,
        "total_remaining_cents": total_remaining_cents,
        "overall_execution_rate": overall_execution_rate,
        "count": selected.len()
    })
}
