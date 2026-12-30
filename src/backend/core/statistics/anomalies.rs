const INSIGHT_ANOMALY_LIMIT: usize = 100;

/// 生成统计洞察异常摘要，合并大额交易、重复扣款和分类突增信号。
#[tracing::instrument(level = "debug", skip_all)]
pub fn build_insight_anomaly_summary(
    bills: &[StatisticsBillInput],
    analyzed_months: u32,
    start_date: &str,
    end_date: &str,
) -> Value {
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "statistics",
        operation = "build_insight_anomaly_summary",
        "business operation entered"
    );
    let mut anomalies = Vec::<Value>::new();
    let mut category_totals: BTreeMap<String, (i64, usize)> = BTreeMap::new();

    for bill in bills {
        if is_expense_type(&bill.bill_type) {
            let amount = bill.amount_cents.abs();
            if amount > 0 {
                let (total, count) = category_totals
                    .entry(main_category_or_uncategorized(bill))
                    .or_default();
                *total += amount;
                *count += 1;
            }
        }
    }

    for bill in bills {
        if !is_expense_type(&bill.bill_type) {
            continue;
        }
        let amount = bill.amount_cents.abs();
        if amount <= 10_000 {
            continue;
        }
        let category = main_category_or_uncategorized(bill);
        // Every positive expense above the threshold contributed to its category.
        let (total, count) = category_totals[&category];
        let avg = total as f64 / count as f64;
        if avg > 0.0 && (amount as f64) > avg * 3.0 {
            anomalies.push(json!({
                "type": "large_transaction",
                "severity": "warning",
                "billId": bill.id,
                "date": bill.date.chars().take(10).collect::<String>(),
                "amountCents": amount,
                "category": category,
                "averageCents": avg.round() as i64,
                "ratio": round_one_decimal((amount as f64) / avg),
                "description": first_non_empty(&bill.description, &bill.counterparty),
                "message": format!(
                    "此笔交易金额 ¥{:.2} 是 {} 分类平均值 ¥{:.2} 的 {:.1} 倍",
                    display_amount_from_cents(amount),
                    category,
                    display_amount_from_cents(avg.round() as i64),
                    (amount as f64) / avg
                ),
            }));
        }
    }

    // 两类 warning 按日期稳定排序。重复扣款均为无 date 字段的 info，按发现顺序排在最后。
    anomalies.extend(build_category_spike_anomalies(bills));
    anomalies.sort_by(|left, right| {
        let left_date = left.get("date").and_then(Value::as_str).unwrap_or_default();
        let right_date = right
            .get("date")
            .and_then(Value::as_str)
            .unwrap_or_default();
        left_date.cmp(right_date)
    });
    let warning_count = anomalies.len();
    anomalies.truncate(INSIGHT_ANOMALY_LIMIT);
    let total_count = warning_count + append_duplicate_charge_anomalies(bills, &mut anomalies);

    json!({
        "success": true,
        "data": {
            "anomalies": anomalies,
            "totalCount": total_count,
            "analyzedBills": bills.len(),
            "analyzedMonths": analyzed_months,
            "startDate": start_date,
            "endDate": end_date,
        }
    })
}
