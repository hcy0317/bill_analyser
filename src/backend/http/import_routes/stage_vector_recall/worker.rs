type RecallFeatureGroupKey = (String, BTreeMap<String, String>);
type RecallTargetSlot = (usize, usize);

/// 在当前 async 运行时内复用共享 Weaviate client、去重特征并限流执行向量召回（不阻塞 Tokio 线程）。
async fn run_import_learning_vector_recall_async(
    state: &HttpAppState,
    user_id: i64,
    requests: Vec<ImportLearningVectorRecallRequestDraft>,
    allowed_feature_keys: Option<&[String]>,
) -> (String, Vec<ImportLearningVectorRecallResult>) {
    let weaviate_config = &state.config.weaviate;
    if requests.is_empty() || !weaviate_config.enabled {
        return ("searched".to_string(), Vec::new());
    }
    let client: WeaviateHttpClient = match state.weaviate_client() {
        Ok(client) => client,
        Err(error) => return (format!("degraded:{error}"), Vec::new()),
    };
    // Deduplicate identical (transaction_type_scope, features) requests across drafts in the batch.
    let mut grouped: BTreeMap<RecallFeatureGroupKey, Vec<RecallTargetSlot>> =
        BTreeMap::new();
    for draft in requests {
        grouped
            .entry((draft.transaction_type_scope, draft.features))
            .or_default()
            .push((draft.draft_index, draft.scope_order));
    }
    let total = grouped.len();
    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(
        IMPORT_VECTOR_RECALL_MAX_CONCURRENCY,
    ));
    let consecutive_errors = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let allowed_keys = allowed_feature_keys.map(|keys| std::sync::Arc::new(keys.to_vec()));
    let deadline = tokio::time::Instant::now()
        + StdDuration::from_millis(IMPORT_VECTOR_RECALL_BATCH_BUDGET_MS);
    let mut tasks = tokio::task::JoinSet::new();
    for ((transaction_type_scope, features), targets) in grouped {
        if consecutive_errors.load(std::sync::atomic::Ordering::Relaxed)
            >= IMPORT_VECTOR_RECALL_CIRCUIT_BREAKER_THRESHOLD
        {
            break;
        }
        let Ok(permit) =
            tokio::time::timeout_at(deadline, semaphore.clone().acquire_owned()).await
        else {
            break;
        };
        let Ok(permit) = permit else {
            break;
        };
        let client = client.clone();
        let config = weaviate_config.clone();
        let allowed = allowed_keys.clone();
        let err_counter = std::sync::Arc::clone(&consecutive_errors);
        tasks.spawn(async move {
            let _permit = permit;
            if err_counter.load(std::sync::atomic::Ordering::Relaxed)
                >= IMPORT_VECTOR_RECALL_CIRCUIT_BREAKER_THRESHOLD
            {
                return (targets, Err("circuit_open".to_string()));
            }
            let request = WeaviateImportLearningRecallRequest {
                user_id,
                features,
                transaction_type_scope,
                limit: WEAVIATE_RECALL_DEFAULT_LIMIT,
            };
            let res = recall_import_learning_candidates_with_client(
                &client,
                &config,
                &request,
                allowed.as_deref().map(Vec::as_slice),
            )
            .await;
            match res {
                Ok(hits) => {
                    err_counter.store(0, std::sync::atomic::Ordering::Relaxed);
                    (targets, Ok(hits))
                }
                Err(error) => {
                    err_counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    (targets, Err(error.to_string()))
                }
            }
        });
    }
    let mut results = Vec::new();
    let mut errors = 0usize;
    let mut completed = 0usize;
    let mut first_error = None;
    while let Ok(Some(joined)) = tokio::time::timeout_at(deadline, tasks.join_next()).await {
        match joined {
            Ok((targets, Ok(hits))) => {
                completed += 1;
                if !hits.is_empty() {
                    for (draft_index, scope_order) in targets {
                        results.push(ImportLearningVectorRecallResult {
                            draft_index,
                            scope_order,
                            hits: hits.clone(),
                        });
                    }
                }
            }
            Ok((_, Err(error))) => {
                errors += 1;
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
            Err(error) => {
                errors += 1;
                if first_error.is_none() {
                    first_error = Some(error.to_string());
                }
            }
        }
    }
    tasks.abort_all();
    let incomplete = completed + errors < total;
    if (errors > 0
        && results.is_empty()
        && errors >= total.min(IMPORT_VECTOR_RECALL_CIRCUIT_BREAKER_THRESHOLD))
        || (incomplete && results.is_empty())
    {
        return (
            format!(
                "degraded:{}",
                first_error.unwrap_or_else(|| {
                    if incomplete {
                        "budget_exceeded".to_string()
                    } else {
                        "recall_failed".to_string()
                    }
                })
            ),
            Vec::new(),
        );
    }
    if incomplete {
        return ("degraded:partial".to_string(), results);
    }
    if errors > 0 {
        tracing::warn!(
            domain = "import_parser",
            operation = "import_learning_vector_recall",
            failed_requests = errors,
            "some import learning vector recall requests failed"
        );
    }
    ("searched".to_string(), results)
}
