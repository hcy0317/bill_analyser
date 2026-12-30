// 中文导读：核心业务合同层，负责把金额、时间、分类、导入、匹配、预算、统计等规则从 HTTP/DB 细节中隔离。
// 维护重点：在这里记录跨路由复用的业务不变式，避免 handler 或 repository 重复推导。
// 不变式：金额单位、用户可见类型和API payload 在进入或离开本层时必须显式转换。


#[tracing::instrument(level = "debug", skip_all)]
pub fn normalize_budget_query_end_date(end_date: Option<&str>) -> Option<String> {
    let end_date = non_empty_str(end_date)?;
    if end_date.len() <= 10 {
        Some(format!("{end_date} 23:59:59"))
    } else {
        Some(end_date.to_string())
    }
}

#[tracing::instrument(level = "debug", skip_all)]
pub fn expand_forecast_history_window(
    period_kind: BudgetPeriodKind,
    start_date: &str,
    end_date: &str,
    history_periods: i64,
) -> Result<BudgetPeriodRange, String> {
    let start = parse_budget_date_prefix(start_date)?;
    let end = parse_budget_date_prefix(end_date)?;
    if history_periods <= 1 {
        return Ok(BudgetPeriodRange {
            start_date: start_date.to_string(),
            end_date: format_date(end),
        });
    }
    let periods_to_expand = history_periods - 1;
    let expanded_start = period_kind.shift_start(start, -periods_to_expand)?;
    Ok(BudgetPeriodRange {
        start_date: format_date(expanded_start),
        end_date: format_date(end),
    })
}

#[tracing::instrument(level = "debug", skip_all)]
pub fn rollup_parent_amount_cents(existing_parent_amount_cents: i64, child_total_cents: i64) -> i64 {
    existing_parent_amount_cents.max(child_total_cents)
}

#[tracing::instrument(level = "debug", skip_all)]
pub fn rollup_yearly_child_total_cents(
    quarterly_amounts_cents: &BTreeMap<u32, i64>,
    monthly_totals_by_quarter_cents: &BTreeMap<u32, i64>,
) -> i64 {
    let mut total = 0_i64;
    for quarter in 1..=4 {
        let quarterly = quarterly_amounts_cents
            .get(&quarter)
            .copied()
            .unwrap_or_default();
        let monthly = monthly_totals_by_quarter_cents
            .get(&quarter)
            .copied()
            .unwrap_or_default();
        total += quarterly.max(monthly);
    }
    total
}

#[tracing::instrument(level = "debug", skip_all)]
pub fn build_budget_history_filter_summary(input: &BudgetHistoryFilterSummaryInput) -> String {
    #[cfg(not(coverage))]
    tracing::info!(domain = "budget", operation = "build_budget_history_filter_summary", "business operation entered");
    let mut fields = BTreeMap::new();
    fields.insert(
        "account_ids",
        RenderedJsonValue::IntArray(sorted_ids(input.account_ids.as_deref())),
    );
    fields.insert("budget_id", RenderedJsonValue::OptionalInt(input.budget_id));
    fields.insert(
        "budget_type",
        RenderedJsonValue::Int(i64::from(input.budget_type)),
    );
    fields.insert(
        "category_id",
        RenderedJsonValue::OptionalInt(input.category_id),
    );
    fields.insert(
        "period_type",
        RenderedJsonValue::String(input.period_type.clone().unwrap_or_default()),
    );
    fields.insert(
        "tag_ids",
        RenderedJsonValue::IntArray(sorted_ids(input.tag_ids.as_deref())),
    );

    let rendered = fields
        .into_iter()
        .map(|(key, value)| format!("{}: {}", rendered_json_string(key), value.render()))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{{{rendered}}}")
}

#[tracing::instrument(level = "debug", skip_all)]
pub fn iter_budget_history_period_ranges(
    period_kind: BudgetPeriodKind,
    start_date: &str,
    end_date: &str,
) -> Result<Vec<BudgetPeriodRange>, String> {
    let start = parse_budget_date_prefix(start_date)?;
    let end = parse_budget_date_prefix(end_date)?;
    if start > end {
        return Ok(Vec::new());
    }

    let mut ranges = Vec::new();
    let containing = period_kind.containing(start)?;
    let mut current = parse_budget_date_prefix(&containing.start_date)?;

    while current <= end {
        ranges.push(period_kind.containing(current)?);
        current = period_kind.shift_start(current, 1)?;
    }

    Ok(ranges)
}

#[tracing::instrument(level = "debug", skip_all)]
pub fn budget_overlaps_period(
    budget_start: &str,
    budget_end: Option<&str>,
    period_start: &str,
    period_end: &str,
) -> Result<bool, String> {
    let budget_start = parse_budget_date_prefix(budget_start)?;
    let budget_end = match non_empty_str(budget_end) {
        Some(end_date) => Some(parse_budget_date_prefix(end_date)?),
        None => None,
    };
    let period_start = parse_budget_date_prefix(period_start)?;
    let period_end = parse_budget_date_prefix(period_end)?;

    Ok(budget_start <= period_end && budget_end.is_none_or(|end| end >= period_start))
}

#[tracing::instrument(level = "debug", skip_all)]
pub fn build_budget_history_item_from_detail(detail: &Value, period: &BudgetPeriodRange) -> Value {
    #[cfg(not(coverage))]
    tracing::info!(domain = "budget", operation = "build_budget_history_item_from_detail", "business operation entered");
    build_budget_history_item_from_detail_with_context(
        detail,
        period,
        BUDGET_TYPE_EXPENSE,
        "monthly",
        "",
    )
}

#[tracing::instrument(level = "debug", skip_all)]
pub fn build_budget_history_item_from_detail_with_context(
    detail: &Value,
    period: &BudgetPeriodRange,
    budget_type: i32,
    period_type: &str,
    filter_summary: &str,
) -> Value {
    #[cfg(not(coverage))]
    tracing::info!(domain = "budget", operation = "build_budget_history_item_from_detail_with_context", "business operation entered");
    let id = value_to_i64(detail.get("id")).unwrap_or_default();
    let budget_amount_cents = budget_item_amount_cents(detail, "budget_amount_cents");
    let spent_amount_cents = value_to_i64(detail.get("spent_amount_cents"));
    let remaining_amount_cents = spent_amount_cents.and_then(|spent| {
        value_to_i64(detail.get("remaining_amount_cents")).or_else(|| budget_amount_cents.checked_sub(spent))
    });
    let status = match spent_amount_cents {
        Some(spent) if spent > budget_amount_cents => "over_budget",
        Some(_) => "within_budget",
        None => "incomplete",
    };
    let execution_rate = detail.get("execution_rate").cloned().unwrap_or_else(|| {
        json!(spent_amount_cents.filter(|_| budget_amount_cents > 0)
            .map(|spent| round2((spent as f64 / budget_amount_cents as f64) * 100.0)))
    });

    json!({
        "id": format!("{id}_{}_{}", period.start_date, period.end_date),
        "budget_id": id,
        "period_start": period.start_date,
        "period_end": period.end_date,
        "budget_amount_cents": budget_amount_cents,
        "spent_amount_cents": spent_amount_cents,
        "remaining_amount_cents": remaining_amount_cents,
        "execution_rate": execution_rate,
        "currency": detail.get("currency"),
        "actual_breakdown": detail.get("actual_breakdown"),
        "status": status,
        "filter_summary": filter_summary,
        "calculated_at": "",
        "name": detail.get("name").cloned().unwrap_or_else(|| json!("")),
        "category": detail.get("category").cloned().unwrap_or_else(|| json!("")),
        "sub_category": detail.get("sub_category").cloned().unwrap_or_else(|| json!("")),
        "category_id": detail.get("category_id").cloned().unwrap_or_else(|| json!("")),
        "category_info": detail.get("category_info").cloned().unwrap_or(Value::Null),
        "type": detail.get("type").cloned().unwrap_or_else(|| json!(budget_type)),
        "period_type": detail.get("period_type").cloned().unwrap_or_else(|| json!(period_type)),
        "alert_threshold": detail.get("alert_threshold").cloned().unwrap_or_else(|| json!(80)),
        "enabled": detail.get("enabled").cloned().unwrap_or_else(|| json!(1))
    })
}
