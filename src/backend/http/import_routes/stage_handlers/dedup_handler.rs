/// 执行导入 stage2 主编排：dedup、历史 materialization、规则/learning/recall、preview 写入与异步 decision group 物化。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ImportDedupServerTiming {
    dedup_ms: u128,
    intelligence_ms: u128,
    preview_insert_ms: u128,
    response_ms: u128,
    total_ms: u128,
}

fn attach_import_dedup_server_timing(response: &mut Response, timing: ImportDedupServerTiming) {
    let value = format!(
        "dedup;dur={}, intelligence;dur={}, preview-insert;dur={}, response;dur={}, total;dur={}",
        timing.dedup_ms,
        timing.intelligence_ms,
        timing.preview_insert_ms,
        timing.response_ms,
        timing.total_ms
    );
    if let Ok(value) = axum::http::HeaderValue::from_str(&value) {
        response
            .headers_mut()
            .insert(axum::http::HeaderName::from_static("server-timing"), value);
    }
}

#[derive(Clone, Copy)]
struct Stage2PreviewBaseRow {
    base_row: ImportPreviewBaseRow,
    transaction_type: TransactionType,
    observed_dedicated_parser_id: Option<&'static str>,
}

impl Stage2PreviewBaseRow {
    fn from_kept_bill(
        bill: &DedupBill,
        draft: &ImportPreviewDraft,
        template_base_rows: &HashMap<i64, Self>,
    ) -> Option<Self> {
        if bill.removed
            || bill.dedup_type.is_some()
            || !bill.merged_template_ids.is_empty()
            || !bill.merged_from.is_empty()
            || bill.merged_into.is_some()
            || bill.duplicate_of_db_id.is_some()
            || bill.skip_reconciliation_candidate
            || bill.has_same_batch_transfer_candidate
            || bill.transfer_review_reason.is_some()
            || bill.cross_batch_db_id.is_some()
            || bill.transfer_pair_order.is_some()
            || !bill.transfer_pair_sources.is_empty()
            || bill.destination_account_id.is_some()
        {
            return None;
        }

        // template_id was set from the unprocessed standard row's database ID, not from preview evidence.
        let id = bill
            .template_id
            .as_deref()?
            .parse::<i64>()
            .ok()
            .filter(|id| *id > 0)?;
        let base_row = *template_base_rows.get(&id)?;
        base_row
            .retains_ordinary_disposition(draft)
            .then_some(base_row)
    }

    fn retains_ordinary_disposition(&self, draft: &ImportPreviewDraft) -> bool {
        let feedback = &draft.preview_matching_feedback;
        matches!(
            self.transaction_type,
            TransactionType::Income | TransactionType::Expense
        )
            && TransactionType::from_backend_name(&draft.preview_type).ok()
                == Some(self.transaction_type)
            && draft.dedup_type.as_deref() == Some("remaining")
            && draft.preview_destination_account_id.is_none()
            && draft.preview_destination_amount_cents == 0
            && ["transfer", "transfer_review", "reconciliation"]
                .into_iter()
                .all(|key| feedback.get(key).is_none())
            && !matches!(
                feedback.pointer("/annotation/type").and_then(Value::as_str),
                Some("no_income_expenditure" | "transfer_account_direction")
            )
    }

    fn retains_parser_default_disposition(&self, draft: &ImportPreviewDraft) -> bool {
        self.retains_ordinary_disposition(draft)
            && draft.dedup_source_ids.as_slice() == [self.base_row.standard_row_id]
            && draft.preview_matching_feedback.get("history").is_none()
    }
}

fn read_dedup_replay_preview(
    pool: &PostgresPool,
    session_id: &str,
    user_id: UserId,
    include_preview: bool,
) -> Result<(usize, Vec<Value>), ImportV2RouteResponse> {
    if include_preview {
        let rows = get_preview_by_session(pool, session_id, user_id, false)
            .map_err(db_error_response)?;
        return Ok((rows.len(), rows.into_iter().map(preview_row_to_value).collect()));
    }
    // 会话计数可能滞后。只取重试响应所需的实际行数，避免加载和解析整批预览 JSON。
    let count = bill_analyser_db::count_preview_by_session(pool, session_id, user_id, false)
        .map_err(db_error_response)?;
    Ok((non_negative_usize(count), Vec::new()))
}

#[tracing::instrument(level = "debug", skip_all)]
pub async fn import_dedup_runtime_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "import_dedup_runtime_handler",
        "business operation entered"
    );
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(user_id) => user_id,
        Err(response) => return route_response(response),
    };
    let object = match payload_object(&payload) {
        Ok(object) => object,
        Err(response) => return route_response(response),
    };
    let session_id = match required_session_id_from_payload(object) {
        Ok(session_id) => session_id,
        Err(response) => return route_response(response),
    };
    let include_preview =
        bool_field_from_object(object, &["include_preview", "includePreview"]).unwrap_or(false);
    let mut runtime = match open_runtime(&state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };
    if let Err(response) = init_global_learning_runtime_schema(&runtime) {
        return route_response(response);
    }
    let session = match get_import_session(runtime.connection(), &session_id, user_id) {
        Ok(Some(session)) => session,
        Ok(None) => return route_response(import_session_not_found_response()),
        Err(error) => return route_response(db_error_response(error)),
    };

    let activity_session_id = session_id.clone();
    run_import_recovery_activity(&state, user_id, Some(&activity_session_id), "dedup", async {
    let _stage_started_at = Instant::now();
    let _template_query_started_at = Instant::now();
    let templates =
        match get_unprocessed_templates_for_dedup(runtime.connection(), &session_id, user_id) {
            Ok(templates) => templates,
            Err(error) => return route_response(db_error_response(error)),
        };
    if templates.is_empty() && session.status == "preview" {
        let (persisted_preview_count, preview) = match read_dedup_replay_preview(
            runtime.connection(), &session_id, user_id, include_preview,
        ) {
            Ok(result) => result,
            Err(response) => return route_response(response),
        };
        let total = usize::try_from(session.total_parsed.max(0)).unwrap_or(usize::MAX);
        return route_response(import_stage_dedup_success(ImportStageDedupData {
            session_id,
            preview,
            preview_included: include_preview,
            total,
            after_dedup: persisted_preview_count,
            dedup_stats: json!({
                "removed": total.saturating_sub(persisted_preview_count),
                "duplicates": 0,
                "transfer_pairs": 0,
                "split_merge": 0,
            }),
            match_stats: json!({
                "runtime": "rust",
                "category_matched": 0,
                "account_matched": 0,
                "learning_applied": 0,
                "recurring_projected": 0,
                "database_candidates": 0,
                "provider_bypassed": false,
                "idempotent_replay": true,
            }),
        }));
    }
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "import_dedup_runtime_handler",
        user_id = user_id.get(),
        session_id = %session_id,
        templates = templates.len(),
        elapsed_ms = import_stage_elapsed_ms(_template_query_started_at),
        "stage2 templates loaded"
    );
    let _dedup_started_at = Instant::now();
    let mut dedup_input = dedup_bills_from_parser_templates(&templates);
    if let Err(error) = bill_analyser_db::import_staging::resolve_import_transfer_account_evidence(
        runtime.connection(), user_id, &mut dedup_input,
    ) { return route_response(db_error_response(error)); }
    let standard_rows =
        match get_import_standard_rows_by_session(runtime.connection(), &session_id, user_id) {
            Ok(rows) => rows,
            Err(error) => return route_response(db_error_response(error)),
        };
    let history_bills = match get_import_history_candidate_bills_for_session(
        runtime.connection(),
        &session_id,
        user_id,
    ) {
        Ok(rows) => rows,
        Err(error) => return route_response(db_error_response(error)),
    };
    let history_dedup_bills = history_bills
        .iter()
        .map(|row| row.bill.clone())
        .collect::<Vec<_>>();
    let dedup_result =
        SmartDeduplicationEngine.process_with_history(dedup_input, &history_dedup_bills);
    let HistoryReconciliationPreviewPlans {
        duplicates: history_duplicate_plan,
        transfers: history_transfer_plan,
    } = build_history_reconciliation_preview_plans(
        &dedup_result.kept_bills,
        &history_bills,
        &history_dedup_bills,
    );
    let _dedup_elapsed_ms = import_stage_elapsed_ms(_dedup_started_at);
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "import_dedup_runtime_handler",
        user_id = user_id.get(),
        session_id = %session_id,
        original = dedup_result.original_count,
        kept = dedup_result.kept_bills.len(),
        removed = dedup_result.removed_count,
        elapsed_ms = _dedup_elapsed_ms,
        "stage2 smart dedup complete"
    );
    let history_import_keys = history_duplicate_plan
        .iter()
        .map(|plan| plan.import_bill_key.clone())
        .chain(
            history_transfer_plan
                .iter()
                .map(|plan| plan.import_bill_key.clone()),
        )
        .collect::<HashSet<_>>();
    let standard_row_types = standard_rows
        .iter()
        .filter_map(|row| {
            TransactionType::from_backend_name(&row.transaction_type)
                .ok()
                .map(|kind| (row.id, kind))
        })
        .collect::<HashMap<_, _>>();
    // Link only the source version observed alongside the original dedup input.
    let template_base_rows = templates
        .iter()
        .filter_map(|template| {
            let base_row = template.preview_base_row?;
            let transaction_type = *standard_row_types.get(&template.id)?;
            let observed_dedicated_parser_id = template
                .observed_dedicated_parser_id
                .as_deref()
                .filter(|_| {
                    TransactionType::from_backend_name(&template.parser_type).ok()
                        == Some(transaction_type)
                })
                .and_then(bill_analyser_parsers::find_dedicated_parser_info)
                .map(|parser| parser.id);
            Some((
                template.id,
                Stage2PreviewBaseRow {
                    base_row,
                    transaction_type,
                    observed_dedicated_parser_id,
                },
            ))
        })
        .collect::<HashMap<_, _>>();
    let (mut preview_drafts, mut base_rows): (Vec<_>, Vec<_>) = dedup_result
        .kept_bills
        .iter()
        .filter(|bill| !history_import_keys.contains(&build_reconciliation_import_key(bill)))
        .map(|bill| {
            let draft = preview_draft_from_dedup_bill(bill);
            let base_row = Stage2PreviewBaseRow::from_kept_bill(bill, &draft, &template_base_rows);
            (draft, base_row)
        })
        .chain(
            history_duplicate_plan
                .iter()
                .map(|plan| (plan.preview_draft.clone(), None)),
        )
        .chain(
            history_transfer_plan
                .iter()
                .map(|plan| (plan.preview_draft.clone(), None)),
        )
        .unzip();
    let _intelligence_started_at = Instant::now();
    let mut intelligence_stats = match ImportStage2::evaluate(
        runtime.connection_mut(),
        user_id,
        preview_drafts.as_mut_slice(),
        Some(base_rows.as_mut_slice()),
    )
    .await
    {
        Ok(stats) => stats,
        Err(error) => return route_response(db_error_response(error)),
    };
    let _intelligence_elapsed_ms = import_stage_elapsed_ms(_intelligence_started_at);
    let user_id_i64 = match user_id_i64_for_sql(user_id) {
        Ok(user_id) => user_id,
        Err(error) => return route_response(db_error_response(error)),
    };
    let _vector_recall_started_at = Instant::now();
    match apply_import_learning_vector_recall_chain(
        runtime.connection(),
        &state,
        user_id_i64,
        preview_drafts.as_mut_slice(),
    )
    .await
    {
        Ok(vector_stats) => intelligence_stats.merge_vector_recall(vector_stats),
        Err(error) => return route_response(db_error_response(error)),
    }
    let _vector_recall_elapsed_ms = import_stage_elapsed_ms(_vector_recall_started_at);
    enforce_import_preview_invariants(preview_drafts.as_mut_slice());
    // Ordinary enrichment may discard a link, but publishing a parser default without
    // its original source proof is never allowed.
    let mut publication_base_rows = Vec::with_capacity(base_rows.len());
    for (base_row, draft) in base_rows.into_iter().zip(&preview_drafts) {
        let base_row = match base_row {
            Some(row)
                if row.base_row.require_current && !row.retains_parser_default_disposition(draft) =>
            {
                return route_response(preview_source_conflict_response());
            }
            Some(row) if row.retains_ordinary_disposition(draft) => Some(row.base_row),
            _ => None,
        };
        publication_base_rows.push(base_row);
    }
    let _category_missing_count = preview_drafts
        .iter()
        .filter(|draft| {
            draft.category_id.is_none()
                && draft.preview_main_category.trim().is_empty()
                && draft.preview_sub_category.trim().is_empty()
        })
        .count();
    let _transfer_candidate_count = preview_drafts
        .iter()
        .filter(|draft| is_transfer_protected_preview(draft))
        .count();
    let _learning_candidate_count = preview_drafts
        .iter()
        .filter(|draft| draft.preview_matching_feedback.get("learning").is_some())
        .count();
    let _template_count = templates.len();
    let database_candidate_count = history_duplicate_plan.len() + history_transfer_plan.len();
    let published = match publish_stage2_preview(
        runtime.pool(),
        &preview_drafts,
        &publication_base_rows,
        ImportDecisionGroupMaterializationInput {
            session_id: session_id.clone(),
            user_id,
            duplicate_groups: dedup_result.duplicate_groups.clone(),
            transfer_pairs: dedup_result.transfer_pairs.clone(),
            templates,
            standard_rows,
            history_duplicate_plan,
            history_transfer_plan,
        },
        _stage_started_at,
    ) {
        Ok(published) => published,
        Err(error) => return route_response(stage2_preview_publish_error_response(error)),
    };
    let _api_response_started_at = Instant::now();
    let preview = if include_preview {
        match get_preview_by_session(runtime.connection(), &session_id, user_id, false) {
            Ok(rows) => rows.into_iter().map(preview_row_to_value).collect(),
            Err(error) => return route_response(db_error_response(error)),
        }
    } else {
        Vec::new()
    };
    let _api_response_elapsed_ms = import_stage_elapsed_ms(_api_response_started_at);
    let _total_elapsed_ms = import_stage_elapsed_ms(_stage_started_at);
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "import_parser",
        operation = "import_dedup_runtime_handler",
        user_id = user_id.get(),
        session_id = %session_id,
        file_count = _template_count,
        raw_transaction_count = dedup_result.original_count,
        preview_count = published.inserted_preview,
        dedup_group_count = dedup_result.duplicate_groups.len()
            + dedup_result.transfer_pairs.len()
            + dedup_result.split_groups.len(),
        category_missing_count = _category_missing_count,
        transfer_candidate_count = _transfer_candidate_count,
        learning_candidate_count = _learning_candidate_count,
        elapsed_total_ms = _total_elapsed_ms,
        elapsed_parse_ms = 0u128,
        elapsed_dedup_ms = _dedup_elapsed_ms,
        elapsed_intelligence_ms = _intelligence_elapsed_ms,
        elapsed_learning_ms = _vector_recall_elapsed_ms,
        elapsed_identity_validation_ms = 0u128,
        elapsed_preview_insert_ms = published.preview_insert_elapsed_ms,
        elapsed_preview_clear_ms = published._preview_clear_elapsed_ms,
        elapsed_preview_writer_ms = published._preview_writer_elapsed_ms,
        elapsed_history_materialization_ms = published._history_materialization_elapsed_ms,
        elapsed_decision_groups_ms = 0u128,
        decision_groups_deferred = true,
        elapsed_api_response_ms = _api_response_elapsed_ms,
        elapsed_intelligence_load_ms = intelligence_stats._elapsed_load_ms,
        elapsed_category_rule_ms = intelligence_stats.elapsed_category_rule_ns / 1_000_000,
        elapsed_recurring_rule_ms = intelligence_stats.elapsed_recurring_rule_ns / 1_000_000,
        elapsed_learning_rule_ms = intelligence_stats.elapsed_learning_rule_ns / 1_000_000,
        elapsed_account_rule_ms = intelligence_stats.elapsed_account_rule_ns / 1_000_000,
        elapsed_stage2_baseline_ms = intelligence_stats.elapsed_stage2_baseline_ns / 1_000_000,
        "import stage2 summary"
    );
    let mut response = route_response(import_stage_dedup_success(ImportStageDedupData {
        session_id,
        preview,
        preview_included: include_preview,
        total: dedup_result.original_count,
        after_dedup: published.inserted_preview,
        dedup_stats: json!({
            "removed": dedup_result.removed_count,
            "duplicates": dedup_result.duplicate_groups.len(),
            "transfer_pairs": dedup_result.transfer_pairs.len(),
            "split_merge": dedup_result.split_groups.len(),
        }),
        match_stats: json!({
            "runtime": "rust",
            "category_matched": intelligence_stats.category_matched,
            "account_matched": intelligence_stats.account_matched,
            "learning_applied": intelligence_stats.learning_applied,
            "learning_vector_recalled": intelligence_stats.learning_vector_recalled,
            "learning_vector_status": intelligence_stats.learning_vector_status,
            "recurring_projected": intelligence_stats.recurring_projected,
            "database_candidates": database_candidate_count,
            "provider_bypassed": false,
        }),
    }));
    attach_import_dedup_server_timing(
        &mut response,
        ImportDedupServerTiming {
            dedup_ms: _dedup_elapsed_ms,
            intelligence_ms: _intelligence_elapsed_ms,
            preview_insert_ms: published.preview_insert_elapsed_ms,
            response_ms: _api_response_elapsed_ms,
            total_ms: _total_elapsed_ms,
        },
    );
    response
    }).await
}

#[cfg(test)]
mod stage2_base_row_provenance_tests {
    use super::*;

    const BASE_ROW: ImportPreviewBaseRow = ImportPreviewBaseRow {
        standard_row_id: 11,
        source_id: 21,
        source_version: 3,
        require_current: false,
    };

    #[test]
    fn standalone_bill_uses_its_own_scoped_standard_row() {
        let bill = DedupBill {
            template_id: Some("11".to_string()),
            transaction_type: "支出".to_string(),
            ..DedupBill::default()
        };
        let draft = preview_draft_from_dedup_bill(&bill);
        let source = Stage2PreviewBaseRow {
            base_row: BASE_ROW,
            transaction_type: TransactionType::Expense,
            observed_dedicated_parser_id: None,
        };
        let mut other_source = source;
        other_source.base_row.standard_row_id = 12;
        assert!(Stage2PreviewBaseRow::from_kept_bill(
            &bill,
            &draft,
            &HashMap::from([(12, other_source)])
        )
        .is_none());
        let base_row = Stage2PreviewBaseRow::from_kept_bill(
            &bill,
            &draft,
            &HashMap::from([(11, source), (12, other_source)]),
        )
        .expect("the unchanged ordinary row has a scoped source");
        assert_eq!(base_row.base_row, BASE_ROW);

        let mut final_draft = draft;
        final_draft.preview_type = "expense".to_string();
        assert!(base_row.retains_ordinary_disposition(&final_draft));
        final_draft.preview_type = "income".to_string();
        assert!(!base_row.retains_ordinary_disposition(&final_draft));
        final_draft.preview_type = "expense".to_string();
        final_draft.preview_matching_feedback["transfer_review"] = json!({"reason": "ambiguous"});
        assert!(!base_row.retains_ordinary_disposition(&final_draft));
    }

    #[test]
    fn source_evidence_is_not_admitted_for_other_dedup_dispositions() {
        let mut bill = DedupBill {
            template_id: Some("11".to_string()),
            transaction_type: "收入".to_string(),
            ..DedupBill::default()
        };
        let draft = preview_draft_from_dedup_bill(&bill);
        let template_base_rows = HashMap::from([(
            11,
            Stage2PreviewBaseRow {
                base_row: BASE_ROW,
                transaction_type: TransactionType::Income,
                observed_dedicated_parser_id: None,
            },
        )]);
        bill.dedup_type = Some("split".to_string());
        assert!(Stage2PreviewBaseRow::from_kept_bill(&bill, &draft, &template_base_rows).is_none());
        bill.dedup_type = None;
        bill.merged_template_ids.push("12".to_string());
        assert!(Stage2PreviewBaseRow::from_kept_bill(&bill, &draft, &template_base_rows).is_none());
        bill.merged_template_ids.clear();
        bill.has_same_batch_transfer_candidate = true;
        assert!(Stage2PreviewBaseRow::from_kept_bill(&bill, &draft, &template_base_rows).is_none());
        bill.has_same_batch_transfer_candidate = false;
        bill.transfer_review_reason = Some("ambiguous".to_string());
        assert!(Stage2PreviewBaseRow::from_kept_bill(&bill, &draft, &template_base_rows).is_none());
    }
}

#[cfg(test)]
mod dedup_server_timing_tests {
    use super::*;

    #[test]
    fn stage2_response_exposes_component_server_timing() {
        let mut response = route_response(import_v2_data_response(json!({})));
        attach_import_dedup_server_timing(
            &mut response,
            ImportDedupServerTiming {
                dedup_ms: 12,
                intelligence_ms: 34,
                preview_insert_ms: 56,
                response_ms: 7,
                total_ms: 89,
            },
        );

        assert_eq!(
            response
                .headers()
                .get("server-timing")
                .and_then(|value| value.to_str().ok()),
            Some(
                "dedup;dur=12, intelligence;dur=34, preview-insert;dur=56, response;dur=7, total;dur=89"
            )
        );
    }
}
