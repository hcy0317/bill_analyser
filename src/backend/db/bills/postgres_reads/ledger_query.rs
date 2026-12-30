#[derive(Debug, Clone)]
pub struct PostgresLedgerQueries {
    pool: PostgresPool,
}

const LEDGER_PAGE_SIZE_LIMIT: usize = 500;
const MONTH_LEDGER_SIZE_LIMIT: usize = 100_000;

enum LedgerWindow {
    Page,
    Month,
}

impl PostgresLedgerQueries {
    pub fn new(pool: &PostgresPool) -> Self {
        Self { pool: pool.clone() }
    }

    /// 查询当前用户的正式账本，并在 repository 内完成筛选解析、行映射与标签聚合。
    pub async fn list(
        &self,
        principal: UserId,
        query: LedgerListQuery,
    ) -> DbResult<LedgerEntryPage> {
        self.read_window(principal, query, LedgerWindow::Page).await
    }

    /// 查询一个有明确日期边界的完整月份，并拒绝静默返回超过有界上限的部分集合。
    pub async fn list_month(
        &self,
        principal: UserId,
        query: LedgerListQuery,
    ) -> DbResult<LedgerEntryPage> {
        if query.date_from.is_none() || query.date_to.is_none() {
            return Err(DbError::InvalidOperation(
                "monthly ledger query requires a bounded date range".to_string(),
            ));
        }
        self.read_window(principal, query, LedgerWindow::Month)
            .await
    }

    async fn read_window(
        &self,
        principal: UserId,
        query: LedgerListQuery,
        window: LedgerWindow,
    ) -> DbResult<LedgerEntryPage> {
        use futures_util::TryStreamExt;

        let user_id = i64::try_from(principal.get()).map_err(|_| {
            DbError::InvalidOperation("user id exceeds PostgreSQL BIGINT".to_string())
        })?;
        let categories =
            postgres_category_filters_for_ids(&self.pool, user_id, &query.category_ids).await?;
        let filters = BillFilters {
            date_from: query.date_from,
            date_to: query.date_to,
            transaction_type: query.transaction_type,
            flow_direction: query.flow_direction,
            main_category: query.main_category,
            sub_category: query.sub_category,
            batch_id: query.batch_id,
            counterparty: query.counterparty,
            description: query.description,
            keyword: query.keyword,
            account_ids: query.account_ids,
            categories,
            tag_ids: query.tag_ids,
            amount_filter_cents: query.amount_filter_cents,
            ..BillFilters::default()
        };
        let (page, page_size, total) = match window {
            LedgerWindow::Page => (
                query.page.max(1),
                query.page_size.clamp(1, LEDGER_PAGE_SIZE_LIMIT),
                Some(count_postgres_bills(&self.pool, user_id, &filters).await?),
            ),
            LedgerWindow::Month => (1, MONTH_LEDGER_SIZE_LIMIT, None),
        };
        // A complete month obtains its total from the same SELECT. One extra row
        // distinguishes an exact fit from overflow before querying any tags.
        let limit = page_size + usize::from(total.is_none());
        let mut select =
            postgres_bill_page_query(user_id, &filters, page, limit, BillProjection::Ledger);
        let mut items = Vec::new();
        {
            let mut rows = select.build().fetch(&self.pool);
            while let Some(row) = rows.try_next().await? {
                if items.len() == page_size {
                    return Err(DbError::InvalidOperation(format!(
                        "monthly ledger exceeds bounded read limit: {page_size}"
                    )));
                }
                items.push(ledger_entry_from_postgres_row(&row)?);
            }
        }
        let bill_ids: Vec<_> = items.iter().map(|entry| entry.id).collect();
        let mut tags_by_bill = ledger_tags_by_bill_ids(&self.pool, user_id, &bill_ids).await?;
        for entry in &mut items {
            entry.tags = tags_by_bill.remove(&entry.id).unwrap_or_default();
        }

        Ok(LedgerEntryPage {
            total: total.unwrap_or(items.len() as i64),
            items,
            page,
            page_size,
        })
    }
}

async fn ledger_tags_by_bill_ids(
    pool: &PostgresPool,
    user_id: i64,
    bill_ids: &[i64],
) -> DbResult<std::collections::HashMap<i64, Vec<LedgerTag>>> {
    let rows = query_bill_tag_rows(pool, user_id, bill_ids, BillTagProjection::Ledger).await?;
    let mut tags_by_bill = std::collections::HashMap::<i64, Vec<LedgerTag>>::new();
    for row in rows {
        tags_by_bill
            .entry(row.try_get("bill_id")?)
            .or_default()
            .push(LedgerTag {
                id: row.try_get("id")?,
                name: row.try_get("name")?,
            });
    }
    Ok(tags_by_bill)
}

fn ledger_entry_from_postgres_row(row: &PgRow) -> DbResult<LedgerEntry> {
    let transaction_type = TransactionType::from_backend_name(row.try_get("transaction_type")?)
        .map_err(|error| DbError::InvalidOperation(error.to_string()))?;
    let (source_account_id, destination_account_id) = bill_account_ids(row)?;
    let (main_category, sub_category) = bill_category_names_from_parts(
        row.try_get::<Option<Value>, _>("payload_main")?.as_ref(),
        row.try_get::<Option<Value>, _>("payload_sub")?.as_ref(),
        row.try_get("category_path")?,
        row.try_get::<Option<&str>, _>("category_name")?
            .unwrap_or_default(),
    );
    let destination_cents = row
        .try_get::<Option<Value>, _>("destination_amount")?
        .as_ref()
        .and_then(value_to_i64)
        .unwrap_or_default();
    Ok(LedgerEntry {
        id: row.try_get("id")?,
        transaction_type,
        category_id: row
            .try_get::<Option<i64>, _>("category_id")?
            .filter(|id| *id > 0),
        main_category: non_blank_bill_text(Some(main_category)).unwrap_or_default(),
        sub_category: non_blank_bill_text(Some(sub_category)).unwrap_or_default(),
        date: bill_timestamp_text(row.try_get("occurred_at")?),
        amount: Money::from_cents(row.try_get("amount_cents")?),
        destination_amount: Money::from_cents(destination_cents),
        source_account_id,
        destination_account_id,
        tags: Vec::new(),
        description: non_blank_bill_text(row.try_get("description")?).unwrap_or_default(),
    })
}
