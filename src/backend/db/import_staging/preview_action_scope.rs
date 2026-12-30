/// A bounded LLM action reads row bodies only after the authoritative scope fits.
/// Learning's separate selection/preflush contract remains unchanged.
pub enum ImportPreviewBoundedScope<'a> {
    Selected {
        selection_hash: &'a str,
    },
    Explicit {
        preview_ids: &'a [i64],
    },
    Matching {
        filters: &'a ImportPreviewQueryFilters,
    },
}

#[derive(Clone, Copy)]
pub enum ImportPreviewLlmEligibility {
    MissingIdentity,
    RuleEvidence,
}

pub struct ImportPreviewBoundedAction<'a> {
    pub session_id: &'a str,
    pub user_id: UserId,
    pub scope: ImportPreviewBoundedScope<'a>,
    pub patches: &'a [ImportPreviewPatch],
    pub limit: usize,
    pub eligibility: ImportPreviewLlmEligibility,
}

pub struct ImportPreviewBoundedRows {
    pub selected_count: usize,
    pub rows: Vec<ImportPreviewRow>,
}

pub fn prepare_bounded_import_preview_action(
    pool: &PostgresPool,
    request: &ImportPreviewBoundedAction<'_>,
) -> DbResult<ImportPreviewBoundedRows> {
    block_on_db(async move {
        if request.limit == 0 {
            return Err(DbError::InvalidOperation(
                "action row limit must be positive".into(),
            ));
        }
        let user_id = user_id_i64(request.user_id)?;
        let mut tx = pool.begin().await?;
        let session_db_id =
            lock_active_import_session_on_tx(&mut tx, request.session_id, user_id).await?;
        if let ImportPreviewBoundedScope::Selected { selection_hash } = &request.scope {
            validate_expected_selection_hash_on_tx(
                &mut tx,
                session_db_id,
                user_id,
                Some(selection_hash),
            )
            .await?;
        }
        if matches!(&request.scope, ImportPreviewBoundedScope::Matching { .. }) {
            ensure_preview_signal_projection_v1(&mut tx, session_db_id, user_id).await?;
        }
        let (selected_count, eligible_count) = bounded_action_counts(
            &mut tx,
            session_db_id,
            user_id,
            &request.scope,
            request.eligibility,
        )
        .await?;
        if let ImportPreviewBoundedScope::Explicit { preview_ids } = &request.scope {
            let unique = preview_ids.iter().copied().collect::<BTreeSet<_>>();
            if unique.is_empty()
                || unique.iter().any(|id| *id <= 0)
                || selected_count != unique.len()
            {
                return Err(DbError::PreviewSelectionTargetMismatch {
                    session_id: request.session_id.into(),
                });
            }
        }
        check_action_count(selected_count, eligible_count, request.limit)?;
        // Validate membership before applying drafts, including all-matching and explicit scopes.
        let mut query =
            QueryBuilder::<Postgres>::new("SELECT p.id FROM import_preview_rows p WHERE ");
        push_bounded_action_scope(&mut query, session_db_id, user_id, &request.scope);
        query
            .push(" ORDER BY p.id LIMIT ")
            .push_bind(i64::try_from(request.limit.saturating_add(1)).unwrap_or(i64::MAX));
        let ids = query
            .build_query_scalar::<i64>()
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect::<BTreeSet<_>>();
        if request
            .patches
            .iter()
            .any(|patch| !ids.contains(&patch.preview_id))
        {
            return Err(DbError::PreviewSelectionTargetMismatch {
                session_id: request.session_id.into(),
            });
        }
        if !request.patches.is_empty() {
            apply_preview_patches_on_tx(&mut tx, session_db_id, user_id, request.patches).await?;
        }
        let mut query = QueryBuilder::<Postgres>::new("SELECT p.*, s.session_key FROM import_preview_rows p JOIN import_sessions s ON s.id=p.session_id WHERE ");
        // Draft identity validation may alter selection or matching fields. The action
        // keeps the validated bounded membership, never silently changing its input.
        let preview_ids = ids.into_iter().collect::<Vec<_>>();
        push_bounded_action_scope(
            &mut query,
            session_db_id,
            user_id,
            &ImportPreviewBoundedScope::Explicit {
                preview_ids: &preview_ids,
            },
        );
        query
            .push(" ORDER BY p.occurred_at,p.id LIMIT ")
            .push_bind(i64::try_from(request.limit.saturating_add(1)).unwrap_or(i64::MAX));
        let records = query.build().fetch_all(&mut *tx).await?;
        let rows = records
            .iter()
            .map(preview_from_pg_row)
            .collect::<DbResult<Vec<_>>>()?;
        check_action_count(
            rows.len(),
            rows.iter()
                .filter(|row| import_preview_row_needs_llm_identity(row))
                .count(),
            request.limit,
        )?;
        tx.commit().await?;
        Ok(ImportPreviewBoundedRows {
            selected_count,
            rows,
        })
    })
}

fn check_action_count(selected_count: usize, eligible_count: usize, limit: usize) -> DbResult<()> {
    if selected_count > limit {
        return Err(DbError::PreviewActionLimitExceeded {
            selected_count,
            eligible_count,
            limit,
        });
    }
    Ok(())
}

pub fn import_preview_row_needs_llm_identity(row: &ImportPreviewRow) -> bool {
    row.category_id.is_none()
        || row.preview_source_account_id.is_none()
        || (row.preview_type == "转账" && row.preview_destination_account_id.is_none())
}

async fn bounded_action_counts(
    connection: &mut sqlx::PgConnection,
    session_db_id: i64,
    user_id: i64,
    scope: &ImportPreviewBoundedScope<'_>,
    eligibility: ImportPreviewLlmEligibility,
) -> DbResult<(usize, usize)> {
    let predicate = match eligibility {
        ImportPreviewLlmEligibility::MissingIdentity => "p.category_id IS NULL OR p.account_id IS NULL OR (COALESCE(p.preview_payload->>'preview_type',p.transaction_type)='转账' AND p.transfer_target_account_id IS NULL)",
        // Mirrors rule_induction_groups' keyword and canonical-identity eligibility.
        ImportPreviewLlmEligibility::RuleEvidence => r#"
            (COALESCE(BTRIM(COALESCE(p.preview_payload->>'preview_counterparty',p.merchant)), '') <> ''
             OR COALESCE(BTRIM(COALESCE(p.preview_payload->>'preview_description',p.description)), '') <> ''
             OR COALESCE(BTRIM(COALESCE(p.preview_payload->>'preview_payment_method',p.payment_method)), '') <> ''
             OR COALESCE(BTRIM(p.preview_payload->>'preview_parser_id'), '') <> '')
            AND ((p.category_id > 0 AND (COALESCE(BTRIM(p.preview_payload->>'preview_main_category'),'') <> '' OR COALESCE(BTRIM(p.preview_payload->>'preview_sub_category'),'') <> ''))
                 OR EXISTS(SELECT 1 FROM accounts a WHERE a.user_id=p.user_id AND a.is_active=true AND a.id IN (p.account_id,p.transfer_target_account_id)))
        "#,
    };
    let mut query = QueryBuilder::<Postgres>::new(
        "SELECT COUNT(*)::BIGINT AS selected_count, COUNT(*) FILTER (WHERE ",
    );
    query
        .push(predicate)
        .push(")::BIGINT AS eligible_count FROM import_preview_rows p WHERE ");
    push_bounded_action_scope(&mut query, session_db_id, user_id, scope);
    let row = query.build().fetch_one(connection).await?;
    Ok((
        preview_metadata_database_count(row.try_get("selected_count")?, "selected_count")?,
        preview_metadata_database_count(row.try_get("eligible_count")?, "eligible_count")?,
    ))
}

fn push_bounded_action_scope(
    query: &mut QueryBuilder<'static, Postgres>,
    session_db_id: i64,
    user_id: i64,
    scope: &ImportPreviewBoundedScope<'_>,
) {
    query
        .push("p.session_id = ")
        .push_bind(session_db_id)
        .push(" AND p.user_id = ")
        .push_bind(user_id);
    match scope {
        ImportPreviewBoundedScope::Selected { .. } => {
            query.push(" AND p.selected = true");
        }
        ImportPreviewBoundedScope::Explicit { preview_ids } => {
            query
                .push(" AND p.id = ANY(")
                .push_bind(preview_ids.to_vec())
                .push("::BIGINT[])");
        }
        ImportPreviewBoundedScope::Matching { filters } => {
            push_preview_query_predicates_with_signal_source(
                query,
                filters,
                "p",
                PreviewSignalPredicateSource::TypedV1,
            );
        }
    }
}
