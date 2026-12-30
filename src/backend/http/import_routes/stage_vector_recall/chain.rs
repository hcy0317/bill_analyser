/// 执行导入 learning 向量召回链路；无向量源时必须跳过网络请求并保持 preview 可用。
async fn apply_import_learning_vector_recall_chain(
    connection: &Connection,
    state: &HttpAppState,
    user_id: i64,
    drafts: &mut [ImportPreviewDraft],
) -> Result<ImportLearningVectorRecallStats, bill_analyser_db::DbError> {
    let config = &state.config;
    if !config.weaviate.enabled {
        return Ok(ImportLearningVectorRecallStats {
            status: "disabled".to_string(),
            recalled: 0,
        });
    }
    let availability = load_import_learning_vector_recall_availability(connection, user_id).await?;
    if availability.feature_keys.is_empty() {
        return Ok(ImportLearningVectorRecallStats {
            status: "skipped_no_vector_sources".to_string(),
            recalled: 0,
        });
    }
    let requests = build_import_learning_vector_recall_requests(
        config,
        user_id,
        drafts,
        &availability,
    );
    if requests.is_empty() {
        return Ok(ImportLearningVectorRecallStats {
            status: "skipped_empty".to_string(),
            recalled: 0,
        });
    }

    let (status, results) = run_import_learning_vector_recall_async(
        state,
        user_id,
        requests,
        Some(&availability.feature_keys),
    )
    .await;
    let recalled =
        apply_import_learning_vector_recall_results(connection, user_id, drafts, &results).await?;
    Ok(ImportLearningVectorRecallStats { status, recalled })
}

/// 为未命中 learning 的 preview draft 构建 Weaviate recall 请求，仅查询用户存在活跃证据的 scope。
fn build_import_learning_vector_recall_requests(
    config: &HttpShellConfig,
    user_id: i64,
    drafts: &[ImportPreviewDraft],
    availability: &ImportLearningVectorRecallAvailability,
) -> Vec<ImportLearningVectorRecallRequestDraft> {
    let _ = (config, user_id);
    drafts
        .iter()
        .enumerate()
        .filter(|(_, draft)| draft.preview_matching_feedback.get("learning").is_none())
        .flat_map(|(draft_index, draft)| {
            let features = build_composite_match_features(
                &draft.preview_parser_id,
                &draft.preview_counterparty,
                &draft.preview_description,
                &draft.preview_payment_method,
            );
            let Some(features) = features else {
                return Vec::new();
            };
            import_learning_vector_recall_scopes(draft, &availability.transaction_types)
                .into_iter()
                .enumerate()
                .map(|(scope_order, transaction_type_scope)| {
                    ImportLearningVectorRecallRequestDraft {
                        draft_index,
                        scope_order,
                        features: features.clone(),
                        transaction_type_scope,
                    }
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn import_learning_vector_recall_scopes(
    draft: &ImportPreviewDraft,
    available_types: &[String],
) -> Vec<String> {
    if is_transfer_protected_preview(draft) {
        if available_types.is_empty() || available_types.iter().any(|t| t == "transfer") {
            return vec!["transfer".to_string()];
        }
        return Vec::new();
    }
    let allowed = [
        normalize_weaviate_transaction_type_scope("income"),
        normalize_weaviate_transaction_type_scope("expense"),
        normalize_weaviate_transaction_type_scope("investment"),
    ];
    if available_types.is_empty() {
        return allowed.into_iter().collect();
    }
    allowed
        .into_iter()
        .filter(|scope| available_types.iter().any(|available| available == scope))
        .collect()
}
