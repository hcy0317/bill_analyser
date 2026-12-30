// 只在本次请求内建立一次身份索引。账单按已知来源账户优先、渠道名兜底。
struct CategoryStatisticsIndex<'a> {
    categories: HashMap<String, String>,
    account_ids: BTreeMap<i64, String>,
    accounts_by_name: BTreeMap<&'a str, i64>,
}

impl<'a> CategoryStatisticsIndex<'a> {
    fn new(categories: &[StatisticsCategoryInput], accounts: &'a [StatisticsAccountInput]) -> Self {
        Self {
            categories: categories
                .iter()
                .map(|category| {
                    let mut key = String::new();
                    write_category_key(&mut key, &category.main_category, &category.sub_category);
                    (key, category.id.to_string())
                })
                .collect(),
            account_ids: accounts.iter().map(|a| (a.id, a.id.to_string())).collect(),
            accounts_by_name: accounts.iter().map(|a| (a.name.as_str(), a.id)).collect(),
        }
    }

    fn account_id(&self, bill: &StatisticsBillInput) -> &str {
        self.account_ids
            .get(&bill.source_account_id.unwrap_or(0))
            .or_else(|| {
                let id = self.accounts_by_name.get(bill.channel.as_str())?;
                self.account_ids.get(id)
            })
            .map(String::as_str)
            .unwrap_or("0")
    }

    fn category_id(&self, bill: &StatisticsBillInput, key: &mut String) -> &str {
        write_category_key(key, &bill.main_category, &bill.sub_category);
        self.categories.get(key).map(String::as_str).unwrap_or("0")
    }
}

// 沿用原有的连字符拼接语义，包括分类名本身带连字符时的同键覆盖规则。
fn write_category_key(key: &mut String, main: &str, sub: &str) {
    key.clear();
    key.push_str(main);
    if !sub.is_empty() {
        key.push('-');
        key.push_str(sub);
    }
}

#[derive(Default)]
struct CategoryTotals<'a> {
    amounts: BTreeMap<(&'a str, &'a str), i64>,
    category_key: String,
}

impl<'a> CategoryTotals<'a> {
    fn add(&mut self, index: &'a CategoryStatisticsIndex<'_>, bill: &StatisticsBillInput) {
        let category_id = index.category_id(bill, &mut self.category_key);
        let key = (category_id, index.account_id(bill));
        *self.amounts.entry(key).or_default() += signed_statistics_amount_cents(bill);
    }

    // 以字符串 ID 保持原排序，只有输出的聚合项需要拥有各自的字符串。
    fn into_items(self) -> Vec<CategoryStatisticItem> {
        self.amounts
            .into_iter()
            .map(
                |((category_id, account_id), amount_cents)| CategoryStatisticItem {
                    category_id: category_id.to_owned(),
                    account_id: account_id.to_owned(),
                    amount_cents,
                },
            )
            .collect()
    }
}

/// 按分类和账户组合汇总账单金额，保持统计页明细表所需的 category/account 粒度。
#[tracing::instrument(level = "debug", skip_all)]
pub fn build_category_statistics_items(
    bills: &[StatisticsBillInput],
    categories: &[StatisticsCategoryInput],
    accounts: &[StatisticsAccountInput],
) -> Vec<CategoryStatisticItem> {
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "statistics",
        operation = "build_category_statistics_items",
        "business operation entered"
    );
    let index = CategoryStatisticsIndex::new(categories, accounts);
    let mut totals = CategoryTotals::default();
    for bill in bills {
        totals.add(&index, bill);
    }
    totals.into_items()
}

/// 将分类统计项包装为旧前端兼容的 startTime/endTime/items 响应结构。
#[tracing::instrument(level = "debug", skip_all)]
pub fn build_category_statistics_response(
    start_time: i64,
    end_time: i64,
    items: &[CategoryStatisticItem],
) -> Value {
    json!({
        "success": true,
        "result": {
            "startTime": start_time,
            "endTime": end_time,
            "items": items,
        }
    })
}

/// 按年月范围构造分类趋势桶，缺失月份也返回空桶以稳定图表横轴。
#[tracing::instrument(level = "debug", skip_all)]
pub fn build_category_trend_statistics(
    bills: &[StatisticsBillInput],
    categories: &[StatisticsCategoryInput],
    accounts: &[StatisticsAccountInput],
    range: &StatisticsYearMonthRange,
) -> Vec<CategoryTrendBucket> {
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "statistics",
        operation = "build_category_trend_statistics",
        "business operation entered"
    );
    let index = CategoryStatisticsIndex::new(categories, accounts);
    let mut monthly: BTreeMap<_, CategoryTotals<'_>> = BTreeMap::new();
    for (date, bill) in dated_bills(bills) {
        monthly
            .entry((date.year(), date.month()))
            .or_default()
            .add(&index, bill);
    }

    iter_year_months(
        range.start_year,
        range.start_month,
        range.end_year,
        range.end_month,
    )
    .into_iter()
    .map(|(year, month)| {
        let items = monthly
            .remove(&(year, month))
            .unwrap_or_default()
            .into_items();
        CategoryTrendBucket { year, month, items }
    })
    .collect()
}
