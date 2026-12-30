/// 统计当前用户 PostgreSQL 学习中心建议数量（与 import_learning_suggestions 表一致）。
pub async fn count_postgres_learning_suggestions(
    pool: &PostgresPool,
    user_id: i64,
    status: Option<&str>,
) -> DbResult<i64> {
    sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM import_learning_suggestions
        WHERE user_id = $1
          AND session_id IS NULL
          AND ($2::TEXT IS NULL OR COALESCE(explanation->>'status', 'pending') = $2)
        "#,
    )
    .bind(user_id)
    .bind(status)
    .fetch_one(pool)
    .await
    .map_err(Into::into)
}

/// 分页读取当前用户 PostgreSQL 学习中心建议，返回前端学习中心约定的 snake_case DTO。
pub async fn list_postgres_learning_suggestions(
    pool: &PostgresPool,
    user_id: i64,
    status: Option<&str>,
    limit: usize,
    offset: usize,
) -> DbResult<Vec<Value>> {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let offset = i64::try_from(offset).unwrap_or(i64::MAX);
    let rows = sqlx::query(
        r#"
        SELECT id, recommendation_key, suggested_type, suggested_category_id,
               suggested_expense_account_id, suggested_income_account_id,
               explanation, created_at, updated_at
        FROM import_learning_suggestions
        WHERE user_id = $1
          AND session_id IS NULL
          AND ($2::TEXT IS NULL OR COALESCE(explanation->>'status', 'pending') = $2)
        ORDER BY updated_at DESC, id DESC
        LIMIT $3 OFFSET $4
        "#,
    )
    .bind(user_id)
    .bind(status)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            let id: i64 = row.try_get("id")?;
            let recommendation_key: String = row.try_get("recommendation_key")?;
            let suggested_type: Option<String> = row.try_get("suggested_type")?;
            let suggested_category_id: Option<i64> = row.try_get("suggested_category_id")?;
            let suggested_source_account_id: Option<i64> =
                row.try_get("suggested_expense_account_id")?;
            let suggested_destination_account_id: Option<i64> =
                row.try_get("suggested_income_account_id")?;
            let explanation: Value = row.try_get("explanation")?;
            let created_at: DateTime<Utc> = row.try_get("created_at")?;
            let updated_at: DateTime<Utc> = row.try_get("updated_at")?;
            let match_features_json = explanation
                .get("match_features")
                .map(Value::to_string)
                .unwrap_or_else(|| "{}".to_string());
            Ok(json!({
                "id": id,
                "match_type": explanation.get("match_type").and_then(Value::as_str).unwrap_or("composite"),
                "match_value": explanation.get("match_value").and_then(Value::as_str).unwrap_or(recommendation_key.as_str()),
                "match_features_json": match_features_json,
                "suggested_type": suggested_type.unwrap_or_default(),
                "suggested_category_id": suggested_category_id,
                "suggested_source_account_id": suggested_source_account_id,
                "suggested_destination_account_id": suggested_destination_account_id,
                "sample_count": explanation.get("sample_count").and_then(Value::as_i64).unwrap_or(1),
                "status": explanation.get("status").and_then(Value::as_str).unwrap_or("pending"),
                "summary": explanation.get("summary").and_then(Value::as_str).unwrap_or(""),
                "created_at": created_at.to_rfc3339(),
                "updated_at": updated_at.to_rfc3339(),
            }))
        })
        .collect()
}

/// 从当前用户活跃纠偏样本挖掘学习建议并写入 import_learning_suggestions。
pub async fn mine_postgres_learning_suggestions(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<Value> {
    let mut tx = pool.begin().await?;
    crate::import_staging::lock_trusted_learning_on_tx(&mut tx, user_id).await?;
    let sample_rows = sqlx::query(
        r#"
        SELECT s.normalized_features, s.target_payload, s.source_payload,
               l.status AS lifecycle_status, l.auto_apply_enabled
        FROM import_learning_samples s
        LEFT JOIN import_learning_lifecycle l
          ON l.user_id = s.user_id
         AND l.recommendation_key = s.source_payload->>'recommendation_key'
        WHERE s.user_id = $1
          AND s.source_payload @> '{"actor":"user","action":"accept","evidence_state":"active"}'::jsonb
          AND s.source_payload->>'producer' IN ('preview_review','learning_review','manual_edit')
        ORDER BY s.updated_at DESC, s.id DESC
        LIMIT 1000
        "#,
    )
    .bind(user_id)
    .fetch_all(&mut *tx)
    .await?;

    struct MinedGroup {
        recommendation_key: String,
        match_value: String,
        match_features: Value,
        suggested_type: String,
        category_id: Option<i64>,
        source_account_id: Option<i64>,
        destination_account_id: Option<i64>,
        sample_count: i64,
    }

    let mut groups: std::collections::BTreeMap<String, MinedGroup> = std::collections::BTreeMap::new();
    let mut skipped_existing: i64 = 0;
    for row in sample_rows {
        let lifecycle_status: Option<String> = row.try_get("lifecycle_status")?;
        let auto_apply_enabled: Option<bool> = row.try_get("auto_apply_enabled")?;
        if matches!(lifecycle_status.as_deref(), Some("disabled" | "suppressed"))
            || auto_apply_enabled == Some(true)
        {
            skipped_existing += 1;
            continue;
        }
        let features: Value = row.try_get("normalized_features")?;
        let target: Value = row.try_get("target_payload")?;
        let source: Value = row.try_get("source_payload")?;
        let Some(feature_obj) = features.as_object() else {
            continue;
        };
        let feature_map: std::collections::BTreeMap<String, String> = feature_obj
            .iter()
            .filter_map(|(k, v)| {
                let text = v.as_str()?.trim().to_lowercase();
                (!text.is_empty()).then(|| (k.clone(), text))
            })
            .collect();
        if feature_map.len() < 2 {
            continue;
        }
        let match_value = bill_analyser_core::composite_hash_from_features(&feature_map);
        if match_value.is_empty() {
            continue;
        }
        let category_id = target.get("category_id").and_then(Value::as_i64);
        let source_account_id = target.get("source_account_id").and_then(Value::as_i64);
        let destination_account_id = target.get("destination_account_id").and_then(Value::as_i64);
        if category_id.is_none() && source_account_id.is_none() && destination_account_id.is_none() {
            continue;
        }
        let suggested_type = target
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("支出")
            .to_string();
        let recommendation_key = source
            .get("recommendation_key")
            .and_then(Value::as_str)
            .filter(|v| !v.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("mined:{user_id}:{match_value}:{suggested_type}"));
        let group_key = format!(
            "{recommendation_key}|{match_value}|{suggested_type}|{:?}|{:?}|{:?}",
            category_id, source_account_id, destination_account_id
        );
        groups
            .entry(group_key)
            .and_modify(|group| group.sample_count += 1)
            .or_insert_with(|| MinedGroup {
                recommendation_key,
                match_value,
                match_features: json!(feature_map),
                suggested_type,
                category_id,
                source_account_id,
                destination_account_id,
                sample_count: 1,
            });
    }

    // Deduplicate groups that share one recommendation_key by picking the strongest target.
    let mut dedup_by_key: std::collections::BTreeMap<String, MinedGroup> =
        std::collections::BTreeMap::new();
    for group in groups.into_values() {
        let replace = dedup_by_key
            .get(&group.recommendation_key)
            .is_none_or(|cur| group.sample_count > cur.sample_count);
        if replace {
            dedup_by_key.insert(group.recommendation_key.clone(), group);
        }
    }
    let mut created: i64 = 0;
    let mut updated: i64 = 0;
    let mined = dedup_by_key.len() as i64;
    for group in dedup_by_key.into_values() {
        let suppressed: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM import_learning_suppressions WHERE user_id=$1 AND recommendation_key=$2 AND (suppressed_until IS NULL OR suppressed_until > now()))",
        )
        .bind(user_id)
        .bind(&group.recommendation_key)
        .fetch_one(&mut *tx)
        .await?;
        if suppressed {
            skipped_existing += 1;
            continue;
        }
        let score = (0.70_f64 + 0.08 * (group.sample_count.saturating_sub(1) as f64)).min(0.98);
        let summary = group
            .match_features
            .get("counterparty")
            .and_then(Value::as_str)
            .or_else(|| group.match_features.get("description").and_then(Value::as_str))
            .unwrap_or(&group.match_value)
            .to_string();
        let explanation = json!({
            "status": "pending",
            "match_type": "composite",
            "match_value": group.match_value,
            "match_features": group.match_features,
            "sample_count": group.sample_count,
            "summary": summary,
        });
        let existing = sqlx::query(
            r#"
            SELECT id, COALESCE(explanation->>'status', 'pending') AS status
            FROM import_learning_suggestions
            WHERE user_id = $1 AND session_id IS NULL AND recommendation_key = $2
            ORDER BY id DESC
            LIMIT 1
            "#,
        )
        .bind(user_id)
        .bind(&group.recommendation_key)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(existing_row) = existing {
            let existing_id: i64 = existing_row.try_get("id")?;
            let existing_status: String = existing_row.try_get("status")?;
            if existing_status == "pending" {
                sqlx::query(
                    r#"
                    UPDATE import_learning_suggestions
                    SET score = $3::double precision::numeric(8, 6),
                        suggested_type = $4,
                        suggested_category_id = $5,
                        suggested_expense_account_id = $6,
                        suggested_income_account_id = $7,
                        explanation = $8,
                        updated_at = now(),
                        version = version + 1
                    WHERE id = $1 AND user_id = $2
                    "#,
                )
                .bind(existing_id)
                .bind(user_id)
                .bind(score)
                .bind(&group.suggested_type)
                .bind(group.category_id)
                .bind(group.source_account_id)
                .bind(group.destination_account_id)
                .bind(&explanation)
                .execute(&mut *tx)
                .await?;
                updated += 1;
            } else {
                skipped_existing += 1;
            }
        } else {
            sqlx::query(
                r#"
                INSERT INTO import_learning_suggestions (
                    user_id, recommendation_key, score, signal_state,
                    suggested_type, suggested_category_id,
                    suggested_expense_account_id, suggested_income_account_id, explanation
                )
                VALUES ($1, $2, $3::double precision::numeric(8, 6), 'yellow', $4, $5, $6, $7, $8)
                "#,
            )
            .bind(user_id)
            .bind(&group.recommendation_key)
            .bind(score)
            .bind(&group.suggested_type)
            .bind(group.category_id)
            .bind(group.source_account_id)
            .bind(group.destination_account_id)
            .bind(&explanation)
            .execute(&mut *tx)
            .await?;
            created += 1;
        }
    }
    tx.commit().await?;
    Ok(json!({
        "mined": mined,
        "created": created,
        "updated": updated,
        "skippedExisting": skipped_existing,
        "skipped_existing": skipped_existing,
        "skipped": skipped_existing,
        "samples": mined,
    }))
}

/// 接受学习中心建议：标记建议已接受、提升对应规则并触发向量同步。
pub async fn accept_postgres_learning_suggestion(
    pool: &PostgresPool,
    user_id: i64,
    suggestion_id: i64,
) -> DbResult<Option<Value>> {
    let mut tx = pool.begin().await?;
    crate::import_staging::lock_trusted_learning_on_tx(&mut tx, user_id).await?;
    let Some(row) = sqlx::query(
        r#"
        SELECT id, recommendation_key, suggested_type, suggested_category_id,
               suggested_expense_account_id, suggested_income_account_id, explanation
        FROM import_learning_suggestions
        WHERE id = $1 AND user_id = $2 AND session_id IS NULL
          AND COALESCE(explanation->>'status', 'pending') = 'pending'
        FOR UPDATE
        "#,
    )
    .bind(suggestion_id)
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await? else {
        return Ok(None);
    };
    let recommendation_key: String = row.try_get("recommendation_key")?;
    let suggested_type: String = row
        .try_get::<Option<String>, _>("suggested_type")?
        .unwrap_or_else(|| "支出".to_string());
    let suggested_category_id: Option<i64> = row.try_get("suggested_category_id")?;
    let suggested_source_account_id: Option<i64> = row.try_get("suggested_expense_account_id")?;
    let suggested_destination_account_id: Option<i64> =
        row.try_get("suggested_income_account_id")?;
    let explanation: Value = row.try_get("explanation")?;
    let match_features = explanation
        .get("match_features")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let match_value = explanation
        .get("match_value")
        .and_then(Value::as_str)
        .unwrap_or(&recommendation_key)
        .to_string();
    let parser_id = match_features
        .get("parser_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let metadata = json!({
        "user_promoted": true,
        "match_type": explanation.get("match_type").and_then(Value::as_str).unwrap_or("composite"),
        "match_value": match_value,
        "composite_hash": match_value,
        "match_features": match_features,
        "parser_id": parser_id,
        "learned_type": suggested_type,
        "learned_category_id": suggested_category_id,
        "learned_source_account_id": suggested_source_account_id,
        "learned_destination_account_id": suggested_destination_account_id,
    });
    let rule_id: i64 = sqlx::query_scalar(
        r#"
        INSERT INTO import_learning_lifecycle (
            user_id, recommendation_key, recommendation_type, status,
            accepted_count, auto_apply_enabled, metadata, last_feedback_at
        )
        VALUES ($1, $2, $3, 'green', 3, true, $4, now())
        ON CONFLICT (user_id, recommendation_key) DO UPDATE SET
            recommendation_type = excluded.recommendation_type,
            status = 'green',
            auto_apply_enabled = true,
            suppressed_until = NULL,
            accepted_count = GREATEST(import_learning_lifecycle.accepted_count, 3),
            metadata = import_learning_lifecycle.metadata || excluded.metadata,
            last_feedback_at = now(),
            updated_at = now(),
            version = import_learning_lifecycle.version + 1
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(&recommendation_key)
    .bind(&suggested_type)
    .bind(&metadata)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM import_learning_suppressions WHERE user_id = $1 AND recommendation_key = $2",
    )
    .bind(user_id)
    .bind(&recommendation_key)
    .execute(&mut *tx)
    .await?;
    let sample_ids: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM import_learning_samples WHERE user_id = $1 AND source_payload->>'recommendation_key' = $2 AND source_payload->>'evidence_state' = 'active'",
    )
    .bind(user_id)
    .bind(&recommendation_key)
    .fetch_all(&mut *tx)
    .await?;
    if !sample_ids.is_empty() {
        crate::import_staging::enqueue_learning_sample_reconcile_on_tx(&mut tx, user_id, &sample_ids).await?;
    }
    sqlx::query(
        r#"
        UPDATE import_learning_suggestions
        SET signal_state = 'green',
            explanation = explanation || jsonb_build_object('status', 'accepted', 'promoted_rule_id', $3),
            updated_at = now(),
            version = version + 1
        WHERE id = $1 AND user_id = $2
        "#,
    )
    .bind(suggestion_id)
    .bind(user_id)
    .bind(rule_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(json!({
        "id": suggestion_id,
        "ruleId": rule_id,
        "rule_id": rule_id,
        "status": "accepted",
    })))
}

/// 拒绝学习中心建议：标记建议已拒绝并写入抑制记录。
pub async fn reject_postgres_learning_suggestion(
    pool: &PostgresPool,
    user_id: i64,
    suggestion_id: i64,
) -> DbResult<bool> {
    let mut tx = pool.begin().await?;
    crate::import_staging::lock_trusted_learning_on_tx(&mut tx, user_id).await?;
    let Some(recommendation_key) = sqlx::query_scalar::<_, String>(
        r#"
        SELECT recommendation_key
        FROM import_learning_suggestions
        WHERE id = $1 AND user_id = $2 AND session_id IS NULL
          AND COALESCE(explanation->>'status', 'pending') = 'pending'
        FOR UPDATE
        "#,
    )
    .bind(suggestion_id)
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await? else {
        return Ok(false);
    };
    sqlx::query(
        r#"
        UPDATE import_learning_suggestions
        SET signal_state = 'suppressed',
            explanation = explanation || '{"status":"rejected"}'::jsonb,
            updated_at = now(),
            version = version + 1
        WHERE id = $1 AND user_id = $2
        "#,
    )
    .bind(suggestion_id)
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        r#"
        INSERT INTO import_learning_suppressions (user_id, recommendation_key, suppression_reason)
        VALUES ($1, $2, 'suggestion_rejected')
        ON CONFLICT (user_id, recommendation_key) DO UPDATE SET
            suppression_reason = 'suggestion_rejected',
            suppressed_until = NULL,
            updated_at = now(),
            version = import_learning_suppressions.version + 1
        "#,
    )
    .bind(user_id)
    .bind(&recommendation_key)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        r#"
        UPDATE import_learning_lifecycle
        SET status = 'suppressed',
            auto_apply_enabled = false,
            metadata = metadata - 'user_promoted',
            updated_at = now(),
            version = version + 1
        WHERE user_id = $1 AND recommendation_key = $2
        "#,
    )
    .bind(user_id)
    .bind(&recommendation_key)
    .execute(&mut *tx)
    .await?;
    invalidate_learning_rule_samples(&mut tx, user_id, &recommendation_key).await?;
    tx.commit().await?;
    Ok(true)
}
