/// 按用户、筛选、分页和排序查询正式账单列表，并返回总数与记录。
pub async fn query_postgres_bills(
    pool: &PostgresPool,
    user_id: i64,
    page: usize,
    page_size: usize,
    filters: &BillFilters,
) -> DbResult<BillPage> {
    let total = count_postgres_bills(pool, user_id, filters).await?;
    let mut query = postgres_bill_page_query(
        user_id,
        filters,
        page.max(1),
        page_size.clamp(1, LEDGER_PAGE_SIZE_LIMIT),
        BillProjection::Record,
    );
    let bills = query
        .build()
        .try_map(bill_record_from_postgres_row)
        .fetch_all(pool)
        .await?;
    Ok(BillPage { bills, total })
}

/// 独立筛选、排序并限制每个对账账单窗口，有期初窗口时共用一个只读快照。
/// 不传期初筛选时仅查询本期，返回空的期初窗口。
/// 期初只返回 typed ledger 数据，且保留目标金额缺失与显式零的差异。
pub async fn list_postgres_reconciliation_bill_windows(
    pool: &PostgresPool,
    user_id: i64,
    limit: usize,
    current_filters: &BillFilters,
    opening_filters: Option<&BillFilters>,
) -> DbResult<PostgresReconciliationBillWindows> {
    let Some(opening_filters) = opening_filters else {
        let current = fetch_reconciliation_bill_window(
            pool,
            user_id,
            limit,
            current_filters,
            reconciliation_bill_row_from_postgres_row,
        )
        .await?;
        return Ok(PostgresReconciliationBillWindows {
            current,
            opening: Vec::new(),
        });
    };

    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let current = fetch_reconciliation_bill_window(
        &mut *tx,
        user_id,
        limit,
        current_filters,
        reconciliation_bill_row_from_postgres_row,
    )
    .await?;
    let opening =
        fetch_reconciliation_bill_window(&mut *tx, user_id, limit, opening_filters, |row| {
            reconciliation_bill_from_postgres_row(&row)
        })
        .await?;
    tx.commit().await?;
    Ok(PostgresReconciliationBillWindows { current, opening })
}

async fn fetch_reconciliation_bill_window<'e, T: Send + Unpin>(
    executor: impl PgExecutor<'e>,
    user_id: i64,
    limit: usize,
    filters: &BillFilters,
    map_row: impl FnMut(PgRow) -> sqlx::Result<T> + Send,
) -> DbResult<Vec<T>> {
    let mut query = postgres_bill_list_query(user_id, filters, Some(limit), BillProjection::Record);
    let bills = query.build().try_map(map_row).fetch_all(executor).await?;
    Ok(bills)
}

/// 从单条 SELECT 的快照倒序读取当前用户的未删除正式账单，可选限制行数。
pub async fn list_postgres_bill_records_snapshot(
    pool: &PostgresPool,
    user_id: i64,
    limit: Option<usize>,
) -> DbResult<Vec<BillRecord>> {
    let mut query = postgres_bill_list_query(
        user_id,
        &BillFilters::default(),
        limit,
        BillProjection::Record,
    );
    let bills = query
        .build()
        .try_map(bill_record_from_postgres_row)
        .fetch_all(pool)
        .await?;
    Ok(bills)
}

async fn count_postgres_bills(
    pool: &PostgresPool,
    user_id: i64,
    filters: &BillFilters,
) -> DbResult<i64> {
    let mut count_builder =
        QueryBuilder::<Postgres>::new("SELECT COUNT(*)::BIGINT AS total FROM bills b");
    if bill_filters_require_categories(filters) {
        count_builder
            .push(" LEFT JOIN categories c ON c.user_id = b.user_id AND c.id = b.category_id");
    }
    count_builder.push(" WHERE b.user_id = ");
    count_builder.push_bind(user_id);
    count_builder.push(" AND b.is_deleted = false");
    push_bill_filters(&mut count_builder, user_id, filters);
    let total = count_builder
        .build()
        .fetch_one(pool)
        .await?
        .try_get::<i64, _>("total")?;

    Ok(total)
}

enum BillProjection {
    Record,
    Ledger,
}

fn postgres_bill_page_query(
    user_id: i64,
    filters: &BillFilters,
    page: usize,
    page_size: usize,
    projection: BillProjection,
) -> QueryBuilder<'static, Postgres> {
    let mut query = postgres_bill_list_query(user_id, filters, Some(page_size), projection);
    if page > 1 {
        let offset = (page - 1).saturating_mul(page_size);
        query
            .push(" OFFSET ")
            .push_bind(i64::try_from(offset).unwrap_or(i64::MAX));
    }
    query
}

fn postgres_bill_list_query(
    user_id: i64,
    filters: &BillFilters,
    limit: Option<usize>,
    projection: BillProjection,
) -> QueryBuilder<'static, Postgres> {
    let mut list_builder = QueryBuilder::<Postgres>::new(
        "SELECT b.id, b.occurred_at, b.transaction_type, b.amount_cents, b.description,
            b.account_id, b.source_account_id, b.target_account_id, b.transfer_target_account_id,
            b.category_id, c.path AS category_path, c.name AS category_name, ",
    );
    list_builder.push(match projection {
        BillProjection::Record => {
            "b.user_id, b.merchant, b.payment_method, b.standard_payload,
            b.source_hash, b.created_at, b.updated_at"
        }
        // Use JSON rather than ->> to keep non-string labels and JSON null distinguishable.
        BillProjection::Ledger => {
            "b.standard_payload->'main_category' AS payload_main,
            b.standard_payload->'sub_category' AS payload_sub,
            COALESCE(b.standard_payload->'destination_amount_cents',
                     b.standard_payload->'destinationAmountCents') AS destination_amount"
        }
    });
    list_builder.push(
        " FROM bills b LEFT JOIN categories c ON c.user_id = b.user_id AND c.id = b.category_id
          WHERE b.user_id = ",
    );
    list_builder.push_bind(user_id);
    list_builder.push(" AND b.is_deleted = false");
    push_bill_filters(&mut list_builder, user_id, filters);
    list_builder.push(" ORDER BY b.occurred_at DESC, b.id DESC");
    if let Some(limit) = limit {
        list_builder.push(" LIMIT ");
        list_builder.push_bind(i64::try_from(limit).unwrap_or(i64::MAX));
    }
    list_builder
}

#[tracing::instrument(level = "debug", skip_all)]
/// 在当前用户范围内读取单笔正式账单详情。
pub async fn get_postgres_bill_by_id(
    pool: &PostgresPool,
    user_id: i64,
    bill_id: i64,
) -> DbResult<Option<BillRecord>> {
    let row = sqlx::query(
        r#"
        SELECT b.id, b.user_id, b.occurred_at, b.transaction_type, b.amount_cents,
            b.merchant, b.description, b.payment_method,
            c.path AS category_path, c.name AS category_name,
            b.standard_payload, b.source_hash, b.created_at, b.updated_at,
            b.account_id, b.source_account_id, b.target_account_id,
            b.transfer_target_account_id, b.category_id
        FROM bills b
        LEFT JOIN categories c ON c.user_id = b.user_id AND c.id = b.category_id
        WHERE b.user_id = $1 AND b.id = $2 AND b.is_deleted = false
        "#,
    )
    .bind(user_id)
    .bind(bill_id)
    .fetch_optional(pool)
    .await?;
    row.map(bill_record_from_postgres_row)
        .transpose()
        .map_err(DbError::from)
}
