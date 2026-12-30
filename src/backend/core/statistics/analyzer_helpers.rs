fn empty_statistics_analyzer_report(generated_at: &str) -> Value {
    json!({
        "period": "",
        "start_date": "",
        "end_date": "",
        "total_records": 0,
        "summary": {"total_income_cents": 0, "total_expense_cents": 0, "net_income_cents": 0},
        "by_category": {},
        "by_type": {},
        "trend": [],
        "top_expenses": [],
        "top_income": [],
        "generated_at": generated_at,
    })
}

fn statistics_analyzer_summary(bills: &[StatisticsBillInput]) -> Value {
    let total_income_cents = bills
        .iter()
        .filter(|bill| is_income_type(&bill.bill_type))
        .map(|bill| bill.amount_cents)
        .sum::<i64>();
    let total_expense_cents = bills
        .iter()
        .filter(|bill| is_expense_type(&bill.bill_type))
        .map(|bill| bill.amount_cents)
        .sum::<i64>();
    json!({
        "total_income_cents": total_income_cents,
        "total_expense_cents": total_expense_cents,
        "net_income_cents": total_income_cents + total_expense_cents,
    })
}

type AnalyzerSubCategoryTotals<'a> = BTreeMap<&'a str, (usize, i64)>;
type AnalyzerCategoryTotals<'a> = BTreeMap<&'a str, (usize, i64, AnalyzerSubCategoryTotals<'a>)>;

fn statistics_analyzer_by_category(bills: &[StatisticsBillInput]) -> Value {
    let mut categories: AnalyzerCategoryTotals<'_> = BTreeMap::new();
    for bill in bills {
        let amount = bill.amount_cents;
        let entry = categories.entry(&bill.main_category).or_default();
        entry.0 += 1;
        entry.1 += amount;
        let sub_entry = entry.2.entry(&bill.sub_category).or_default();
        sub_entry.0 += 1;
        sub_entry.1 += amount;
    }

    let mut result = serde_json::Map::new();
    for (category, (count, total_cents, sub_categories)) in categories {
        let mut sub_result = serde_json::Map::new();
        for (sub_category, (sub_count, sub_total_cents)) in sub_categories {
            sub_result.insert(
                sub_category.to_owned(),
                json!({
                    "count": sub_count,
                    "total_cents": sub_total_cents,
                }),
            );
        }
        result.insert(
            category.to_owned(),
            json!({
                "count": count,
                "total_cents": total_cents,
                "average_cents": average_total_cents(total_cents, count),
                "sub_categories": sub_result,
            }),
        );
    }
    Value::Object(result)
}

fn statistics_analyzer_by_type(bills: &[StatisticsBillInput]) -> Value {
    let mut by_type: BTreeMap<&str, (usize, i64)> = BTreeMap::new();
    for bill in bills {
        let entry = by_type.entry(&bill.bill_type).or_default();
        entry.0 += 1;
        entry.1 += bill.amount_cents;
    }
    let mut result = serde_json::Map::new();
    for (bill_type, (count, total_cents)) in by_type {
        result.insert(
            bill_type.to_owned(),
            json!({
                "count": count,
                "total_cents": total_cents,
                "average_cents": average_total_cents(total_cents, count),
            }),
        );
    }
    Value::Object(result)
}

fn statistics_analyzer_report_trend(bills: &[StatisticsBillInput], period: &str) -> Vec<Value> {
    let mut buckets: HashMap<NaiveDate, (i64, i64)> = HashMap::new();
    for (date, bill) in dated_bills(bills) {
        let bucket_date = match period {
            "quarter" => {
                let days_until_sunday = 6_i64 - i64::from(date.weekday().num_days_from_monday());
                date + Duration::days(days_until_sunday)
            }
            "year" => last_day_of_month(date.year(), date.month()).unwrap_or(date),
            _ => date,
        };
        let entry = buckets.entry(bucket_date).or_default();
        if is_income_type(&bill.bill_type) {
            entry.0 += bill.amount_cents;
        } else if is_expense_type(&bill.bill_type) {
            entry.1 += bill.amount_cents;
        }
    }
    // 每个周期只格式化一次，保留原响应的日期文本排序。
    let mut buckets: Vec<_> = buckets
        .into_iter()
        .map(|(date, totals)| (format_date(date), totals))
        .collect();
    buckets.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    buckets
        .into_iter()
        .map(|(date, (income_cents, expense_cents))| {
            json!({
                "date": date,
                "income_cents": income_cents,
                "expense_cents": expense_cents,
                "net_cents": income_cents + expense_cents,
            })
        })
        .collect()
}

fn statistics_analyzer_top_bills(
    bills: &[StatisticsBillInput],
    bill_type: &str,
    limit: usize,
    include_category: bool,
) -> Vec<Value> {
    // 堆顶为当前入选项中排名最低的一笔。同额时原始下标小的账单优先。
    let mut rows = BinaryHeap::with_capacity(limit.min(bills.len()));
    for (index, bill) in bills
        .iter()
        .enumerate()
        .filter(|(_, b)| b.bill_type == bill_type)
    {
        let rank = (std::cmp::Reverse(bill.amount_cents.unsigned_abs()), index);
        if rows.len() < limit {
            rows.push(rank);
        } else if let Some(mut last) = rows.peek_mut() {
            if rank < *last {
                *last = rank;
            }
        }
    }
    rows.into_sorted_vec()
        .into_iter()
        .map(|(_, index)| {
            let bill = &bills[index];
            let mut item = serde_json::Map::from_iter([
                (
                    "date".to_string(),
                    json!(bill.date.chars().take(10).collect::<String>()),
                ),
                ("amount_cents".to_string(), json!(bill.amount_cents)),
                ("counterparty".to_string(), json!(bill.counterparty)),
                ("description".to_string(), json!(bill.description)),
            ]);
            if include_category {
                item.insert("category".to_string(), json!(bill.main_category));
            }
            Value::Object(item)
        })
        .collect()
}
