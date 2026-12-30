#[tracing::instrument(level = "debug", skip_all)]
/// 导入 session 内获取学习建议的运行时 handler，保持 D1 preview route envelope。
pub async fn import_learning_suggestions_get_runtime_handler(
    State(state): State<HttpAppState>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    #[cfg(not(coverage))]
    tracing::debug!(domain = "import_parser", operation = "import_learning_suggestions_get_runtime_handler", "business operation entered");
    import_learning_suggestions_response(state, session_id, headers, None).await
}

#[tracing::instrument(level = "debug", skip_all)]
/// 导入 session 内生成学习建议的运行时 handler，复用当前 preview/stage 数据。
pub async fn import_learning_suggestions_post_runtime_handler(
    State(state): State<HttpAppState>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    #[cfg(not(coverage))]
    tracing::debug!(domain = "import_parser", operation = "import_learning_suggestions_post_runtime_handler", "business operation entered");
    import_learning_suggestions_response(state, session_id, headers, Some(payload)).await
}

/// 从当前 preview rows 构建 learning 建议响应，保持候选、统计和 expected-state 同源。
#[tracing::instrument(level = "debug", skip_all)]
async fn import_learning_suggestions_response(
    state: HttpAppState,
    session_id: String,
    headers: HeaderMap,
    payload: Option<Value>,
) -> Response {
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(user_id) => user_id,
        Err(response) => return route_response(response),
    };
    let mut runtime = match open_runtime(&state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };
    if let Err(response) = init_import_runtime_schema(&runtime) {
        return route_response(response);
    }
    match get_import_session(runtime.connection(), &session_id, user_id) {
        Ok(Some(_)) => {}
        Ok(None) => return route_response(import_session_not_found_response()),
        Err(error) => return route_response(db_error_response(error)),
    }
    let (scoped_preview, applied_preview_updates) = match payload.as_ref() {
        Some(payload) => {
            let scope = match import_preview_action_scope_from_payload(payload) {
                Ok(scope) => scope,
                Err(response) => return route_response(response),
            };
            let patches = match preview_patches_from_payload(
                runtime.connection(),
                user_id,
                payload,
                500,
            ) {
                Ok(patches) => patches,
                Err(response) => return route_response(response),
            };
            match preflush_import_preview_action(
                &mut runtime,
                &session_id,
                user_id,
                &scope,
                &patches,
                500,
            ) {
                Ok(result) => (result.rows, result.applied_preview_updates),
                Err(response) => return route_response(response),
            }
        }
        _ => match get_preview_by_session(runtime.connection(), &session_id, user_id, false) {
            Ok(rows) => (rows, 0),
            Err(error) => return route_response(db_error_response(error)),
        },
    };
    if payload.is_some() && scoped_preview.is_empty() {
        return route_response(import_v2_data_response(json!({
            "session_id": session_id,
            "suggestions": [],
            "count": 0,
            "preview_ids": [],
            "applied_preview_updates": 0,
            "provider_bypassed": true,
            "runtime": "rust-import-db-runtime",
        })));
    }
    let preview_ids = payload.as_ref().map(preview_ids_from_payload).unwrap_or_default();
    let user_id_i64 = match user_id_i64_value(user_id) {
        Ok(id) => id,
        Err(response) => return route_response(response),
    };
    let account_names: HashMap<i64, String> =
        load_import_account_catalog_records(runtime.connection(), user_id_i64)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|account| (account.id, account.name))
            .collect();
    let suggestions = build_import_learning_suggestions_from_preview(
        &scoped_preview,
        &preview_ids,
        &account_names,
    );
    let suggestion_count = suggestions.len();
    route_response(import_v2_data_response(json!({
        "session_id": session_id,
        "suggestions": suggestions,
        "count": suggestion_count,
        "preview_ids": preview_ids,
        "applied_preview_updates": applied_preview_updates,
        "provider_bypassed": false,
        "runtime": "rust-import-db-runtime",
    })))
}

#[tracing::instrument(level = "debug", skip_all)]
fn build_import_learning_suggestions_from_preview(
    preview: &[ImportPreviewRow],
    preview_ids: &[i64],
    account_names: &HashMap<i64, String>,
) -> Vec<Value> {
    let selected_ids = preview_ids.iter().copied().collect::<BTreeSet<_>>();
    struct PromotableGroup {
        match_type: &'static str,
        match_value: String,
        match_features: BTreeMap<String, String>,
        learned_type: String,
        learned_category_id: Option<i64>,
        learned_category_name: String,
        learned_source_account_id: Option<i64>,
        learned_source_account_name: String,
        learned_destination_account_id: Option<i64>,
        learned_destination_account_name: String,
        summary: String,
        source_preview_ids: Vec<i64>,
    }
    let mut groups: BTreeMap<String, PromotableGroup> = BTreeMap::new();
    for row in preview
        .iter()
        .filter(|row| selected_ids.is_empty() || selected_ids.contains(&row.id))
    {
        if row.category_id.is_none()
            && row.preview_source_account_id.is_none()
            && row.preview_destination_account_id.is_none()
        {
            continue;
        }
        let (match_type, match_value, match_features) = if let Some(features) =
            build_composite_match_features(
                &row.preview_parser_id,
                &row.preview_counterparty,
                &row.preview_description,
                &row.preview_payment_method,
            )
        {
            let hash = composite_hash_from_features(&features);
            ("composite", hash, features)
        } else {
            let normalized_counterparty =
                bill_analyser_core::normalize_import_learning_text(Some(&Value::String(
                    row.preview_counterparty.clone(),
                )));
            let normalized_description =
                bill_analyser_core::normalize_import_learning_text(Some(&Value::String(
                    row.preview_description.clone(),
                )));
            if !normalized_counterparty.is_empty() {
                let mut features = BTreeMap::new();
                features.insert("counterparty".to_string(), normalized_counterparty.clone());
                ("counterparty", normalized_counterparty, features)
            } else if !normalized_description.is_empty() {
                let mut features = BTreeMap::new();
                features.insert("description".to_string(), normalized_description.clone());
                ("keyword", normalized_description, features)
            } else {
                continue;
            }
        };
        let group_key = format!(
            "{match_type}|{match_value}|{}|{:?}|{:?}|{:?}",
            row.preview_type,
            row.category_id,
            row.preview_source_account_id,
            row.preview_destination_account_id
        );
        let category_name = if !row.preview_sub_category.trim().is_empty()
            && !row.preview_main_category.trim().is_empty()
        {
            format!("{}/{}", row.preview_main_category.trim(), row.preview_sub_category.trim())
        } else if !row.preview_sub_category.trim().is_empty() {
            row.preview_sub_category.trim().to_string()
        } else {
            row.preview_main_category.trim().to_string()
        };
        let source_account_name = row
            .preview_source_account_id
            .and_then(|id| account_names.get(&id))
            .cloned()
            .unwrap_or_default();
        let destination_account_name = row
            .preview_destination_account_id
            .and_then(|id| account_names.get(&id))
            .cloned()
            .unwrap_or_default();
        let summary = if !row.preview_counterparty.trim().is_empty() {
            row.preview_counterparty.trim().to_string()
        } else if !row.preview_description.trim().is_empty() {
            row.preview_description.trim().to_string()
        } else {
            match_value.clone()
        };
        groups
            .entry(group_key)
            .and_modify(|group| group.source_preview_ids.push(row.id))
            .or_insert_with(|| PromotableGroup {
                match_type,
                match_value,
                match_features,
                learned_type: row.preview_type.clone(),
                learned_category_id: row.category_id,
                learned_category_name: category_name,
                learned_source_account_id: row.preview_source_account_id,
                learned_source_account_name: source_account_name,
                learned_destination_account_id: row.preview_destination_account_id,
                learned_destination_account_name: destination_account_name,
                summary,
                source_preview_ids: vec![row.id],
            });
    }
    groups
        .into_values()
        .map(|group| {
            let first_id = group.source_preview_ids.first().copied().unwrap_or_default();
            let sample_count = group.source_preview_ids.len();
            let features_json = json!(group.match_features);
            json!({
                "preview_id": first_id,
                "previewId": first_id,
                "matchType": group.match_type,
                "match_type": group.match_type,
                "matchValue": group.match_value,
                "match_value": group.match_value,
                "matchFeatures": features_json,
                "match_features": features_json,
                "matchFeaturesJson": features_json.to_string(),
                "sampleCount": sample_count,
                "sample_count": sample_count,
                "sourcePreviewIds": group.source_preview_ids,
                "source_preview_ids": group.source_preview_ids,
                "learnedType": group.learned_type,
                "learned_type": group.learned_type,
                "recommended_type": group.learned_type,
                "learnedCategoryId": group.learned_category_id,
                "learned_category_id": group.learned_category_id,
                "learnedCategoryName": group.learned_category_name,
                "learned_category_name": group.learned_category_name,
                "learnedSourceAccountId": group.learned_source_account_id,
                "learned_source_account_id": group.learned_source_account_id,
                "learnedSourceAccountName": group.learned_source_account_name,
                "learned_source_account_name": group.learned_source_account_name,
                "learnedDestinationAccountId": group.learned_destination_account_id,
                "learned_destination_account_id": group.learned_destination_account_id,
                "learnedDestinationAccountName": group.learned_destination_account_name,
                "learned_destination_account_name": group.learned_destination_account_name,
                "summary": group.summary,
            })
        })
        .collect()
}

/// 把用户选中的 preview rows 晋升为 learning 样本，并记录后续自动应用所需特征。
#[tracing::instrument(level = "debug", skip_all)]
/// 将用户在导入预览中确认选中的行提升为长期学习样本、规则与向量 outbox 任务。
pub async fn import_learning_promote_runtime_handler(
    State(state): State<HttpAppState>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    #[cfg(not(coverage))]
    tracing::debug!(domain = "import_parser", operation = "import_learning_promote_runtime_handler", "business operation entered");
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(user_id) => user_id,
        Err(response) => return route_response(response),
    };
    let mut runtime = match open_runtime(&state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };
    if let Err(response) = init_import_learning_runtime_schema(&runtime) {
        return route_response(response);
    }
    match get_import_session(runtime.connection(), &session_id, user_id) {
        Ok(Some(_)) => {}
        Ok(None) => return route_response(import_session_not_found_response()),
        Err(error) => return route_response(db_error_response(error)),
    }
    let action_scope = match import_preview_action_scope_from_payload(&payload) {
        Ok(scope) => scope,
        Err(response) => return route_response(response),
    };
    let mut preview_ids: Vec<i64> = match selected_preview_rows_for_llm(runtime.connection(), &action_scope, &session_id, user_id, 500) {
        Ok(rows) => rows.into_iter().map(|row| row.id).collect(),
        Err(response) => return route_response(response),
    };
    if preview_ids.is_empty() {
        return route_response(import_v2_data_response(json!({
            "success": true,
            "session_id": session_id,
            "selected_samples": 0,
            "saved_samples": 0,
            "rules_total": 0,
            "created": 0,
            "updated": 0,
            "applied_preview_updates": 0,
            "provider_bypassed": true,
            "runtime": "rust-import-db-runtime-partial",
        })));
    }
    let applied_preview_updates =
        match apply_preview_updates_preserving_selection_from_payload(&mut runtime, &session_id, user_id, &payload) {
            Ok(updated) => updated,
            Err(response) => return route_response(response),
        };
    let annotation_samples = annotation_samples_from_payload(&payload);
    let saved_samples = if annotation_samples.is_empty() {
        0
    } else {
        match save_import_annotation_samples(
            runtime.connection_mut(),
            &session_id,
            user_id,
            &annotation_samples,
        ) {
            Ok(saved) => saved,
            Err(error) => return route_response(db_error_response(error)),
        }
    };
    preview_ids.extend(annotation_samples.iter().map(|sample| sample.preview_id));
    preview_ids.sort_unstable();
    preview_ids.dedup();
    let user_id_i64 = match user_id_i64_value(user_id) {
        Ok(id) => id,
        Err(response) => return route_response(response),
    };
    let promoted = match promote_import_preview_rows_to_learning(
        runtime.connection(),
        user_id_i64,
        &session_id,
        &preview_ids,
    )
    .await
    {
        Ok(result) => result,
        Err(error) => return route_response(db_error_response(error)),
    };
    if promoted.saved_samples > 0 {
        state.notify_weaviate_outbox();
    }
    route_response(import_v2_data_response(json!({
        "success": true,
        "session_id": session_id,
        "selected_samples": preview_ids.len(),
        "saved_samples": saved_samples.max(promoted.saved_samples as usize),
        "rules_total": promoted.rules_total,
        "created": promoted.created,
        "updated": promoted.updated,
        "applied_preview_updates": applied_preview_updates,
        "provider_bypassed": false,
        "runtime": "rust-import-db-runtime",
    })))
}

#[tracing::instrument(level = "debug", skip_all)]
/// 查询导入学习规则列表，供导入预览阶段展示可解释规则来源。
pub async fn import_learning_rules_list_runtime_handler(
    State(state): State<HttpAppState>,
    Query(query): Query<ImportLearningRulesQuery>,
    headers: HeaderMap,
) -> Response {
    #[cfg(not(coverage))]
    tracing::debug!(domain = "import_parser", operation = "import_learning_rules_list_runtime_handler", "business operation entered");
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(user_id) => user_id,
        Err(response) => return route_response(response),
    };
    let runtime = match open_runtime(&state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };
    if let Err(response) = init_import_learning_runtime_schema(&runtime) {
        return route_response(response);
    }
    let page = query.page.unwrap_or(1).max(1);
    let page_size = query.page_size().clamp(1, 500);
    let enabled_only = query.enabled_only();
    let total = match count_import_learning_rules(runtime.connection(), user_id, enabled_only) {
        Ok(total) => total,
        Err(response) => return route_response(response),
    };
    let offset = (page.saturating_sub(1)).saturating_mul(page_size);
    let rules = match load_import_learning_rules(
        runtime.connection(),
        user_id,
        enabled_only,
        page_size,
        offset,
    ) {
        Ok(rules) => rules,
        Err(response) => return route_response(response),
    };
    let total_pages = if total <= 0 {
        0
    } else {
        (total as usize).div_ceil(page_size) as i64
    };
    route_response(ImportV2RouteResponse {
        status_code: 200,
        body: json!({
            "success": true,
            "result": rules,
            "totalCount": total,
            "page": page,
            "pageSize": page_size,
            "totalPages": total_pages,
        }),
    })
}

#[tracing::instrument(level = "debug", skip_all)]
/// 更新导入学习规则状态或字段，保持 user-scope 和规则 envelope。
pub async fn import_learning_rule_update_runtime_handler(
    State(state): State<HttpAppState>,
    Path(rule_id): Path<i64>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    #[cfg(not(coverage))]
    tracing::debug!(domain = "import_parser", operation = "import_learning_rule_update_runtime_handler", "business operation entered");
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(user_id) => user_id,
        Err(response) => return route_response(response),
    };
    let object = match payload_object(&payload) {
        Ok(object) => object,
        Err(response) => return route_response(response),
    };
    let runtime = match open_runtime(&state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };
    if let Err(response) = init_import_learning_runtime_schema(&runtime) {
        return route_response(response);
    }
    if let Err(response) =
        update_import_learning_rule(runtime.connection(), rule_id, user_id, object)
    {
        return route_response(response);
    }
    match get_import_learning_rule(runtime.connection(), rule_id, user_id) {
        Ok(Some(rule)) => route_response(ImportV2RouteResponse {
            status_code: 200,
            body: json!({"success": true, "result": rule}),
        }),
        Ok(None) => route_response(import_v2_error_response(404, "Rule not found")),
        Err(response) => route_response(response),
    }
}

#[tracing::instrument(level = "debug", skip_all)]
/// 删除导入学习规则，供导入预览阶段撤销学习结果。
pub async fn import_learning_rule_delete_runtime_handler(
    State(state): State<HttpAppState>,
    Path(rule_id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    #[cfg(not(coverage))]
    tracing::debug!(domain = "import_parser", operation = "import_learning_rule_delete_runtime_handler", "business operation entered");
    let user_id = match user_id_from_headers(&headers, &state.config) {
        Ok(user_id) => user_id,
        Err(response) => return route_response(response),
    };
    let runtime = match open_runtime(&state) {
        Ok(runtime) => runtime,
        Err(response) => return route_response(response),
    };
    if let Err(response) = init_import_learning_runtime_schema(&runtime) {
        return route_response(response);
    }
    match delete_import_learning_rule(runtime.connection(), rule_id, user_id) {
        Ok(true) => route_response(ImportV2RouteResponse {
            status_code: 200,
            body: json!({"success": true, "result": true}),
        }),
        Ok(false) => route_response(import_v2_error_response(404, "Rule not found")),
        Err(response) => route_response(response),
    }
}
