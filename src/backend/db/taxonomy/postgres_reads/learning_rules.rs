/// 学习规则允许编辑的 PostgreSQL 字段；`learned_category_id` 的外层 Option 区分省略与显式清空。
#[derive(Debug, Clone, Default)]
pub struct PostgresLearningRuleUpdate {
    pub match_value: Option<String>,
    pub match_features: Option<Value>,
    pub learned_type: Option<String>,
    pub learned_category_id: Option<Option<i64>>,
    pub enabled: Option<bool>,
}

/// 统计当前用户 PostgreSQL lifecycle 学习规则，保持 enabled 过滤与列表一致。
pub async fn count_postgres_learning_rules(
    pool: &PostgresPool,
    user_id: i64,
    enabled_only: Option<bool>,
) -> DbResult<i64> {
    sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM import_learning_lifecycle
        WHERE user_id = $1
          AND (
            $2::BOOLEAN IS NULL
            OR (status NOT IN ('suppressed', 'disabled')) = $2
          )
        "#,
    )
    .bind(user_id)
    .bind(enabled_only)
    .fetch_one(pool)
    .await
    .map_err(Into::into)
}

/// 分页读取当前用户 PostgreSQL lifecycle 学习规则，返回学习中心约定的 snake_case DTO。
pub async fn list_postgres_learning_rules(
    pool: &PostgresPool,
    user_id: i64,
    enabled_only: Option<bool>,
    limit: usize,
    offset: usize,
) -> DbResult<Vec<Value>> {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let offset = i64::try_from(offset).unwrap_or(i64::MAX);
    let rows = sqlx::query(
        r#"
        SELECT l.id, l.recommendation_type, l.recommendation_key, l.status,
               l.accepted_count, l.auto_applied_count, l.last_feedback_at,
               l.metadata, l.created_at, l.updated_at, l.version,
               COALESCE(NULLIF(c.path, ''), c.name) AS learned_category_name,
               sa.name AS learned_source_account_name,
               da.name AS learned_destination_account_name
        FROM import_learning_lifecycle l
        LEFT JOIN categories c
          ON c.user_id = l.user_id
         AND c.id = CASE WHEN l.metadata->>'learned_category_id' ~ '^[0-9]+$' THEN (l.metadata->>'learned_category_id')::bigint END
        LEFT JOIN accounts sa
          ON sa.user_id = l.user_id
         AND sa.id = CASE WHEN l.metadata->>'learned_source_account_id' ~ '^[0-9]+$' THEN (l.metadata->>'learned_source_account_id')::bigint END
        LEFT JOIN accounts da
          ON da.user_id = l.user_id
         AND da.id = CASE WHEN l.metadata->>'learned_destination_account_id' ~ '^[0-9]+$' THEN (l.metadata->>'learned_destination_account_id')::bigint END
        WHERE l.user_id = $1
          AND (
            $2::BOOLEAN IS NULL
            OR (l.status NOT IN ('suppressed', 'disabled')) = $2
          )
        ORDER BY l.updated_at DESC, l.id DESC
        LIMIT $3 OFFSET $4
        "#,
    )
    .bind(user_id)
    .bind(enabled_only)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            let id: i64 = row.try_get("id")?;
            let recommendation_type: String = row.try_get("recommendation_type")?;
            let recommendation_key: String = row.try_get("recommendation_key")?;
            let status: String = row.try_get("status")?;
            let accepted_count: i32 = row.try_get("accepted_count")?;
            let auto_applied_count: i32 = row.try_get("auto_applied_count")?;
            let last_feedback_at: Option<DateTime<Utc>> = row.try_get("last_feedback_at")?;
            let metadata: Value = row.try_get("metadata")?;
            let created_at: DateTime<Utc> = row.try_get("created_at")?;
            let updated_at: DateTime<Utc> = row.try_get("updated_at")?;
            let version: i64 = row.try_get("version")?;
            let learned_category_name: Option<String> = row.try_get("learned_category_name")?;
            let learned_source_account_name: Option<String> =
                row.try_get("learned_source_account_name")?;
            let learned_destination_account_name: Option<String> =
                row.try_get("learned_destination_account_name")?;
            let match_features_json = metadata
                .get("match_features")
                .map(Value::to_string)
                .unwrap_or_else(|| "{}".to_string());

            Ok(json!({
                "id": id,
                "match_type": metadata
                    .get("match_type")
                    .and_then(Value::as_str)
                    .unwrap_or(recommendation_type.as_str()),
                "match_value": metadata
                    .get("match_value")
                    .and_then(Value::as_str)
                    .unwrap_or(recommendation_key.as_str()),
                "learned_type": metadata
                    .get("learned_type")
                    .and_then(Value::as_str)
                    .unwrap_or(recommendation_type.as_str()),
                "learned_category_id": metadata
                    .get("learned_category_id")
                    .cloned()
                    .unwrap_or(Value::Null),
                "learned_source_account_id": metadata
                    .get("learned_source_account_id")
                    .cloned()
                    .unwrap_or(Value::Null),
                "learned_destination_account_id": metadata
                    .get("learned_destination_account_id")
                    .cloned()
                    .unwrap_or(Value::Null),
                "learned_category_name": learned_category_name.unwrap_or_default(),
                "learned_source_account_name": learned_source_account_name.unwrap_or_default(),
                "learned_destination_account_name": learned_destination_account_name.unwrap_or_default(),
                "enabled": status != "suppressed" && status != "disabled",
                "applied_count": i64::from(accepted_count) + i64::from(auto_applied_count),
                "last_applied_at": last_feedback_at.map(|value| value.to_rfc3339()),
                "match_features_json": match_features_json,
                "created_at": created_at.to_rfc3339(),
                "updated_at": updated_at.to_rfc3339(),
                "version": version,
            }))
        })
        .collect()
}

/// 删除当前用户的 PostgreSQL lifecycle 学习规则；不存在或跨用户统一返回 false。
pub async fn delete_postgres_learning_rule(
    pool: &PostgresPool,
    user_id: i64,
    rule_id: i64,
) -> DbResult<bool> {
    let mut transaction = pool.begin().await?;
    crate::import_staging::lock_trusted_learning_on_tx(&mut transaction,user_id).await?;
    let deleted = sqlx::query_scalar::<_, String>(
        r#"
        DELETE FROM import_learning_lifecycle
        WHERE id = $1 AND user_id = $2
        RETURNING recommendation_key
        "#,
    )
    .bind(rule_id)
    .bind(user_id)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some(key) = deleted.as_ref() {
        invalidate_learning_rule_samples(&mut transaction,user_id,key).await?;
        sqlx::query("INSERT INTO import_learning_suppressions(user_id,recommendation_key,suppression_reason,metadata) VALUES($1,$2,'rule_deleted','{\"actor\":\"user\"}'::jsonb) ON CONFLICT(user_id,recommendation_key) DO UPDATE SET suppression_reason=excluded.suppression_reason,updated_at=now(),version=import_learning_suppressions.version+1")
            .bind(user_id).bind(key).execute(&mut *transaction).await?;
    }
    transaction.commit().await?;
    Ok(deleted.is_some())
}

fn normalized_learning_features(features: &Value) -> std::collections::BTreeMap<String, String> {
    features.as_object().into_iter().flatten().filter_map(|(key, value)| {
        let text = bill_analyser_core::normalize_import_learning_text(Some(value));
        (value.is_string() && !text.is_empty()).then(|| (key.clone(), text))
    }).collect()
}

// Compare the effective inputs, not serialized feature order, display aliases, or cached hashes.
fn learning_rule_semantics(
    metadata: &Map<String, Value>,
    recommendation_key: &str,
    recommendation_type: &str,
) -> Value {
    let features = metadata.get("match_features").map(normalized_learning_features)
        .filter(|features| !features.is_empty())
        .or_else(|| bill_analyser_core::parse_composite_match_value(metadata.get("match_value")));
    let condition = match features {
        Some(features) => json!(features),
        None => json!(metadata.get("match_value").and_then(Value::as_str).unwrap_or(recommendation_key).trim()),
    };
    let parser = metadata.get("parser_id").or_else(|| condition.get("parser_id"));
    let target = metadata.get("learned_type").and_then(Value::as_str).unwrap_or(recommendation_type);
    let kind = bill_analyser_core::TransactionType::from_backend_name(target)
        .map(|kind| kind.backend_name()).unwrap_or(target.trim());
    json!([condition, bill_analyser_core::normalize_import_learning_text(parser),
        kind, bill_analyser_core::normalize_import_learning_suggestion_id(metadata.get("learned_category_id"))])
}

/// 以当前用户为边界更新学习 lifecycle，并返回学习中心使用的当前投影。
pub async fn update_postgres_learning_rule(
    pool: &PostgresPool,
    user_id: i64,
    rule_id: i64,
    update: &PostgresLearningRuleUpdate,
) -> DbResult<Option<Value>> {
    let mut transaction = pool.begin().await?;
    crate::import_staging::lock_trusted_learning_on_tx(&mut transaction,user_id).await?;
    let existing = sqlx::query(
        r#"
        SELECT recommendation_type, recommendation_key, status,
               auto_apply_enabled, metadata
        FROM import_learning_lifecycle
        WHERE id = $1 AND user_id = $2
        FOR UPDATE
        "#,
    )
    .bind(rule_id)
    .bind(user_id)
    .fetch_optional(&mut *transaction)
    .await?;
    let Some(existing) = existing else {
        return Ok(None);
    };

    if let Some(Some(category_id)) = update.learned_category_id {
        let category_exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM categories WHERE id = $1 AND user_id = $2 AND is_active = true)",
        )
        .bind(category_id)
        .bind(user_id)
        .fetch_one(&mut *transaction)
        .await?;
        if !category_exists {
            return Err(DbError::InvalidOperation(
                "invalid_learned_category_id".to_string(),
            ));
        }
    }

    let recommendation_key: String = existing.try_get("recommendation_key")?;
    let mut recommendation_type: String = existing.try_get("recommendation_type")?;
    let mut status: String = existing.try_get("status")?;
    let mut auto_apply_enabled: bool = existing.try_get("auto_apply_enabled")?;
    let existing_metadata: Value = existing.try_get("metadata")?;
    let mut metadata = existing_metadata.as_object().cloned().unwrap_or_default();
    let before = learning_rule_semantics(&metadata, &recommendation_key, &recommendation_type);

    if let Some(match_value) = update.match_value.as_ref() {
        if metadata.get("match_type").and_then(Value::as_str) == Some("composite")
            && update.match_features.is_none()
        {
            return Err(DbError::InvalidOperation("invalid_match_value".to_string()));
        }
        metadata.insert(
            "match_value".to_string(),
            Value::String(match_value.clone()),
        );
        metadata.remove("parser_id");
        metadata.remove("composite_hash");
        if let Some(match_features) = update.match_features.as_ref() {
            metadata.insert("match_features".to_string(), match_features.clone());
            let features = normalized_learning_features(match_features);
            let hash = bill_analyser_core::composite_hash_from_features(&features);
            if !hash.is_empty() {
                metadata.insert("composite_hash".into(), Value::String(hash));
            }
            if let Some(parser) = features.get("parser_id") {
                metadata.insert("parser_id".into(), Value::String(parser.clone()));
            }
        } else {
            metadata.remove("match_features");
        }
    }
    if let Some(learned_type) = update.learned_type.as_ref() {
        recommendation_type.clone_from(learned_type);
        metadata.insert(
            "learned_type".to_string(),
            Value::String(learned_type.clone()),
        );
    }
    if let Some(category_id) = update.learned_category_id {
        metadata.insert(
            "learned_category_id".to_string(),
            category_id.map_or(Value::Null, |value| json!(value)),
        );
    }
    let changed = before != learning_rule_semantics(&metadata, &recommendation_key, &recommendation_type);
    if changed || (update.enabled == Some(false) && status != "disabled") {
        invalidate_learning_rule_samples(&mut transaction, user_id, &recommendation_key).await?;
    }
    if let Some(enabled) = update.enabled {
        if enabled {
            sqlx::query(
                "DELETE FROM import_learning_suppressions WHERE user_id = $1 AND recommendation_key = $2",
            )
            .bind(user_id)
            .bind(&recommendation_key)
            .execute(&mut *transaction)
            .await?;
            let evidence_managed =
                metadata.get("evidence_managed").and_then(Value::as_bool) == Some(true);
            if status == "disabled" {
                let restored_status = metadata
                    .remove("disabled_from_status")
                    .and_then(|value| value.as_str().map(str::to_string))
                    .filter(|value| value != "disabled" && value != "suppressed")
                    .unwrap_or_else(|| "yellow".to_string());
                let restored_auto_apply = metadata
                    .remove("disabled_from_auto_apply_enabled")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false);
                if evidence_managed {
                    let counts = sqlx::query(
                        r#"
                        SELECT COUNT(*) FILTER(WHERE source_payload->>'action'='accept')::int AS accepts,
                               COUNT(*) FILTER(WHERE source_payload->>'action'='reject')::int AS rejects
                        FROM import_learning_samples
                        WHERE user_id = $1
                          AND source_payload->>'recommendation_key' = $2
                          AND source_payload @> '{"actor":"user","evidence_state":"active"}'::jsonb
                        "#,
                    )
                    .bind(user_id)
                    .bind(&recommendation_key)
                    .fetch_one(&mut *transaction)
                    .await?;
                    let active_accepts: i32 = counts.try_get("accepts")?;
                    let active_rejects: i32 = counts.try_get("rejects")?;
                    if active_accepts >= 3 && active_rejects == 0 {
                        status = restored_status;
                        auto_apply_enabled = restored_auto_apply;
                    } else {
                        status = "yellow".to_string();
                        auto_apply_enabled = false;
                    }
                } else {
                    status = restored_status;
                    auto_apply_enabled = restored_auto_apply;
                }
            } else if status == "suppressed" {
                status = "yellow".to_string();
                auto_apply_enabled = false;
            }
        } else {
            if status != "disabled" {
                metadata.insert(
                    "disabled_from_status".to_string(),
                    Value::String(status.clone()),
                );
                metadata.insert(
                    "disabled_from_auto_apply_enabled".to_string(),
                    Value::Bool(auto_apply_enabled),
                );
            }
            status = "disabled".to_string();
            auto_apply_enabled = false;
            metadata.remove("user_promoted");
        }
    }
    if changed {
        if !matches!(status.as_str(), "disabled" | "suppressed") {
            status = "yellow".into();
        }
        auto_apply_enabled = false;
        metadata.remove("user_promoted");
        metadata.remove("existing_auto_apply_policy");
        metadata.remove("disabled_from_status");
        metadata.remove("disabled_from_auto_apply_enabled");
    }

    let row = sqlx::query(
        r#"
        UPDATE import_learning_lifecycle
        SET recommendation_type = $3,
            status = $4,
            auto_apply_enabled = $5,
            metadata = $6,
            accepted_count = CASE WHEN $7 THEN 0 ELSE accepted_count END,
            rejected_count = CASE WHEN $7 THEN 0 ELSE rejected_count END,
            auto_applied_count = CASE WHEN $7 THEN 0 ELSE auto_applied_count END,
            last_feedback_at = CASE WHEN $7 THEN NULL ELSE last_feedback_at END,
            suppressed_until = CASE WHEN $4 IN ('disabled', 'suppressed') THEN suppressed_until ELSE NULL END,
            updated_at = clock_timestamp(),
            version = version + 1
        WHERE id = $1 AND user_id = $2
        RETURNING id, created_at, updated_at, version, accepted_count, auto_applied_count
        "#,
    )
    .bind(rule_id)
    .bind(user_id)
    .bind(&recommendation_type)
    .bind(&status)
    .bind(auto_apply_enabled)
    .bind(Value::Object(metadata.clone()))
    .bind(changed)
    .fetch_one(&mut *transaction)
    .await?;
    transaction.commit().await?;

    let accepted_count: i32 = row.try_get("accepted_count")?;
    let auto_applied_count: i32 = row.try_get("auto_applied_count")?;
    let created_at: DateTime<Utc> = row.try_get("created_at")?;
    let updated_at: DateTime<Utc> = row.try_get("updated_at")?;
    let version: i64 = row.try_get("version")?;
    Ok(Some(json!({
        "id": rule_id,
        "match_type": metadata
            .get("match_type")
            .and_then(Value::as_str)
            .unwrap_or(recommendation_type.as_str()),
        "match_value": metadata
            .get("match_value")
            .and_then(Value::as_str)
            .unwrap_or(recommendation_key.as_str()),
        "learned_type": metadata
            .get("learned_type")
            .and_then(Value::as_str)
            .unwrap_or(recommendation_type.as_str()),
        "learned_category_id": metadata
            .get("learned_category_id")
            .cloned()
            .unwrap_or(Value::Null),
        "enabled": status != "suppressed" && status != "disabled",
        "applied_count": i64::from(accepted_count) + i64::from(auto_applied_count),
        "created_at": created_at.to_rfc3339(),
        "updated_at": updated_at.to_rfc3339(),
        "version": version,
    })))
}

async fn invalidate_learning_rule_samples(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,user_id:i64,key:&str) -> DbResult<()> {
    let ids: Vec<i64> = sqlx::query_scalar("UPDATE import_learning_samples SET source_payload=source_payload || '{\"evidence_state\":\"invalidated\"}'::jsonb,updated_at=now(),version=version+1 WHERE user_id=$1 AND source_payload->>'recommendation_key'=$2 AND source_payload->>'evidence_state'='active' RETURNING id")
        .bind(user_id).bind(key).fetch_all(&mut **tx).await?;
    crate::import_staging::enqueue_learning_sample_reconcile_on_tx(tx,user_id,&ids).await?;
    sqlx::query("UPDATE llm_memory_events SET metadata=metadata || '{\"evidence_state\":\"invalidated\"}'::jsonb WHERE user_id=$1 AND metadata->>'source_key' IN (SELECT sample_key FROM import_learning_samples WHERE user_id=$1 AND source_payload->>'recommendation_key'=$2)")
        .bind(user_id).bind(key).execute(&mut **tx).await?;
    Ok(())
}
