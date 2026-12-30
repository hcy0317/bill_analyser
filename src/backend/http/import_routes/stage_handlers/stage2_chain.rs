use bill_analyser_core::import_pipeline::PreviewManualIdentityField;

/// 先执行分类/周期并准备 learning key；账户规则在 lifecycle 批量读取后最后运行。
#[tracing::instrument(level = "debug", skip_all)]
fn prepare_import_intelligence_snapshot(
    drafts: &mut [ImportPreviewDraft],
    context: &ImportStage2ContextSnapshot,
) -> Result<
    (
        ImportIntelligenceStats,
        Vec<PreparedImportLearningRuleMatch>,
        Vec<ImportCategoryProjectionSnapshot>,
    ),
    bill_analyser_db::DbError,
> {
    let user_id_i64 = context.user_id;
    let categories = &context.categories;
    let categories_by_id = &context.categories_by_id;
    let category_rules = &context.category_rules;
    let learning_rules = &context.learning_rules;
    let recurring_templates = &context.recurring_templates;
    let transfer_category = context.transfer_category.as_ref();
    let mut stats = ImportIntelligenceStats::default();
    let mut prepared_learning = Vec::new();
    let mut category_before_projection = Vec::with_capacity(drafts.len());
    let learning_index = LearningRuleExactIndex::build(learning_rules);
    for (draft_index, draft) in drafts.iter_mut().enumerate() {
        ensure_base_matching_feedback(draft);
        clear_import_classification_policy(matching_feedback_object_mut(draft));
        canonicalize_manual_category_identity(draft, categories_by_id);
        let manual_category = manual_category_identity(draft);
        category_before_projection.push(ImportCategoryProjectionSnapshot::from_draft(draft));
        let category_started_at = Instant::now();
        let preview_rule_text = import_preview_rule_text(draft);
        demote_unauthorized_transfer_preview(draft, categories);
        if manual_category.is_some() {
            restore_manual_category_identity(draft, manual_category.as_ref());
        } else if is_transfer_protected_preview(draft) {
            if !apply_transfer_category_rule_match(draft, category_rules, &preview_rule_text) {
                apply_transfer_default_category(draft, categories, transfer_category);
            }
        } else if !apply_non_transfer_category_rule_match(draft, category_rules, &preview_rule_text)
        {
            apply_builtin_category_rule_fallback(draft, categories, &preview_rule_text);
        }
        stats.elapsed_category_rule_ns += category_started_at.elapsed().as_nanos();

        let recurring_started_at = Instant::now();
        if let Some(candidate) = best_recurring_candidate_for_draft(draft, recurring_templates) {
            apply_recurring_candidate(draft, candidate);
            stats.recurring_projected += 1;
        }
        stats.elapsed_recurring_rule_ns += recurring_started_at.elapsed().as_nanos();
        let learning_started_at = Instant::now();
        if let Some(prepared) = prepare_learning_rule_match_indexed(
            draft_index,
            user_id_i64,
            draft,
            learning_rules,
            Some(&learning_index),
            categories_by_id,
        )? {
            prepared_learning.push(prepared);
        }
        stats.elapsed_learning_rule_ns += learning_started_at.elapsed().as_nanos();
    }

    Ok((stats, prepared_learning, category_before_projection))
}

fn finish_import_intelligence_snapshot(
    drafts: &mut [ImportPreviewDraft],
    context: &ImportStage2ContextSnapshot,
    prepared_learning: Vec<PreparedImportLearningRuleMatch>,
    category_before_projection: Vec<ImportCategoryProjectionSnapshot>,
    lifecycle_by_key: &BTreeMap<String, ImportLearningLifecycleView>,
    stats: &mut ImportIntelligenceStats,
    mut parser_defaults: Option<Stage2ParserAccountDefaults<'_>>,
) {
    if let Some(defaults) = parser_defaults.as_mut() {
        // A later learning projection may restore the type. That does not make a
        // row converted by classification an unchanged original parser row.
        for (draft, row) in drafts.iter().zip(defaults.base_rows.iter_mut()) {
            if let Some(row) = row
                .as_mut()
                .filter(|row| !row.retains_parser_default_disposition(draft))
            {
                if row
                    .observed_dedicated_parser_id
                    .is_some_and(|parser_id| defaults.accounts_by_parser.contains_key(parser_id))
                {
                    stats.parser_defaults.disposition_changed += 1;
                }
                row.observed_dedicated_parser_id = None;
            }
        }
    }
    for prepared in prepared_learning {
        if lifecycle_by_key
            .get(&prepared.draft_recommendation_key)
            .is_some_and(|view| view.suppressed)
        {
            continue;
        }
        let Some(lifecycle) = lifecycle_by_key.get(&prepared.recommendation_key) else {
            continue;
        };
        let Some(draft) = drafts.get_mut(prepared.draft_index) else {
            continue;
        };
        let invalid_account = [
            (
                PreviewManualIdentityField::SourceAccount,
                prepared.rule.learned_source_account_id,
            ),
            (
                PreviewManualIdentityField::DestinationAccount,
                prepared.rule.learned_destination_account_id,
            ),
        ]
        .into_iter()
        .any(|(field, id)| {
            !preview_manual_identity_field_owned(draft, field)
                && id.is_some_and(|id| !account_rule_account_exists(&context.accounts, id))
        });
        if invalid_account {
            annotate_learning_rule_skip(
                draft,
                prepared.rule.id,
                "learned account is inactive or outside the current user catalog",
            );
            continue;
        }
        let learning_started_at = Instant::now();
        if apply_prepared_learning_rule_match(
            draft,
            prepared,
            lifecycle,
            &context.category_values,
            &context.account_values,
        )
        .is_some_and(|result| result.auto_applied)
        {
            stats.learning_applied += 1;
        }
        stats.elapsed_learning_rule_ns += learning_started_at.elapsed().as_nanos();
    }

    for (draft_index, (draft, before_category)) in
        drafts.iter_mut().zip(category_before_projection).enumerate()
    {
        let before_account_rule = (
            draft.preview_source_account_id,
            draft.preview_destination_account_id,
        );
        // Account recognition is intentionally last in stage2: type/transfer,
        // recurring, and learning projections may still change the account
        // role, transaction type, or explicit accounts that rules must consume.
        let account_started_at = Instant::now();
        apply_account_rule_match_after_semantic_projection(
            draft,
            &context.account_rules,
            &context.accounts,
        );
        stats.elapsed_account_rule_ns += account_started_at.elapsed().as_nanos();
        if let Some(defaults) = parser_defaults.as_mut() {
            defaults.apply(draft_index, draft, &context.accounts, &mut stats.parser_defaults);
        }
        let baseline_started_at = Instant::now();
        persist_stage2_actionable_baseline(draft);
        stats.elapsed_stage2_baseline_ns += baseline_started_at.elapsed().as_nanos();

        if before_category != ImportCategoryProjectionSnapshot::from_draft(draft) {
            stats.category_matched += 1;
        }
        if before_account_rule
            != (
                draft.preview_source_account_id,
                draft.preview_destination_account_id,
            )
        {
            stats.account_matched += 1;
        }
    }
}

impl Stage2ParserAccountDefaults<'_> {
    fn apply(
        &mut self,
        draft_index: usize,
        draft: &mut ImportPreviewDraft,
        accounts: &[ImportIntelligenceAccount],
        counts: &mut ParserDefaultProjectionCounts,
    ) {
        let Some(Some(row)) = self.base_rows.get_mut(draft_index) else {
            return;
        };
        let Some(parser_id) = row.observed_dedicated_parser_id else {
            return;
        };
        let Some(&account_id) = self.accounts_by_parser.get(parser_id) else {
            return;
        };
        if !row.retains_parser_default_disposition(draft) {
            counts.disposition_changed += 1;
            return;
        }
        // A stale automatic ID is not a valid account resolution. Keep valid
        // explicit/learned matches, and protect manual ownership below.
        if draft.preview_source_account_id.is_some_and(|id| account_rule_account_exists(accounts, id)) {
            counts.existing_source += 1;
            return;
        }
        if is_manually_annotated_preview(draft)
            || PreviewManualIdentityField::SourceAccount.is_marked(&draft.preview_matching_feedback)
            || PreviewManualIdentityField::DestinationAccount
                .is_marked(&draft.preview_matching_feedback)
        {
            counts.manual_source += 1;
            return;
        }
        if import_classification_field_abstains(
            &draft.preview_matching_feedback,
            ImportClassificationField::SourceAccount,
        ) {
            counts.source_abstained += 1;
            return;
        }
        if !account_rule_account_exists(accounts, account_id) {
            counts.target_unavailable += 1;
            return;
        }

        draft.preview_source_account_id = Some(account_id);
        matching_feedback_object_mut(draft).insert(
            "parser_default_account".to_string(),
            json!({
                "parser_id": parser_id,
                "account_id": account_id,
                "review_status": "auto_applied",
            }),
        );
        // Publication verifies this typed source snapshot under the session lock.
        row.base_row.require_current = true;
        counts.applied += 1;
    }
}

fn apply_account_rule_match_after_semantic_projection(
    draft: &mut ImportPreviewDraft,
    account_rules: &[CompiledAccountRuleCandidate],
    accounts: &[ImportIntelligenceAccount],
) -> bool {
    match preview_type_code(&draft.preview_type) {
        Some(4) => apply_transfer_account_rule_match(draft, account_rules, accounts),
        Some(5) => apply_investment_account_rule_match(draft, account_rules, accounts),
        Some(2 | 3) => apply_standard_account_rule_match(draft, account_rules, accounts),
        _ => false,
    }
}

#[derive(Debug, Clone)]
struct ManualCategoryIdentity {
    preview_type: String,
    category_id: Option<i64>,
    main_category: String,
    sub_category: String,
}

fn preview_manual_identity_field_owned(
    draft: &ImportPreviewDraft,
    field: PreviewManualIdentityField,
) -> bool {
    let identity = match field {
        PreviewManualIdentityField::Category => draft.category_id,
        PreviewManualIdentityField::SourceAccount => draft.preview_source_account_id,
        PreviewManualIdentityField::DestinationAccount => draft.preview_destination_account_id,
    };
    identity.is_some_and(|id| id > 0) && field.is_marked(&draft.preview_matching_feedback)
}

fn canonicalize_manual_category_identity(
    draft: &mut ImportPreviewDraft,
    categories_by_id: &BTreeMap<i64, ImportIntelligenceCategory>,
) {
    if !preview_manual_identity_field_owned(draft, PreviewManualIdentityField::Category) {
        return;
    }
    let Some(category) = draft
        .category_id
        .and_then(|category_id| categories_by_id.get(&category_id))
    else {
        return;
    };
    draft.preview_main_category = category.main_category.clone();
    draft.preview_sub_category = category.sub_category.clone();
}

fn manual_category_identity(draft: &ImportPreviewDraft) -> Option<ManualCategoryIdentity> {
    if !preview_manual_identity_field_owned(draft, PreviewManualIdentityField::Category) {
        return None;
    }

    Some(ManualCategoryIdentity {
        preview_type: draft.preview_type.clone(),
        category_id: draft.category_id,
        main_category: draft.preview_main_category.clone(),
        sub_category: draft.preview_sub_category.clone(),
    })
}

fn restore_manual_category_identity(
    draft: &mut ImportPreviewDraft,
    identity: Option<&ManualCategoryIdentity>,
) {
    let Some(identity) = identity else {
        return;
    };
    draft.preview_type = identity.preview_type.clone();
    draft.category_id = identity.category_id;
    draft.preview_main_category = identity.main_category.clone();
    draft.preview_sub_category = identity.sub_category.clone();
}
