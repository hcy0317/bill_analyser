/// 插入单条 preview draft 并立即执行身份校验，主要用于测试和小批量兼容入口。
#[tracing::instrument(level = "debug", skip_all)]
pub fn insert_preview_bill(
    pool: &PostgresPool,
    session_id: &str,
    user_id: UserId,
    draft: &ImportPreviewDraft,
) -> DbResult<i64> {
    block_on_db(async move {
        let user_id = user_id_i64(user_id)?;
        let mut tx = pool.begin().await?;
        let session_db_id =
            lock_active_import_session_on_tx(&mut tx, session_id, user_id).await?;
        let identity_maps = load_import_identity_maps_on_tx(&mut tx, user_id).await?;
        let id =
            insert_preview_row_async(&mut tx, session_db_id, user_id, draft, &identity_maps)
                .await?;
        update_session_preview_count(&mut tx, session_db_id, user_id).await?;
        tx.commit().await?;
        Ok(id)
    })
}

/// 批量插入不带来源主行链接的 preview drafts，并刷新 session preview 计数。
#[tracing::instrument(level = "debug", skip_all)]
pub fn insert_preview_bills_batch(
    pool: &PostgresPool,
    session_id: &str,
    user_id: UserId,
    drafts: &[ImportPreviewDraft],
) -> DbResult<usize> {
    insert_preview_bills_batch_inner(pool, session_id, user_id, drafts, None, false)
        .map(|result| result.inserted_preview)
}

/// 追加带可选来源版本证据的 preview drafts，不清理现有 materialization。
#[tracing::instrument(level = "debug", skip_all)]
pub fn insert_preview_bills_batch_with_base_rows(
    pool: &PostgresPool,
    session_id: &str,
    user_id: UserId,
    drafts: &[ImportPreviewDraft],
    base_rows: &[Option<ImportPreviewBaseRow>],
) -> DbResult<usize> {
    insert_preview_bills_batch_inner(pool, session_id, user_id, drafts, Some(base_rows), false)
        .map(|result| result.inserted_preview)
}

#[derive(Debug)]
pub struct Stage2PreviewBatchResult {
    pub inserted_preview: usize,
    pub elapsed_preview_clear_ms: u128,
    pub elapsed_preview_writer_ms: u128,
}

/// 在同一个会话事务中重查来源版本、按需清理旧 materialization 并写入 Stage 2 预览。
/// 跨会话标准行、过期的必需来源证明或失效的必需来源账户都会阻止整批发布；过期的可选链接只会被省略。
#[tracing::instrument(level = "debug", skip_all)]
pub fn publish_stage2_preview_batch(
    pool: &PostgresPool,
    session_id: &str,
    user_id: UserId,
    drafts: &[ImportPreviewDraft],
    base_rows: &[Option<ImportPreviewBaseRow>],
    replace_existing: bool,
) -> DbResult<Stage2PreviewBatchResult> {
    insert_preview_bills_batch_inner(
        pool,
        session_id,
        user_id,
        drafts,
        Some(base_rows),
        replace_existing,
    )
}

fn insert_preview_bills_batch_inner(
    pool: &PostgresPool,
    session_id: &str,
    user_id: UserId,
    drafts: &[ImportPreviewDraft],
    base_rows: Option<&[Option<ImportPreviewBaseRow>]>,
    replace_existing: bool,
) -> DbResult<Stage2PreviewBatchResult> {
    block_on_db(async move {
        let total_started_at = std::time::Instant::now();
        let user_id = user_id_i64(user_id)?;
        let transaction_begin_started_at = std::time::Instant::now();
        let mut tx = pool.begin().await?;
        let elapsed_transaction_begin_ms = transaction_begin_started_at.elapsed().as_millis();
        let session_lock_started_at = std::time::Instant::now();
        let session_db_id = lock_active_import_session_on_tx(&mut tx, session_id, user_id).await?;
        let elapsed_session_lock_ms = session_lock_started_at.elapsed().as_millis();
        // 来源重新暂存也持有该会话锁，校验后的来源版本在本事务写入前不会变化。
        let base_row_ids = if let Some(base_rows) = base_rows {
            let ids = resolve_preview_base_row_ids_on_tx(
                &mut tx,
                session_db_id,
                user_id,
                drafts.len(),
                base_rows,
            )
            .await?;
            lock_required_preview_source_accounts_on_tx(&mut tx, user_id, drafts, base_rows)
                .await?;
            Some(ids)
        } else {
            None
        };
        let elapsed_preview_clear = if replace_existing {
            let clear_started_at = std::time::Instant::now();
            clear_import_preview_materialization_state_on_tx(&mut tx, session_db_id, user_id)
                .await?;
            clear_started_at.elapsed()
        } else {
            std::time::Duration::ZERO
        };
        let insert_timing = if drafts.is_empty() {
            None
        } else {
            let write_timing = insert_preview_rows_batch_async(
                &mut tx,
                session_db_id,
                user_id,
                drafts,
                base_row_ids.as_deref(),
            )
            .await?;
            let counter_refresh_started_at = std::time::Instant::now();
            update_session_preview_count(&mut tx, session_db_id, user_id).await?;
            let elapsed_counter_refresh_ms = counter_refresh_started_at.elapsed().as_millis();
            Some((write_timing, elapsed_counter_refresh_ms))
        };
        let commit_started_at = std::time::Instant::now();
        tx.commit().await?;
        let elapsed_commit_ms = commit_started_at.elapsed().as_millis();
        let elapsed_preview_writer_ms = total_started_at
            .elapsed()
            .saturating_sub(elapsed_preview_clear)
            .as_millis();
        if let Some((write_timing, elapsed_counter_refresh_ms)) = insert_timing {
            tracing::info!(
                target: "bill_analyser::import_preview_write",
                operation = "insert_preview_bills_batch",
                preview_rows = write_timing.preview_rows,
                query_chunks = write_timing.query_chunks,
                elapsed_transaction_begin_ms,
                elapsed_session_lock_ms,
                elapsed_identity_load_ms = write_timing.elapsed_identity_load_ms,
                elapsed_draft_clone_ms = write_timing.elapsed_draft_clone_ms,
                elapsed_identity_validation_ms = write_timing.elapsed_identity_validation_ms,
                elapsed_row_encode_ms = write_timing.elapsed_row_encode_ms,
                elapsed_query_build_ms = write_timing.elapsed_query_build_ms,
                elapsed_query_execute_ms = write_timing.elapsed_query_execute_ms,
                elapsed_signal_shadow_ms = write_timing.elapsed_signal_shadow_ms,
                elapsed_counter_refresh_ms,
                elapsed_commit_ms,
                elapsed_total_ms = elapsed_preview_writer_ms,
                "preview batch insert complete"
            );
        }
        Ok(Stage2PreviewBatchResult {
            inserted_preview: drafts.len(),
            elapsed_preview_clear_ms: elapsed_preview_clear.as_millis(),
            elapsed_preview_writer_ms,
        })
    })
}

// Only trusted Stage 2 parser defaults require a current source. Lock their accounts
// through insertion so normal identity validation cannot remove the chosen account while
// leaving its auto-applied feedback behind. Caller has already checked row/draft alignment.
async fn lock_required_preview_source_accounts_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    user_id: i64,
    drafts: &[ImportPreviewDraft],
    base_rows: &[Option<ImportPreviewBaseRow>],
) -> DbResult<()> {
    let mut account_ids = BTreeSet::new();
    for (draft, base_row) in drafts.iter().zip(base_rows) {
        if base_row.as_ref().is_some_and(|row| row.require_current) {
            let account_id = draft
                .preview_source_account_id
                .filter(|&id| id > 0)
                .ok_or(DbError::PreviewSourceConflict)?;
            account_ids.insert(account_id);
        }
    }
    if account_ids.is_empty() {
        return Ok(());
    }
    let account_ids = account_ids.into_iter().collect::<Vec<_>>();
    let active_ids = sqlx::query_scalar::<_, i64>(
        "SELECT id FROM accounts WHERE user_id = $1 AND id = ANY($2) AND is_active ORDER BY id FOR SHARE",
    )
    .bind(user_id)
    .bind(&account_ids[..])
    .fetch_all(&mut **tx)
    .await?;
    if active_ids.len() != account_ids.len() {
        return Err(DbError::PreviewSourceConflict);
    }
    Ok(())
}

fn collect_preview_base_row_ids(
    draft_count: usize,
    base_rows: &[Option<ImportPreviewBaseRow>],
) -> DbResult<Vec<i64>> {
    if base_rows.len() != draft_count {
        return Err(DbError::InvalidOperation(
            "preview base row count does not match draft count".to_string(),
        ));
    }
    let mut linked_ids: Vec<_> = base_rows
        .iter()
        .flatten()
        .map(|row| row.standard_row_id)
        .collect();
    linked_ids.sort_unstable();
    if linked_ids.windows(2).any(|ids| ids[0] == ids[1]) {
        return Err(DbError::InvalidOperation(
            "duplicate preview base row in batch".to_string(),
        ));
    }
    Ok(linked_ids)
}

async fn resolve_preview_base_row_ids_on_tx(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    session_db_id: i64,
    user_id: i64,
    draft_count: usize,
    base_rows: &[Option<ImportPreviewBaseRow>],
) -> DbResult<Vec<Option<i64>>> {
    let linked_ids = collect_preview_base_row_ids(draft_count, base_rows)?;
    if linked_ids.is_empty() {
        return Ok(vec![None; draft_count]);
    }
    let scoped_rows = sqlx::query_as::<_, (i64, i64, i64)>(
        r#"
        SELECT r.id, s.id, s.version
        FROM import_standard_rows AS r
        JOIN import_sources AS s
          ON s.id = r.source_id AND s.session_id = r.session_id AND s.user_id = r.user_id
        WHERE r.session_id = $1 AND r.user_id = $2 AND r.id = ANY($3)
        "#,
    )
    .bind(session_db_id)
    .bind(user_id)
    .bind(&linked_ids[..])
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .map(|(row_id, source_id, source_version)| (row_id, (source_id, source_version)))
    .collect();
    resolve_preview_base_row_ids(base_rows, &scoped_rows)
}

fn resolve_preview_base_row_ids(
    base_rows: &[Option<ImportPreviewBaseRow>],
    scoped_rows: &BTreeMap<i64, (i64, i64)>,
) -> DbResult<Vec<Option<i64>>> {
    base_rows
        .iter()
        .map(|base_row| {
            let Some(base_row) = base_row else {
                return Ok(None);
            };
            let &(source_id, source_version) =
                scoped_rows.get(&base_row.standard_row_id).ok_or_else(|| {
                    DbError::InvalidOperation(
                        "preview base row not found in import session".to_string(),
                    )
                })?;
            let current =
                source_id == base_row.source_id && source_version == base_row.source_version;
            if !current && base_row.require_current {
                return Err(DbError::PreviewSourceConflict);
            }
            Ok(current.then_some(base_row.standard_row_id))
        })
        .collect()
}

async fn insert_preview_row_async(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    session_db_id: i64,
    user_id: i64,
    draft: &ImportPreviewDraft,
    identity_maps: &ImportIdentityMaps,
) -> DbResult<i64> {
    let mut draft = draft.clone();
    apply_identity_validation_to_draft(&mut draft, identity_maps);
    let payload = preview_payload_from_draft(&draft);
    let amount_cents = draft.preview_amount_cents.abs();
    let direction = if draft.preview_type == "收入" || draft.preview_type == "income" {
        "income"
    } else {
        "expense"
    };
    let signal_projection = import_preview_signal_projection_from_payload(&payload)?;
    let mut query = build_preview_row_insert_returning_query(
        session_db_id,
        user_id,
        &draft,
        payload.to_string(),
        signal_projection,
        amount_cents,
        direction,
    );
    let id = query
        .build()
        .fetch_one(&mut **tx)
        .await?
        .try_get("id")?;
    observe_import_preview_signal_projection_parity(tx, &[id], "preview_insert_single").await?;
    Ok(id)
}

fn build_preview_row_insert_returning_query(
    session_db_id: i64,
    user_id: i64,
    draft: &ImportPreviewDraft,
    preview_payload: String,
    signal_projection: ImportPreviewSignalProjection,
    amount_cents: i64,
    direction: &str,
) -> QueryBuilder<'static, Postgres> {
    let mut query = QueryBuilder::<Postgres>::new(
        r#"
        INSERT INTO import_preview_rows (
            session_id, user_id, page_sort_key, operation_kind, selected,
            signal_summary, merged_source_ids, occurred_at, amount_cents,
            direction, transaction_type, account_id, transfer_target_account_id, category_id,
            merchant, payment_method, description, preview_payload,
            signal_parser, signal_platform_duplicate, signal_transfer, signal_history,
            signal_learning, signal_llm, signal_projection_version, created_at, updated_at
        ) VALUES (
        "#,
    );
    query.push_bind(session_db_id);
    query.push(", ");
    query.push_bind(user_id);
    query.push(", ");
    query.push_bind(format!(
        "{}:{}",
        normalize_bill_date_text(&draft.preview_date),
        draft.preview_counterparty
    ));
    query.push(", 'insert', ");
    query.push_bind(draft.preview_selected);
    query.push(", '[]'::jsonb, ");
    query.push_bind(draft.dedup_source_ids.clone());
    query.push(", ");
    query.push_bind(normalize_bill_date_text(&draft.preview_date));
    query.push("::timestamptz, ");
    query.push_bind(amount_cents);
    query.push(", ");
    query.push_bind(direction.to_string());
    query.push(", ");
    query.push_bind(draft.preview_type.clone());
    query.push(", ");
    query.push_bind(draft.preview_source_account_id);
    query.push(", ");
    query.push_bind(draft.preview_destination_account_id);
    query.push(", ");
    query.push_bind(draft.category_id);
    query.push(", ");
    query.push_bind(draft.preview_counterparty.clone());
    query.push(", ");
    query.push_bind(draft.preview_payment_method.clone());
    query.push(", ");
    query.push_bind(draft.preview_description.clone());
    query.push(", ");
    query.push_bind(preview_payload);
    query.push("::jsonb, ");
    query.push_bind(signal_projection.parser);
    query.push(", ");
    query.push_bind(signal_projection.platform_duplicate);
    query.push(", ");
    query.push_bind(signal_projection.transfer);
    query.push(", ");
    query.push_bind(signal_projection.history);
    query.push(", ");
    query.push_bind(signal_projection.learning);
    query.push(", ");
    query.push_bind(signal_projection.llm);
    query.push(", ");
    query.push_bind(signal_projection.version);
    query.push(", now(), now()) RETURNING id");
    query
}

struct PreviewRowBatchValue {
    base_standard_row_id: Option<i64>,
    page_sort_key: String,
    selected: bool,
    merged_source_ids: Vec<i64>,
    occurred_at: String,
    amount_cents: i64,
    direction: String,
    transaction_type: String,
    account_id: Option<i64>,
    transfer_target_account_id: Option<i64>,
    category_id: Option<i64>,
    merchant: String,
    payment_method: String,
    description: String,
    preview_payload: String,
    signal_projection: ImportPreviewSignalProjection,
}

fn preview_row_batch_value_from_draft(
    draft: &ImportPreviewDraft,
) -> DbResult<PreviewRowBatchValue> {
    let payload = preview_payload_from_draft(draft);
    let signal_projection = import_preview_signal_projection_from_payload(&payload)?;
    let amount_cents = draft.preview_amount_cents.abs();
    let occurred_at = normalize_bill_date_text(&draft.preview_date);
    Ok(PreviewRowBatchValue {
        base_standard_row_id: None,
        page_sort_key: format!("{}:{}", occurred_at, draft.preview_counterparty),
        selected: draft.preview_selected,
        merged_source_ids: draft.dedup_source_ids.clone(),
        occurred_at,
        amount_cents,
        direction: if draft.preview_type == "收入" || draft.preview_type == "income" {
            "income".to_string()
        } else {
            "expense".to_string()
        },
        transaction_type: draft.preview_type.clone(),
        account_id: draft.preview_source_account_id,
        transfer_target_account_id: draft.preview_destination_account_id,
        category_id: draft.category_id,
        merchant: draft.preview_counterparty.clone(),
        payment_method: draft.preview_payment_method.clone(),
        description: draft.preview_description.clone(),
        preview_payload: payload.to_string(),
        signal_projection,
    })
}

#[derive(Debug, Clone, Default)]
struct ImportIdentityMaps {
    active_accounts: BTreeSet<i64>,
    account_currencies: BTreeMap<i64, String>,
    active_categories: BTreeMap<i64, Option<i64>>,
}

impl ImportIdentityMaps {
    fn same_verified_account_currency(&self, src: Option<i64>, dst: Option<i64>) -> Option<bool> {
        let (Some(src_id), Some(dst_id)) = (src, dst) else {
            return None;
        };
        let src_code = self
            .account_currencies
            .get(&src_id)
            .and_then(|value| bill_analyser_core::CurrencyCode::parse(value).ok());
        let dst_code = self
            .account_currencies
            .get(&dst_id)
            .and_then(|value| bill_analyser_core::CurrencyCode::parse(value).ok());
        Some(src_code.is_some() && src_code == dst_code)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct PreviewRowsBatchWriteTiming {
    preview_rows: usize,
    query_chunks: usize,
    elapsed_identity_load_ms: u128,
    elapsed_draft_clone_ms: u128,
    elapsed_identity_validation_ms: u128,
    elapsed_row_encode_ms: u128,
    elapsed_query_build_ms: u128,
    elapsed_query_execute_ms: u128,
    elapsed_signal_shadow_ms: u128,
}

async fn insert_preview_rows_batch_async(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    session_db_id: i64,
    user_id: i64,
    drafts: &[ImportPreviewDraft],
    base_row_ids: Option<&[Option<i64>]>,
) -> DbResult<PreviewRowsBatchWriteTiming> {
    let identity_load_started_at = std::time::Instant::now();
    let identity_maps = load_import_identity_maps_on_tx(tx, user_id).await?;
    let elapsed_identity_load_ms = identity_load_started_at.elapsed().as_millis();
    let draft_clone_started_at = std::time::Instant::now();
    let mut drafts = drafts.to_vec();
    let elapsed_draft_clone_ms = draft_clone_started_at.elapsed().as_millis();
    let identity_validation_started_at = std::time::Instant::now();
    for draft in &mut drafts {
        apply_identity_validation_to_draft(draft, &identity_maps);
    }
    let elapsed_identity_validation_ms = identity_validation_started_at.elapsed().as_millis();
    let row_encode_started_at = std::time::Instant::now();
    let rows = drafts
        .iter()
        .enumerate()
        .map(|(index, draft)| {
            let mut row = preview_row_batch_value_from_draft(draft)?;
            row.base_standard_row_id = base_row_ids.and_then(|ids| ids[index]);
            Ok(row)
        })
        .collect::<DbResult<Vec<_>>>()?;
    let elapsed_row_encode_ms = row_encode_started_at.elapsed().as_millis();
    let mut shadow_sample_ids = Vec::with_capacity(
        rows.len()
            .min(IMPORT_PREVIEW_SIGNAL_SHADOW_SAMPLE_SIZE),
    );
    let mut query_chunks = 0usize;
    let mut elapsed_query_build_ms = 0u128;
    let mut elapsed_query_execute_ms = 0u128;
    for chunk in rows.chunks(IMPORT_PREVIEW_BULK_INSERT_CHUNK_SIZE) {
        query_chunks = query_chunks.saturating_add(1);
        let capture_shadow_ids =
            shadow_sample_ids.len() < IMPORT_PREVIEW_SIGNAL_SHADOW_SAMPLE_SIZE;
        let query_build_started_at = std::time::Instant::now();
        let mut query = build_preview_rows_insert_query(
            session_db_id,
            user_id,
            chunk,
            capture_shadow_ids,
        );
        elapsed_query_build_ms = elapsed_query_build_ms
            .saturating_add(query_build_started_at.elapsed().as_millis());
        let query_execute_started_at = std::time::Instant::now();
        if capture_shadow_ids {
            let inserted = query.build().fetch_all(&mut **tx).await?;
            for row in inserted.iter().take(
                IMPORT_PREVIEW_SIGNAL_SHADOW_SAMPLE_SIZE.saturating_sub(shadow_sample_ids.len()),
            ) {
                shadow_sample_ids.push(row.try_get::<i64, _>("id")?);
            }
        } else {
            query.build().execute(&mut **tx).await?;
        }
        elapsed_query_execute_ms = elapsed_query_execute_ms
            .saturating_add(query_execute_started_at.elapsed().as_millis());
    }
    let signal_shadow_started_at = std::time::Instant::now();
    observe_import_preview_signal_projection_parity(
        tx,
        &shadow_sample_ids,
        "preview_insert_batch",
    )
    .await?;
    let elapsed_signal_shadow_ms = signal_shadow_started_at.elapsed().as_millis();
    Ok(PreviewRowsBatchWriteTiming {
        preview_rows: rows.len(),
        query_chunks,
        elapsed_identity_load_ms,
        elapsed_draft_clone_ms,
        elapsed_identity_validation_ms,
        elapsed_row_encode_ms,
        elapsed_query_build_ms,
        elapsed_query_execute_ms,
        elapsed_signal_shadow_ms,
    })
}

fn build_preview_rows_insert_query<'a>(
    session_db_id: i64,
    user_id: i64,
    rows: &'a [PreviewRowBatchValue],
    capture_shadow_ids: bool,
) -> QueryBuilder<'a, Postgres> {
    let mut query = QueryBuilder::<Postgres>::new(if capture_shadow_ids {
        "WITH inserted AS ("
    } else {
        ""
    });
    query.push(
        r#"
        INSERT INTO import_preview_rows (
            session_id, user_id, base_standard_row_id, page_sort_key, operation_kind, selected,
            signal_summary, merged_source_ids, occurred_at, amount_cents,
            direction, transaction_type, account_id, transfer_target_account_id, category_id,
            merchant, payment_method, description, preview_payload,
            signal_parser, signal_platform_duplicate, signal_transfer, signal_history,
            signal_learning, signal_llm, signal_projection_version, created_at, updated_at
        )
        "#,
    );
    query.push_values(rows, |mut row, value| {
        row.push_bind(session_db_id)
            .push_bind(user_id)
            .push_bind(value.base_standard_row_id)
            .push_bind(&value.page_sort_key)
            .push("'insert'")
            .push_bind(value.selected)
            .push("'[]'::jsonb")
            .push_bind(&value.merged_source_ids)
            .push_bind(&value.occurred_at)
            .push_unseparated("::timestamptz")
            .push_bind(value.amount_cents)
            .push_bind(&value.direction)
            .push_bind(&value.transaction_type)
            .push_bind(value.account_id)
            .push_bind(value.transfer_target_account_id)
            .push_bind(value.category_id)
            .push_bind(&value.merchant)
            .push_bind(&value.payment_method)
            .push_bind(&value.description)
            .push_bind(&value.preview_payload)
            .push_unseparated("::jsonb")
            .push_bind(value.signal_projection.parser)
            .push_bind(value.signal_projection.platform_duplicate)
            .push_bind(value.signal_projection.transfer)
            .push_bind(value.signal_projection.history)
            .push_bind(value.signal_projection.learning)
            .push_bind(value.signal_projection.llm)
            .push_bind(value.signal_projection.version)
            .push("now()")
            .push("now()");
    });
    if capture_shadow_ids {
        query.push(" RETURNING id) SELECT id FROM inserted ORDER BY id ASC LIMIT ");
        query.push(IMPORT_PREVIEW_SIGNAL_SHADOW_SAMPLE_SIZE);
    }
    query
}

async fn load_preview_rows(
    pool: &PostgresPool,
    session_db_id: i64,
    user_id: i64,
    selected_only: bool,
) -> DbResult<Vec<ImportPreviewRow>> {
    let selected_clause = if selected_only {
        " AND p.selected = true"
    } else {
        ""
    };
    let rows = sqlx::query(&format!(
        "SELECT p.*, s.session_key FROM import_preview_rows p JOIN import_sessions s ON s.id = p.session_id WHERE p.session_id = $1 AND p.user_id = $2{selected_clause} ORDER BY p.occurred_at ASC, p.id ASC"
    ))
    .bind(session_db_id)
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    rows.iter().map(preview_from_pg_row).collect()
}

async fn update_session_preview_count(
    tx: &mut sqlx::Transaction<'_, Postgres>,
    session_db_id: i64,
    user_id: i64,
) -> DbResult<()> {
    refresh_import_session_counters_on_tx(tx, session_db_id, user_id).await
}

fn preview_payload_from_draft(draft: &ImportPreviewDraft) -> Value {
    json!({
        "preview_date": normalize_bill_date_text(&draft.preview_date),
        "preview_type": draft.preview_type,
        "preview_amount_cents": draft.preview_amount_cents,
        "preview_destination_amount_cents": draft.preview_destination_amount_cents,
        "category_id": draft.category_id,
        "categoryId": draft.category_id,
        "preview_main_category": draft.preview_main_category,
        "preview_sub_category": draft.preview_sub_category,
        "preview_source_account_id": draft.preview_source_account_id,
        "preview_destination_account_id": draft.preview_destination_account_id,
        "preview_counterparty": draft.preview_counterparty,
        "preview_payment_method": draft.preview_payment_method,
        "preview_description": draft.preview_description,
        "preview_parser_id": draft.preview_parser_id,
        "preview_parser_tags": draft.preview_parser_tags.clone().unwrap_or_else(|| json!([])),
        "preview_recurring_id": draft.preview_recurring_id,
        "preview_recurring_name": draft.preview_recurring_name,
        "preview_recurring_candidate_count": draft.preview_recurring_candidate_count,
        "preview_recurring_match_score": draft.preview_recurring_match_score,
        "preview_recurring_match_reasons": draft.preview_recurring_match_reasons,
        "preview_recurring_matched_date": draft.preview_recurring_matched_date,
        "preview_selected": draft.preview_selected,
        "dedup_type": draft.dedup_type,
        "dedup_source_ids": draft.dedup_source_ids,
        "preview_matching_feedback": draft.preview_matching_feedback,
    })
}
