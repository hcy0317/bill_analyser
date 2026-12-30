/// Only the exact identity projected by a rule belongs to that rule. A learning
/// snapshot includes untouched fields too, so compare it to its pre-apply image.
fn clear_automatic_identities(draft: &mut ImportPreviewDraft) {
    let feedback = &draft.preview_matching_feedback;
    let learning = &feedback["learning"];
    let automatic = |field: PreviewManualIdentityField, current: Option<i64>,
                     rule: &Value, rule_key: &str, snapshot_key: &str| {
        let Some(id) = current else { return false };
        if field.is_marked(feedback) {
            return false;
        }
        (rule["review_status"] == "auto_applied" && rule[rule_key] == id)
            || (learning["review_status"] == "auto_applied"
                && learning["applied_preview"][snapshot_key] == id
                && learning["previous_preview"][snapshot_key] != id)
    };
    if automatic(PreviewManualIdentityField::Category, draft.category_id,
        &feedback["category_rule"], "category_id", "category_id") {
        draft.category_id = None;
        draft.preview_main_category.clear();
        draft.preview_sub_category.clear();
    }
    if automatic(PreviewManualIdentityField::SourceAccount, draft.preview_source_account_id,
        &feedback["account_rule"]["source"], "account_id", "preview_source_account_id") {
        draft.preview_source_account_id = None;
    }
    if automatic(PreviewManualIdentityField::DestinationAccount, draft.preview_destination_account_id,
        &feedback["account_rule"]["destination"], "account_id", "preview_destination_account_id") {
        draft.preview_destination_account_id = None;
    }
    // A historical null cannot confer manual ownership on a future automatic match.
    let identities = [
        (PreviewManualIdentityField::Category, draft.category_id),
        (PreviewManualIdentityField::SourceAccount, draft.preview_source_account_id),
        (PreviewManualIdentityField::DestinationAccount, draft.preview_destination_account_id),
    ];
    let feedback = matching_feedback_object_mut(draft);
    if let Some(fields) = feedback.get_mut("annotation").and_then(|annotation| {
        annotation.get_mut("manual_fields").and_then(Value::as_object_mut)
    }) {
        for (field, id) in identities {
            if id.is_none() && fields.get(field.key()) == Some(&Value::Bool(true)) {
                fields.insert(field.key().into(), Value::Bool(false));
            }
        }
    }
    feedback.remove("category_rule");
    feedback.remove("account_rule");
    if feedback.get("account").is_some_and(|account| account["source"] == "account_rules") {
        feedback.remove("account");
    }
    if let Some(transfer) = feedback.get_mut("transfer").and_then(Value::as_object_mut) {
        if transfer.get("account_resolution").and_then(Value::as_str) == Some("account_rules") {
            transfer.remove("account_resolution");
            transfer.remove("resolved_source_account_id");
            transfer.remove("resolved_destination_account_id");
        }
    }
}

/// A null in this request is intentional, unlike an old empty row awaiting repair.
fn preserve_reclassification_clears(
    draft: &mut ImportPreviewDraft,
    edit: &ImportPreviewPatch,
    edited_type: &str,
) {
    let cleared = |field| edit.changes.contains(&(field, ImportPreviewPatchValue::Null));
    let category = cleared(ImportPreviewPatchField::CategoryId);
    let source = cleared(ImportPreviewPatchField::SourceAccountId);
    let destination = cleared(ImportPreviewPatchField::DestinationAccountId);
    if !category && !source && !destination {
        return;
    }
    if category {
        draft.category_id = None;
        draft.preview_main_category.clear();
        draft.preview_sub_category.clear();
        if preview_type_code(edited_type) != Some(4) {
            draft.preview_type = edited_type.to_string();
        }
        matching_feedback_object_mut(draft).remove("category_rule");
    }
    for (clear, role) in [(source, "source"), (destination, "destination")] {
        if !clear {
            continue;
        }
        if role == "source" {
            draft.preview_source_account_id = None;
        } else {
            draft.preview_destination_account_id = None;
        }
        let feedback = matching_feedback_object_mut(draft);
        if let Some(rules) = feedback.get_mut("account_rule").and_then(Value::as_object_mut) {
            rules.remove(role);
            if rules.is_empty() {
                feedback.remove("account_rule");
            }
        }
        let has_rules = feedback.contains_key("account_rule");
        if let Some(summary) = feedback.get_mut("account").and_then(Value::as_object_mut)
            .filter(|summary| summary.get("source").and_then(Value::as_str) == Some("account_rules"))
        {
            summary.remove(&format!("{role}_account_id"));
            summary.remove(&format!("{role}_account_name"));
            if !has_rules {
                feedback.remove("account");
            }
        }
        if let Some(transfer) = feedback.get_mut("transfer").and_then(Value::as_object_mut)
            .filter(|transfer| transfer.get("account_resolution").and_then(Value::as_str) == Some("account_rules"))
        {
            transfer.remove(&format!("resolved_{role}_account_id"));
            if !has_rules {
                transfer.remove("account_resolution");
                transfer.remove("resolved_source_account_id");
                transfer.remove("resolved_destination_account_id");
            }
        }
    }
    let snapshot = import_preview_stage2_snapshot(draft);
    let feedback = matching_feedback_object_mut(draft);
    if let Some(learning) = feedback.get_mut("learning").filter(|item| item["review_status"] == "auto_applied") {
        learning["applied_preview"] = snapshot.clone();
    }
    feedback.insert("stage2_baseline".into(), snapshot);
}

#[tracing::instrument(level = "debug", skip_all)]
fn import_preview_draft_from_row(row: &ImportPreviewRow) -> ImportPreviewDraft {
    ImportPreviewDraft {
        preview_date: row.preview_date.clone(),
        preview_type: row.preview_type.clone(),
        preview_amount_cents: row.preview_amount_cents,
        preview_destination_amount_cents: row.preview_destination_amount_cents,
        category_id: row.category_id,
        preview_main_category: row.preview_main_category.clone(),
        preview_sub_category: row.preview_sub_category.clone(),
        preview_source_account_id: row.preview_source_account_id,
        preview_destination_account_id: row.preview_destination_account_id,
        preview_counterparty: row.preview_counterparty.clone(),
        preview_payment_method: row.preview_payment_method.clone(),
        preview_description: row.preview_description.clone(),
        preview_parser_id: row.preview_parser_id.clone(),
        preview_parser_tags: Some(json!(row.preview_parser_tags)),
        preview_recurring_id: row.preview_recurring_id,
        preview_recurring_name: row.preview_recurring_name.clone(),
        preview_recurring_candidate_count: row.preview_recurring_candidate_count,
        preview_recurring_match_score: row.preview_recurring_match_score,
        preview_recurring_match_reasons: row.preview_recurring_match_reasons.clone(),
        preview_recurring_matched_date: row.preview_recurring_matched_date.clone(),
        preview_selected: row.preview_selected,
        dedup_type: (!row.dedup_type.trim().is_empty()).then(|| row.dedup_type.clone()),
        dedup_source_ids: row.dedup_source_ids.clone(),
        preview_matching_feedback: row.preview_matching_feedback.clone(),
    }
}

#[tracing::instrument(level = "debug", skip_all)]
fn import_preview_patch_from_draft(preview_id: i64, draft: &ImportPreviewDraft) -> ImportPreviewPatch {
    ImportPreviewPatch::new(preview_id).with_changes([
        (
            ImportPreviewPatchField::Type,
            ImportPreviewPatchValue::Text(draft.preview_type.clone()),
        ),
        (
            ImportPreviewPatchField::MainCategory,
            ImportPreviewPatchValue::Text(draft.preview_main_category.clone()),
        ),
        (
            ImportPreviewPatchField::SubCategory,
            ImportPreviewPatchValue::Text(draft.preview_sub_category.clone()),
        ),
        (
            ImportPreviewPatchField::CategoryId,
            optional_i64_patch_value(draft.category_id),
        ),
        (
            ImportPreviewPatchField::SourceAccountId,
            optional_i64_patch_value(draft.preview_source_account_id),
        ),
        (
            ImportPreviewPatchField::DestinationAccountId,
            optional_i64_patch_value(draft.preview_destination_account_id),
        ),
        (
            ImportPreviewPatchField::DestinationAmount,
            ImportPreviewPatchValue::Integer(draft.preview_destination_amount_cents),
        ),
        (
            ImportPreviewPatchField::RecurringId,
            optional_i64_patch_value(draft.preview_recurring_id),
        ),
        (
            ImportPreviewPatchField::RecurringName,
            ImportPreviewPatchValue::Text(draft.preview_recurring_name.clone()),
        ),
        (
            ImportPreviewPatchField::RecurringCandidateCount,
            ImportPreviewPatchValue::Integer(draft.preview_recurring_candidate_count),
        ),
        (
            ImportPreviewPatchField::RecurringMatchScore,
            ImportPreviewPatchValue::Real(draft.preview_recurring_match_score),
        ),
        (
            ImportPreviewPatchField::RecurringMatchReasons,
            ImportPreviewPatchValue::Text(draft.preview_recurring_match_reasons.clone()),
        ),
        (
            ImportPreviewPatchField::RecurringMatchedDate,
            ImportPreviewPatchValue::Text(draft.preview_recurring_matched_date.clone()),
        ),
        (
            ImportPreviewPatchField::MatchingFeedback,
            ImportPreviewPatchValue::Json(draft.preview_matching_feedback.clone()),
        ),
        (
            ImportPreviewPatchField::Selected,
            ImportPreviewPatchValue::Bool(draft.preview_selected),
        ),
    ])
}

fn optional_i64_patch_value(value: Option<i64>) -> ImportPreviewPatchValue {
    value.map_or(ImportPreviewPatchValue::Null, ImportPreviewPatchValue::Integer)
}
