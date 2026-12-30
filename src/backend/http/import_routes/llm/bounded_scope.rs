fn llm_scope_limit_response(
    selected_count: usize,
    eligible_count: usize,
    limit: usize,
) -> ImportV2RouteResponse {
    let mut response = llm_contract_error_response(
        "LLM action scope exceeds the row limit; select fewer rows or explicitly process smaller batches",
        "LLM_SCOPE_LIMIT_EXCEEDED", 422,
    );
    response.body["data"] = json!({"selected_count":selected_count,"eligible_count":eligible_count,"processed_count":0,"remaining_count":eligible_count,"limit":limit});
    response
}

fn llm_apply_error_response(
    connection: &Connection,
    session_id: &str,
    user_id: UserId,
    error: DbError,
) -> ImportV2RouteResponse {
    match error {
        DbError::PreviewVersionConflict {
            preview_id,
            expected,
            ..
        } => match get_preview_bill_by_id(connection, preview_id, user_id) {
            Ok(Some(row)) if row.session_id == session_id => {
                preview_row_version_conflict_response(expected, row)
            }
            Ok(_) => llm_contract_error_response(
                "Preview row is no longer available",
                "LLM_PREVIEW_STATE_CONFLICT",
                409,
            ),
            Err(error) => db_error_response(error),
        },
        DbError::PreviewLlmStateConflict => llm_contract_error_response(
            "Preview or import session changed; refresh before retrying",
            "LLM_PREVIEW_STATE_CONFLICT",
            409,
        ),
        DbError::InvalidOperation(_) => llm_contract_error_response(
            "LLM recommendation cannot be applied to the current identities",
            "LLM_PREVIEW_IDENTITY_INVALID",
            422,
        ),
        error => db_error_response(error),
    }
}

fn with_llm_scope_counts(
    mut response: ImportV2RouteResponse,
    selected: usize,
    eligible: usize,
    processed: usize,
) -> ImportV2RouteResponse {
    if !response.body["data"].is_object() {
        response.body["data"] = json!({});
    }
    let data = response.body["data"].as_object_mut().unwrap();
    data.insert("selected_count".into(), json!(selected));
    data.insert("eligible_count".into(), json!(eligible));
    data.insert("processed_count".into(), json!(processed));
    data.insert(
        "remaining_count".into(),
        json!(eligible.saturating_sub(processed)),
    );
    response
}

fn llm_preview_scoped_response(
    session_id: &str,
    suggestions: Vec<Value>,
    selected: usize,
    eligible: usize,
) -> ImportV2RouteResponse {
    let processed = suggestions.len();
    with_llm_scope_counts(
        ImportV2RouteResponse {
            status_code: 200,
            body: build_llm_preview_recommend_response(session_id, suggestions),
        },
        selected,
        eligible,
        processed,
    )
}

// A row can provide evidence for several rule groups. Count it as processed
// only after all of those groups have completed, regardless of candidate count.
struct LlmAnalysisProgress {
    selected: usize,
    pending_groups: BTreeMap<i64, usize>,
    candidates_created: usize,
}

impl LlmAnalysisProgress {
    fn new(selected: usize, groups: &[RuleInductionGroup]) -> Self {
        let mut pending_groups = BTreeMap::new();
        for group in groups {
            for id in &group.source_ids {
                *pending_groups.entry(*id).or_insert(0) += 1;
            }
        }
        Self {
            selected,
            pending_groups,
            candidates_created: 0,
        }
    }

    fn finish_group(&mut self, ids: &[i64]) {
        for id in ids {
            if let Some(pending) = self.pending_groups.get_mut(id) {
                *pending = pending.saturating_sub(1);
            }
        }
    }

    fn response(&self, response: ImportV2RouteResponse) -> ImportV2RouteResponse {
        let processed = self
            .pending_groups
            .values()
            .filter(|pending| **pending == 0)
            .count();
        let mut response = with_llm_scope_counts(
            response,
            self.selected,
            self.pending_groups.len(),
            processed,
        );
        response.body["data"]["candidates_created"] = json!(self.candidates_created);
        response
    }
}

fn preflush_bounded_llm_action(
    runtime: &mut ImportRuntime,
    session_id: &str,
    user_id: UserId,
    scope: &ImportPreviewActionScope,
    patches: &[ImportPreviewPatch],
    limit: usize,
    eligibility: bill_analyser_db::ImportPreviewLlmEligibility,
) -> Result<bill_analyser_db::ImportPreviewBoundedRows, ImportV2RouteResponse> {
    use bill_analyser_db::{
        prepare_bounded_import_preview_action, ImportPreviewBoundedAction,
        ImportPreviewBoundedScope,
    };
    let target = match scope {
        ImportPreviewActionScope::Selected { selection_hash } => {
            ImportPreviewBoundedScope::Selected { selection_hash }
        }
        ImportPreviewActionScope::ExplicitSelected { preview_ids } => {
            ImportPreviewBoundedScope::Explicit { preview_ids }
        }
        ImportPreviewActionScope::AllMatching {
            filters,
            filter_hash,
        } => {
            if action_scope_filter_hash(filters).ok().as_ref() != Some(filter_hash) {
                return Err(llm_contract_error_response(
                    "filter_hash is stale",
                    "ACTION_SCOPE_STALE",
                    409,
                ));
            }
            ImportPreviewBoundedScope::Matching { filters }
        }
    };
    prepare_bounded_import_preview_action(
        runtime.connection(),
        &ImportPreviewBoundedAction {
            session_id,
            user_id,
            scope: target,
            patches,
            limit,
            eligibility,
        },
    )
    .map_err(|error| match error {
        DbError::PreviewActionLimitExceeded {
            selected_count,
            eligible_count,
            limit,
        } => llm_scope_limit_response(selected_count, eligible_count, limit),
        DbError::PreviewSelectionConflict { expected, actual } => {
            let ids = patches
                .iter()
                .map(|patch| patch.preview_id)
                .collect::<Vec<_>>();
            preview_selection_conflict_response(
                runtime.connection(),
                session_id,
                user_id,
                &ids,
                &[],
                &expected,
                &actual,
            )
            .unwrap_or_else(db_error_response)
        }
        DbError::PreviewVersionConflict {
            preview_id,
            expected,
            ..
        } => match get_preview_bill_by_id(runtime.connection(), preview_id, user_id) {
            Ok(Some(row)) if row.session_id == session_id => {
                preview_row_version_conflict_response(expected, row)
            }
            Ok(_) => import_v2_error_response(404, "Preview bill not found"),
            Err(error) => db_error_response(error),
        },
        DbError::PreviewSelectionTargetMismatch { .. } => llm_contract_error_response(
            "preview_updates or preview_ids is outside the action scope",
            "INVALID_ACTION_SCOPE",
            400,
        ),
        error => db_error_response(error),
    })
}
