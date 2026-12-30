/// 查询分类统计 payload，按账单、分类和账户上下文构造明细项。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn query_postgres_category_statistics_payload(
    pool: &PostgresPool,
    user_id: UserId,
    filters: &StatisticsBillFilters,
) -> DbResult<Vec<bill_analyser_core::statistics::CategoryStatisticItem>> {
    let user_id = UserScope::new(user_id).bind_value()?;
    let bills = load_postgres_statistics_bills(pool, user_id, filters).await?;
    let categories = load_postgres_statistics_categories(pool, user_id).await?;
    let accounts = load_postgres_statistics_accounts(pool, user_id).await?;
    Ok(build_category_statistics_items(
        &bills,
        &categories,
        &accounts,
    ))
}

/// 查询分类趋势 payload，按年月范围生成分类趋势桶。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn query_postgres_category_trends_payload(
    pool: &PostgresPool,
    user_id: UserId,
    filters: &StatisticsBillFilters,
    range: &StatisticsYearMonthRange,
) -> DbResult<Value> {
    let user_id = UserScope::new(user_id).bind_value()?;
    let bills = load_postgres_statistics_bills(pool, user_id, filters).await?;
    let categories = load_postgres_statistics_categories(pool, user_id).await?;
    let accounts = load_postgres_statistics_accounts(pool, user_id).await?;
    Ok(json!(build_category_trend_statistics(
        &bills,
        &categories,
        &accounts,
        range
    )))
}

/// 查询分类饼图 payload，按主分类汇总账单金额。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn query_postgres_category_pie_payload(
    pool: &PostgresPool,
    user_id: UserId,
    filters: &StatisticsBillFilters,
) -> DbResult<Vec<NameValueStatisticItem>> {
    let user_id = UserScope::new(user_id).bind_value()?;
    let bills = load_postgres_statistics_bills(pool, user_id, filters).await?;
    Ok(build_category_pie_data(&bills))
}

/// 查询商户排行 payload，按交易对手方聚合支出金额和笔数。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn query_postgres_top_merchants_payload(
    pool: &PostgresPool,
    user_id: UserId,
    filters: &StatisticsBillFilters,
    limit: usize,
) -> DbResult<Vec<TopMerchantStatisticItem>> {
    let user_id = UserScope::new(user_id).bind_value()?;
    let mut query = postgres_spending_query(user_id, filters, SpendingProjection::Merchant);
    let mut rows = query.build().fetch(pool);
    let mut totals = MerchantTotals::default();
    while let Some(row) = rows.try_next().await? {
        let amount_cents = signed_postgres_statistics_amount_cents(
            row.try_get("transaction_type")?,
            row.try_get("amount_cents")?,
        )?;
        totals.add(
            row.try_get::<Option<&str>, _>("merchant")?
                .unwrap_or_default(),
            amount_cents,
        );
    }
    Ok(totals.into_ranked(limit))
}
