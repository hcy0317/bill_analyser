/// 校验 LLM 建议的交易类型，未获得结构化转账授权时禁止应用转账语义。
fn llm_suggested_type_for_preview(
    preview: &ImportPreviewRow,
    suggestion: &ImportPreviewLlmSuggestion,
) -> (Option<String>, Option<String>) {
    let raw_type = suggestion.suggested_type.trim();
    if raw_type.is_empty() {
        return (None, None);
    }
    let Some(type_code) = preview_category_type_code(raw_type) else {
        return (None, Some("invalid_type".to_string()));
    };
    let Some(normalized_type) = preview_type_label_from_code(type_code).map(str::to_string) else {
        return (None, Some("invalid_type".to_string()));
    };
    let transfer_authorized = preview_has_authorized_transfer_feedback(preview);
    if type_code == 4 && !transfer_authorized {
        return (None, Some("unauthorized_transfer".to_string()));
    }
    if transfer_authorized && type_code != 4 {
        return (None, Some("transfer_protected".to_string()));
    }
    (Some(normalized_type), None)
}

/// 解析 LLM 建议分类并在用户分类范围内匹配，转账保护会限制可选分类类型。
async fn resolve_llm_suggested_category(
    connection: &mut sqlx::PgConnection,
    user_id: i64,
    suggestion: &ImportPreviewLlmSuggestion,
    transfer_authorized: bool,
) -> DbResult<Option<ImportPreviewLlmCategoryMatch>> {
    let main_category = suggestion.suggested_main_category.trim();
    let sub_category = suggestion.suggested_sub_category.trim();
    if suggestion.suggested_category_id.is_none()
        && main_category.is_empty()
        && sub_category.is_empty()
    {
        return Ok(None);
    }
    let suggested_type_code = preview_category_type_code(&suggestion.suggested_type);
    let suggested_category_id = suggestion.suggested_category_id;

    let rows = sqlx::query(
        r#"
            SELECT id, category_type, path, name
            FROM categories
            WHERE user_id = $1 AND is_active = true
            ORDER BY display_order ASC, id ASC
            FOR SHARE
            "#,
    )
    .bind(user_id)
    .fetch_all(connection)
    .await?;
    for row in rows {
        let id: i64 = row.try_get("id")?;
        let category_type: Option<String> = row.try_get("category_type")?;
        let path: Option<String> = row.try_get("path")?;
        let name: String = row.try_get("name")?;
        let type_code = category_type
            .as_deref()
            .and_then(preview_category_type_code);
        if type_code == Some(4) && !transfer_authorized {
            continue;
        }
        if transfer_authorized && type_code != Some(4) {
            continue;
        }
        if let (Some(suggested_type_code), Some(type_code)) = (suggested_type_code, type_code) {
            if suggested_type_code == 4 && type_code != 4 {
                continue;
            }
        }
        let (candidate_main, candidate_sub) =
            category_names_from_postgres_path(path.as_deref(), &name);
        if let Some(suggested_category_id) = suggested_category_id {
            if id == suggested_category_id {
                return Ok(Some(ImportPreviewLlmCategoryMatch {
                    id,
                    type_code,
                    main_category: candidate_main,
                    sub_category: candidate_sub,
                }));
            }
            continue;
        }
        if candidate_main.trim() == main_category && candidate_sub.trim() == sub_category {
            return Ok(Some(ImportPreviewLlmCategoryMatch {
                id,
                type_code,
                main_category: candidate_main,
                sub_category: candidate_sub,
            }));
        }
    }
    Ok(None)
}

/// 判断预览行是否已有用户确认的转账候选反馈，作为 LLM 转账应用的前置授权。
fn preview_has_authorized_transfer_feedback(preview: &ImportPreviewRow) -> bool {
    let Some(transfer) = preview
        .preview_matching_feedback
        .get("transfer")
        .and_then(Value::as_object)
    else {
        return false;
    };
    let review_status = transfer
        .get("review_status")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if review_status == "rejected" {
        return false;
    }
    transfer
        .get("candidate_type")
        .and_then(Value::as_str)
        .is_some_and(|candidate_type| {
            matches!(
                candidate_type.trim().to_ascii_lowercase().as_str(),
                "transfer" | "transfer_cross_batch"
            )
        })
}

fn preview_type_label_from_code(type_code: i64) -> Option<&'static str> {
    match type_code {
        2 => Some("收入"),
        3 => Some("支出"),
        4 => Some("转账"),
        5 => Some("投资"),
        _ => None,
    }
}

/// 判断分类建议为何无法应用，便于写入 LLM signal 供前端解释。
fn category_ignored_reason_for_llm_suggestion(
    suggestion: &ImportPreviewLlmSuggestion,
    suggested_category: Option<&ImportPreviewLlmCategoryMatch>,
) -> Option<&'static str> {
    if suggested_category.is_none()
        && (suggestion.suggested_category_id.is_some()
            || !suggestion.suggested_main_category.trim().is_empty()
            || !suggestion.suggested_sub_category.trim().is_empty())
    {
        return Some("unresolved_or_unauthorized_category");
    }
    None
}

fn apply_resolved_llm_category_patch(
    mut patch: ImportPreviewPatch,
    applied_fields: &mut Vec<String>,
    suggested_category: Option<&ImportPreviewLlmCategoryMatch>,
) -> ImportPreviewPatch {
    let Some(category) = suggested_category else {
        return patch;
    };

    applied_fields.push("category_id".to_string());
    patch = patch.with_change(
        ImportPreviewPatchField::CategoryId,
        ImportPreviewPatchValue::Integer(category.id),
    );
    applied_fields.push("main_category".to_string());
    patch = patch.with_change(
        ImportPreviewPatchField::MainCategory,
        ImportPreviewPatchValue::Text(category.main_category.clone()),
    );
    applied_fields.push("sub_category".to_string());
    patch = patch.with_change(
        ImportPreviewPatchField::SubCategory,
        ImportPreviewPatchValue::Text(category.sub_category.clone()),
    );
    patch
}

/// Builds a pending signal and only fills currently unowned missing identities.
fn prepare_llm_preview_patch(
    preview: &ImportPreviewRow,
    request: &ImportPreviewLlmApplyRequest<'_>,
    suggested_category: Option<&ImportPreviewLlmCategoryMatch>,
) -> (ImportPreviewPatch, Vec<String>) {
    use bill_analyser_core::import_pipeline::PreviewManualIdentityField;

    let mut applied_fields = Vec::new();
    let mut patch = ImportPreviewPatch::new(request.preview_id);
    let (suggested_type, suggested_type_ignored_reason) =
        llm_suggested_type_for_preview(preview, request.suggestion);
    let feedback = &preview.preview_matching_feedback;
    let may_fill_category =
        preview.category_id.is_none() && !PreviewManualIdentityField::Category.is_marked(feedback);
    let resolved_category = suggested_category;
    let suggested_category = suggested_category.filter(|_| may_fill_category);
    let category_type = suggested_category
        .as_ref()
        .and_then(|category| category.type_code)
        .and_then(preview_type_label_from_code)
        .map(str::to_string);
    let applied_type = if may_fill_category {
        category_type.or(suggested_type.clone())
    } else {
        None
    };
    if let Some(value) = applied_type.as_ref() {
        applied_fields.push("type".to_string());
        patch = patch.with_change(
            ImportPreviewPatchField::Type,
            ImportPreviewPatchValue::Text(value.clone()),
        );
    }
    patch = apply_resolved_llm_category_patch(patch, &mut applied_fields, suggested_category);
    if let Some(value) = request.suggestion.resolved_source_account_id.filter(|_| {
        preview.preview_source_account_id.is_none()
            && !PreviewManualIdentityField::SourceAccount.is_marked(feedback)
    }) {
        applied_fields.push("source_account_id".to_string());
        patch = patch.with_change(
            ImportPreviewPatchField::SourceAccountId,
            ImportPreviewPatchValue::Integer(value),
        );
    }
    if let Some(value) = request
        .suggestion
        .resolved_destination_account_id
        .filter(|_| {
            preview.preview_destination_account_id.is_none()
                && !PreviewManualIdentityField::DestinationAccount.is_marked(feedback)
                && matches!(
                    applied_type.as_deref().unwrap_or(&preview.preview_type),
                    "转账" | "transfer"
                )
        })
    {
        applied_fields.push("destination_account_id".to_string());
        patch = patch.with_change(
            ImportPreviewPatchField::DestinationAccountId,
            ImportPreviewPatchValue::Integer(value),
        );
    }
    let mut feedback = preview.preview_matching_feedback.clone();
    let category_ignored_reason =
        category_ignored_reason_for_llm_suggestion(request.suggestion, suggested_category);
    let resolved_main_category = if !request.suggestion.suggested_main_category.trim().is_empty() {
        request.suggestion.suggested_main_category.clone()
    } else {
        resolved_category
            .map(|category| category.main_category.clone())
            .unwrap_or_default()
    };
    let resolved_sub_category = if !request.suggestion.suggested_sub_category.trim().is_empty() {
        request.suggestion.suggested_sub_category.clone()
    } else {
        resolved_category
            .map(|category| category.sub_category.clone())
            .unwrap_or_default()
    };
    let applied_source_account_id = request.suggestion.resolved_source_account_id.filter(|_| {
        preview.preview_source_account_id.is_none()
            && !PreviewManualIdentityField::SourceAccount.is_marked(&preview.preview_matching_feedback)
    });
    let applied_destination_account_id = request
        .suggestion
        .resolved_destination_account_id
        .filter(|_| {
            preview.preview_destination_account_id.is_none()
                && !PreviewManualIdentityField::DestinationAccount
                    .is_marked(&preview.preview_matching_feedback)
                && matches!(
                    applied_type.as_deref().unwrap_or(&preview.preview_type),
                    "转账" | "transfer"
                )
        });
    let previous_preview = json!({
        "preview_type": preview.preview_type,
        "category_id": preview.category_id,
        "preview_main_category": preview.preview_main_category,
        "preview_sub_category": preview.preview_sub_category,
        "preview_source_account_id": preview.preview_source_account_id,
        "preview_destination_account_id": preview.preview_destination_account_id,
    });
    let mut applied_preview = serde_json::Map::new();
    if let Some(value) = applied_type.as_ref() {
        applied_preview.insert("preview_type".to_string(), json!(value));
    }
    if let Some(category) = suggested_category {
        applied_preview.insert("category_id".to_string(), json!(category.id));
        applied_preview.insert("preview_main_category".to_string(), json!(category.main_category));
        applied_preview.insert("preview_sub_category".to_string(), json!(category.sub_category));
    }
    if let Some(value) = applied_source_account_id {
        applied_preview.insert("preview_source_account_id".to_string(), json!(value));
    }
    if let Some(value) = applied_destination_account_id {
        applied_preview.insert("preview_destination_account_id".to_string(), json!(value));
    }
    let llm_signal = json!({
        "suggested_type": request.suggestion.suggested_type.clone(),
        "applied_type": applied_type.clone(),
        "suggested_main_category": resolved_main_category,
        "suggested_sub_category": resolved_sub_category,
        "requested_category_id": request.suggestion.suggested_category_id,
        "suggested_category_id": suggested_category.map(|category| category.id),
        "suggested_source_account": request.suggestion.suggested_source_account.clone(),
        "suggested_destination_account": request.suggestion.suggested_destination_account.clone(),
        "resolved_source_account_id": request.suggestion.resolved_source_account_id,
        "resolved_destination_account_id": request.suggestion.resolved_destination_account_id,
        "confidence": request.suggestion.confidence,
        "reason": request.suggestion.reason.clone(),
        "review_status": "pending",
        "source": "llm_preview_recommendation",
        "producer": "llm",
        "actor": "system",
        "request_row_version": request.expected_row_version,
        "type_ignored_reason": suggested_type_ignored_reason.clone(),
        "category_ignored_reason": category_ignored_reason,
        "applied_fields": applied_fields.clone(),
        "previous_preview": previous_preview,
        "applied_preview": Value::Object(applied_preview),
    });
    if !feedback.is_object() {
        feedback = json!({});
    }
    feedback
        .as_object_mut()
        .expect("feedback object")
        .insert("llm".to_string(), llm_signal);
    patch = patch.with_change(
        ImportPreviewPatchField::MatchingFeedback,
        ImportPreviewPatchValue::Json(feedback),
    );
    (
        patch.with_expected_row_version(request.expected_row_version),
        applied_fields,
    )
}
