#[derive(Debug)]
struct PreparedImportLearningVectorRecallCandidate<'a> {
    hit: &'a WeaviateImportLearningRecallHit,
    recommendation_key: String,
    draft_recommendation_key: String,
    learned_type: Option<String>,
    recommended_category_id: Option<i64>,
    applied_preview: Value,
}

/// 把向量召回结果按 draft 顺序应用回 preview，并写入可审核 learning feedback。
async fn apply_import_learning_vector_recall_results(
    connection: &Connection,
    user_id: i64,
    drafts: &mut [ImportPreviewDraft],
    results: &[ImportLearningVectorRecallResult],
) -> Result<usize, bill_analyser_db::DbError> {
    if results.is_empty() {
        return Ok(0);
    }
    let ids = results.iter().flat_map(|result| &result.hits)
        .filter_map(|hit| hit.postgres_source_id.strip_prefix("feature:")?.parse::<i64>().ok())
        .collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>();
    let sources = bill_analyser_db::load_import_learning_feature_vector_sources_by_ids(connection, user_id, &ids).await?
        .into_iter().map(|source| (format!("feature:{}",source.feature_id),source)).collect::<BTreeMap<_,_>>();
    let categories = load_import_intelligence_categories(connection, user_id).await?;
    let categories_by_id = categories
        .iter()
        .cloned()
        .map(|category| (category.id, category))
        .collect::<BTreeMap<_, _>>();
    let category_values = categories
        .iter()
        .map(|category| {
            json!({
                "id": category.id,
                "main_category": category.main_category,
                "sub_category": category.sub_category,
                "type": category.type_code,
            })
        })
        .collect::<Vec<_>>();
    let account_values = load_import_intelligence_accounts(connection, user_id)
        .await?
        .iter()
        .map(|account| json!({"id": account.id, "name": account.name}))
        .collect::<Vec<_>>();

    let mut hits_by_draft = BTreeMap::<
        usize,
        Vec<(usize, &WeaviateImportLearningRecallHit, Option<&str>)>,
    >::new();
    for result in results {
        for hit in &result.hits {
            let Some(source) = sources.get(&hit.postgres_source_id) else { continue; };
            if hit.transaction_type.as_deref().map(normalize_weaviate_transaction_type_scope) != source.target_payload.get("type").and_then(Value::as_str).map(normalize_weaviate_transaction_type_scope)
                || hit.category_id != source.target_payload.get("category_id").and_then(Value::as_i64)
                || hit.source_account_id != source.target_payload.get("source_account_id").and_then(Value::as_i64)
                || hit.destination_account_id != source.target_payload.get("destination_account_id").and_then(Value::as_i64) {
                continue;
            }
            hits_by_draft
                .entry(result.draft_index)
                .or_default()
                .push((
                    result.scope_order,
                    hit,
                    source
                        .source_payload
                        .get("recommendation_key")
                        .and_then(Value::as_str),
                ));
        }
    }

    let mut prepared_by_draft =
        BTreeMap::<usize, Vec<PreparedImportLearningVectorRecallCandidate<'_>>>::new();
    let mut recommendation_keys = BTreeSet::new();
    for (draft_index, mut candidates) in hits_by_draft {
        let Some(draft) = drafts.get(draft_index) else {
            continue;
        };
        if draft.preview_matching_feedback.get("learning").is_some() {
            continue;
        }
        sort_import_learning_vector_recall_candidates(&mut candidates);
        let prepared = candidates
            .into_iter()
            .filter_map(|(_, hit, pg_key)| {
                prepare_import_learning_vector_recall_hit_with_source_key(
                    user_id,
                    draft,
                    hit,
                    pg_key,
                    &categories_by_id,
                )
            })
            .inspect(|candidate| {
                recommendation_keys.insert(candidate.recommendation_key.clone());
                recommendation_keys.insert(candidate.draft_recommendation_key.clone());
            })
            .collect::<Vec<_>>();
        if !prepared.is_empty() {
            prepared_by_draft.insert(draft_index, prepared);
        }
    }

    let Some(lifecycle_user_id) = u64::try_from(user_id)
        .ok()
        .and_then(|value| UserId::new(value).ok())
    else {
        return Ok(0);
    };
    let recommendation_keys = recommendation_keys.into_iter().collect::<Vec<_>>();
    let lifecycle_views = match load_import_stage2_learning_lifecycle_views(
        connection,
        lifecycle_user_id,
        &recommendation_keys,
    )
    .await
    {
        Ok(views) => views,
        Err(error) => {
            tracing::warn!(
                domain = "import_parser",
                operation = "import_learning_vector_lifecycle_batch_read",
                error = %error,
                "vector recall lifecycle batch read failed; no derived suggestions applied"
            );
            return Ok(0);
        }
    };
    let lifecycle_by_key = lifecycle_views
        .into_iter()
        .map(|view| (view.recommendation_key.clone(), view))
        .collect::<BTreeMap<_, _>>();

    let mut applied = 0;
    for (draft_index, candidates) in prepared_by_draft {
        let Some(draft) = drafts.get_mut(draft_index) else {
            continue;
        };
        if apply_first_available_import_learning_vector_recall_candidate(
            draft,
            &candidates,
            &lifecycle_by_key,
            &category_values,
            &account_values,
        ) {
            applied += 1;
        }
    }
    Ok(applied)
}

fn apply_first_available_import_learning_vector_recall_candidate(
    draft: &mut ImportPreviewDraft,
    candidates: &[PreparedImportLearningVectorRecallCandidate<'_>],
    lifecycle_by_key: &BTreeMap<String, ImportLearningLifecycleView>,
    category_values: &[Value],
    account_values: &[Value],
) -> bool {
    candidates.iter().any(|candidate| {
        if lifecycle_by_key
            .get(&candidate.draft_recommendation_key)
            .is_some_and(|view| view.suppressed)
        {
            return false;
        }
        lifecycle_by_key
            .get(&candidate.recommendation_key)
            .and_then(|lifecycle| {
                apply_prepared_import_learning_vector_recall_hit(
                    draft,
                    candidate,
                    lifecycle,
                    category_values,
                    account_values,
                )
            })
            .is_some()
    })
}

fn sort_import_learning_vector_recall_candidates<'a>(
    candidates: &mut [(usize, &'a WeaviateImportLearningRecallHit, Option<&'a str>)],
) {
    candidates.sort_by(|left, right| {
        right
            .1
            .score
            .partial_cmp(&left.1.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.0.cmp(&right.0))
            .then_with(|| match (left.1.distance, right.1.distance) {
                (Some(left_distance), Some(right_distance)) => left_distance
                    .partial_cmp(&right_distance)
                    .unwrap_or(std::cmp::Ordering::Equal),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            })
            .then_with(|| left.1.postgres_source_id.cmp(&right.1.postgres_source_id))
    });
}

/// 准备单条 recall hit 的 recommendation key 和投影快照，不访问数据库。
#[cfg(test)]
fn prepare_import_learning_vector_recall_hit<'a>(
    user_id: i64,
    draft: &ImportPreviewDraft,
    hit: &'a WeaviateImportLearningRecallHit,
    categories_by_id: &BTreeMap<i64, ImportIntelligenceCategory>,
) -> Option<PreparedImportLearningVectorRecallCandidate<'a>> {
    prepare_import_learning_vector_recall_hit_with_source_key(
        user_id,
        draft,
        hit,
        None,
        categories_by_id,
    )
}

fn prepare_import_learning_vector_recall_hit_with_source_key<'a>(
    user_id: i64,
    draft: &ImportPreviewDraft,
    hit: &'a WeaviateImportLearningRecallHit,
    authoritative_recommendation_key: Option<&str>,
    categories_by_id: &BTreeMap<i64, ImportIntelligenceCategory>,
) -> Option<PreparedImportLearningVectorRecallCandidate<'a>> {
    if hit
        .rule_state
        .as_deref()
        .filter(|state| *state == WEAVIATE_RULE_STATE_POSTGRES_AUTHORITATIVE)
        .is_none()
        || hit.score < 0.70
    {
        return None;
    }
    let transfer_protected = is_transfer_protected_preview(draft);
    let raw_learned_type = hit
        .transaction_type
        .as_deref()
        .and_then(normalize_transaction_type_text);
    let learned_type =
        learning_projection_type_for_transfer_authority(raw_learned_type, transfer_protected);
    let candidate_preview_type = if transfer_protected {
        "转账"
    } else {
        learned_type
            .as_deref()
            .unwrap_or_else(|| draft.preview_type.trim())
    };
    let learned_category = hit.category_id.and_then(|category_id| {
        let category = categories_by_id.get(&category_id)?;
        if transfer_protected && category.type_code != 4 {
            return None;
        }
        category_type_matches_learning_projection(category.type_code, candidate_preview_type)
            .then_some(category)
    });
    let recommended_category_id = learned_category.map(|category| category.id);
    if learned_type.is_none()
        && recommended_category_id.is_none()
        && hit.source_account_id.is_none()
        && hit.destination_account_id.is_none()
    {
        return None;
    }

    let vector_rule = ImportIntelligenceLearningRule {
        id: 0,
        recommendation_key: String::new(),
        parser_id: String::new(),
        composite_hash: String::new(),
        match_features: BTreeMap::new(),
        learned_type: learned_type.clone(),
        learned_category_id: recommended_category_id,
        learned_source_account_id: hit.source_account_id,
        learned_destination_account_id: hit.destination_account_id,
    };
    let mut recommended_draft = draft.clone();
    apply_learning_rule_projection(
        &mut recommended_draft,
        learned_type.as_deref(),
        learned_category,
        &vector_rule,
        transfer_protected,
    );
    let applied_preview = import_preview_stage2_snapshot(&recommended_draft);
    if learned_type.is_none()
        && recommended_category_id.is_none()
        && applied_preview == import_preview_stage2_snapshot(draft)
    {
        return None;
    }
    let draft_recommendation_key = build_import_learning_recommendation_key(
        &ImportLearningRecommendationKeyInput {
            user_id,
            recommended_type: learned_type
                .clone()
                .unwrap_or_else(|| recommended_draft.preview_type.clone()),
            recommended_category_id,
            recommended_source_account_id: hit.source_account_id,
            recommended_destination_account_id: hit.destination_account_id,
            transaction_type_scope: draft.preview_type.clone(),
            parser_bucket: draft.preview_parser_id.clone(),
            counterparty_bucket: draft.preview_counterparty.clone(),
            payment_bucket: draft.preview_payment_method.clone(),
            description_bucket: draft.preview_description.clone(),
            amount_bucket: Some(
                amount_cents_bucket(Some(&json!(draft.preview_amount_cents))).to_string(),
            ),
            transfer_protected,
            ..ImportLearningRecommendationKeyInput::default()
        },
    );
    let recommendation_key = authoritative_recommendation_key
        .or(hit.recommendation_key.as_deref())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| draft_recommendation_key.clone());
    Some(PreparedImportLearningVectorRecallCandidate {
        hit,
        recommendation_key,
        draft_recommendation_key,
        learned_type,
        recommended_category_id,
        applied_preview,
    })
}

/// 应用已准备的 recall hit，只消费同批 lifecycle snapshot，不执行数据库读取。
fn apply_prepared_import_learning_vector_recall_hit(
    draft: &mut ImportPreviewDraft,
    candidate: &PreparedImportLearningVectorRecallCandidate<'_>,
    lifecycle: &ImportLearningLifecycleView,
    category_values: &[Value],
    account_values: &[Value],
) -> Option<()> {
    if lifecycle.recommendation_key != candidate.recommendation_key || lifecycle.suppressed {
        return None;
    }
    let hit = candidate.hit;
    let learned_type = &candidate.learned_type;
    let recommended_category_id = candidate.recommended_category_id;
    let recommendation_key = &candidate.recommendation_key;
    let mut rule_payload = Map::new();
    rule_payload.insert("learned_type".to_string(), json!(learned_type));
    rule_payload.insert(
        "learned_category_id".to_string(),
        json!(recommended_category_id),
    );
    rule_payload.insert(
        "learned_source_account_id".to_string(),
        json!(hit.source_account_id),
    );
    rule_payload.insert(
        "learned_destination_account_id".to_string(),
        json!(hit.destination_account_id),
    );
    let previous_preview = import_preview_stage2_snapshot(draft);
    let recommended_type_value = candidate
        .applied_preview
        .get("preview_type")
        .cloned()
        .unwrap_or_else(|| json!(draft.preview_type.clone()));
    matching_feedback_object_mut(draft).insert(
        "learning".to_string(),
        json!({
            "rule_id": Value::Null,
            "score": hit.score,
            "mode": "vector",
            "reason": format!(
                "weaviate vector recall | {} | distance={}",
                hit.postgres_source_id,
                hit.distance
                    .map(|distance| format!("{distance:.4}"))
                    .unwrap_or_else(|| "unknown".to_string())
            ),
            "summary": build_learning_rule_result_summary(&rule_payload, category_values, account_values),
            "recommended_type": recommended_type_value,
            "review_status": "pending",
            "auto_apply": false,
            "auto_apply_blocked_reason": if lifecycle.auto_apply_enabled {
                "weaviate_metadata_is_derived"
            } else {
                ""
            },
            "source": "weaviate_vector_recall",
            "recommendation_key": recommendation_key,
            "vector_recommendation_key": hit.recommendation_key,
            "postgres_source_id": hit.postgres_source_id,
            "feature_key": hit.feature_key,
            "lifecycle_status": lifecycle.status.clone(),
            "signal_state": if lifecycle.auto_apply_enabled {
                "yellow".to_string()
            } else {
                lifecycle.signal_state.clone()
            },
            "accepted_count": lifecycle.accepted_count,
            "rejected_count": lifecycle.rejected_count,
            "auto_applied_count": lifecycle.auto_applied_count,
            "previous_preview": previous_preview,
            "applied_preview": candidate.applied_preview.clone(),
        }),
    );
    Some(())
}
