/// 中文说明：按用户、分类和启用状态读取分类识别规则，并过滤无可展示表达式的旧记录。
pub async fn list_postgres_category_rules(
    pool: &PostgresPool,
    user_id: i64,
    category_id: Option<i64>,
    enabled_only: bool,
) -> DbResult<Vec<CategoryRuleRecord>> {
    let mut builder = QueryBuilder::<Postgres>::new(category_rule_select_sql());
    builder.push(" WHERE cr.user_id = ");
    builder.push_bind(user_id);
    builder.push(" AND c.user_id = ");
    builder.push_bind(user_id);
    if let Some(category_id) = category_id {
        builder.push(" AND cr.category_id = ");
        builder.push_bind(category_id);
    }
    if enabled_only {
        builder.push(" AND cr.enabled = true");
    }
    builder.push(" ORDER BY cr.priority ASC, cr.id ASC");

    let rows = builder.build().fetch_all(pool).await?;
    rows.into_iter()
        .map(category_rule_from_postgres_row)
        .filter(category_rule_result_has_displayable_expression)
        .collect()
}
/// Stage 2 candidates use the stored execution projection, not legacy display text.
pub async fn load_postgres_category_rule_candidates(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<Vec<bill_analyser_core::category_rules::CategoryRuleCandidate>> {
    use bill_analyser_core::category_rules::{CategoryRuleCandidate, CategoryRuleCandidateDraft};
    let mut query = QueryBuilder::<Postgres>::new(category_rule_select_sql());
    query.push(" WHERE c.user_id = cr.user_id AND c.is_active AND cr.enabled AND cr.user_id = ");
    query.push_bind(user_id);
    query.push(" ORDER BY cr.priority, cr.id");
    let rows = query.build().fetch_all(pool).await?;
    let mut candidates = Vec::with_capacity(rows.len());
    for row in rows {
        let expression = crate::stored_rule_expression::stage2_category_expression(
            &row.try_get("rule_expression")?,
        );
        let path = row.try_get::<Option<String>, _>("path")?;
        let (main_category, sub_category) =
            category_names_from_postgres_path(path.as_deref(), row.try_get("category_name")?);
        let category_type = row
            .try_get::<Option<&str>, _>("category_type")?
            .unwrap_or_default();
        if let Some(candidate) = CategoryRuleCandidate::compile(CategoryRuleCandidateDraft {
            id: row.try_get("id")?,
            category_id: row.try_get("category_id")?,
            category_type: bill_analyser_core::TransactionType::from_backend_name(category_type)
                .map_or(3, |kind| kind.code()),
            main_category,
            sub_category,
            priority: row.try_get("priority")?,
            rule_expression: expression.text,
            regex_enabled: expression.regex_enabled,
        }) {
            candidates.push(candidate);
        }
    }
    Ok(candidates)
}


/// 中文说明：按规则 ID 与用户边界读取分类识别规则，并联表确认目标分类仍属于当前用户。
pub async fn get_postgres_category_rule(
    pool: &PostgresPool,
    rule_id: i64,
    user_id: i64,
) -> DbResult<Option<CategoryRuleRecord>> {
    read_postgres_category_rule(pool, rule_id, user_id).await
}

async fn read_postgres_category_rule<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    rule_id: i64,
    user_id: i64,
) -> DbResult<Option<CategoryRuleRecord>> {
    let mut builder = QueryBuilder::<Postgres>::new(category_rule_select_sql());
    builder.push(" WHERE cr.id = ");
    builder.push_bind(rule_id);
    builder.push(" AND cr.user_id = ");
    builder.push_bind(user_id);
    builder.push(" AND c.user_id = ");
    builder.push_bind(user_id);
    let row = builder.build().fetch_optional(executor).await?;
    row.map(category_rule_from_postgres_row).transpose()
}

/// 中文说明：创建分类识别规则，写入前校验目标分类归属并规范化表达式 JSON。
pub async fn create_postgres_category_rule(
    pool: &PostgresPool,
    payload: &Value,
    user_id: i64,
) -> DbResult<Option<i64>> {
    let object = payload.as_object().ok_or_else(|| {
        DbError::InvalidOperation("category rule payload must be an object".to_string())
    })?;
    let category_id = object
        .get("category_id")
        .and_then(|value| int_value(Some(value)))
        .ok_or_else(|| DbError::InvalidOperation("category_id is required".to_string()))?;
    if !postgres_category_belongs_to_user(pool, category_id, user_id).await? {
        return Ok(None);
    }
    let rule_expression = required_postgres_rule_expression(object.get("rule_expression"))?;
    let regex_enabled = object
        .get("regex_enabled")
        .map(payload_bool_value)
        .transpose()?
        .unwrap_or(false);
    validate_authored_rule_expression(&rule_expression, regex_enabled, None)?;
    let enabled = object
        .get("enabled")
        .map(payload_bool_value)
        .transpose()?
        .unwrap_or(true);
    let name = object
        .get("name")
        .map(payload_scalar_text)
        .transpose()?
        .unwrap_or_default();
    let priority = object
        .get("priority")
        .and_then(|value| int_value(Some(value)))
        .unwrap_or(100);

    let row = sqlx::query(
        r#"
        INSERT INTO category_rules (
            user_id, category_id, name, transaction_type_scope, field_scope,
            rule_expression, priority, enabled
        )
        VALUES ($1, $2, $3, 'all', $4, $5, $6, $7)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(category_id)
    .bind(name)
    .bind(json_array(DEFAULT_FIELD_SCOPES))
    .bind(encode_rule_expression(&rule_expression, regex_enabled))
    .bind(i64_to_i32(priority))
    .bind(enabled)
    .fetch_one(pool)
    .await?;
    Ok(Some(row.try_get("id")?))
}

/// 分类规则更新结果；成功时返回此事务读取的权威记录。
#[derive(Debug)]
pub enum CategoryRuleUpdateOutcome {
    Updated(CategoryRuleRecord),
    NotFoundOrNoChange,
    VersionConflict {
        expected_version: i64,
        current_version: i64,
    },
}

/// 中文说明：在同一事务中锁定、校验版本、更新并读回分类识别规则。
pub async fn update_postgres_category_rule(
    pool: &PostgresPool,
    rule_id: i64,
    payload: &Value,
    user_id: i64,
    expected_version: Option<i64>,
) -> DbResult<CategoryRuleUpdateOutcome> {
    let object = payload.as_object().ok_or_else(|| {
        DbError::InvalidOperation("category rule update payload must be an object".to_string())
    })?;
    let mut transaction = pool.begin().await?;
    // 直接锁规则行，等待并发改分类后仍能读取该规则的当前版本。
    let existing = sqlx::query(
        r#"
        SELECT category_id, name, rule_expression, priority, enabled, version
        FROM category_rules
        WHERE id = $1 AND user_id = $2
        FOR UPDATE
        "#,
    )
    .bind(rule_id)
    .bind(user_id)
    .fetch_optional(&mut *transaction)
    .await?;
    let Some(existing) = existing else {
        return Ok(CategoryRuleUpdateOutcome::NotFoundOrNoChange);
    };
    let mut category_id = existing.try_get::<Option<i64>, _>("category_id")?;
    if let Some(expected_version) = expected_version {
        // 分类删除的外键会清空 category_id，但不会递增规则版本。
        if category_id.is_none() {
            return Ok(CategoryRuleUpdateOutcome::NotFoundOrNoChange);
        }
        let current_version = existing.try_get("version")?;
        if expected_version != current_version {
            return Ok(CategoryRuleUpdateOutcome::VersionConflict {
                expected_version,
                current_version,
            });
        }
    }

    let mut name: String = existing.try_get("name")?;
    let mut rule_expression_json_value: Value = existing.try_get("rule_expression")?;
    let previous_expression = rule_expression_string(&rule_expression_json_value);
    let previous_mode =
        crate::stored_rule_expression::stage2_category_expression(&rule_expression_json_value)
            .regex_enabled;
    let mut next_expression = None;
    let mut next_mode = None;
    let mut priority = i64::from(existing.try_get::<i32, _>("priority")?);
    let mut enabled: bool = existing.try_get("enabled")?;
    let mut changed = false;

    for (key, value) in object {
        match key.as_str() {
            "category_id" => {
                let next_category_id = required_postgres_i64(value, "category_id")?;
                if !postgres_category_belongs_to_user(&mut *transaction, next_category_id, user_id)
                    .await?
                {
                    return Ok(CategoryRuleUpdateOutcome::NotFoundOrNoChange);
                }
                category_id = Some(next_category_id);
                changed = true;
            }
            "name" => {
                name = payload_scalar_text(value)?;
                changed = true;
            }
            "priority" => {
                priority = required_postgres_i64(value, "priority")?;
                changed = true;
            }
            "rule_expression" => {
                next_expression = Some(required_postgres_rule_expression(Some(value))?);
                changed = true;
            }
            "regex_enabled" => {
                next_mode = Some(payload_bool_value(value)?);
                changed = true;
            }
            "enabled" => {
                enabled = payload_bool_value(value)?;
                changed = true;
            }
            _ => {}
        }
    }
    if !changed {
        return Ok(CategoryRuleUpdateOutcome::NotFoundOrNoChange);
    }
    let next_expression = next_expression.filter(|text| *text != previous_expression);
    let validate = next_expression.is_some() || next_mode.is_some_and(|mode| mode != previous_mode);
    if validate || (expected_version.is_some() && next_mode.is_some()) {
        if expected_version.is_some() {
            patch_guarded_category_rule_expression(
                &mut rule_expression_json_value,
                next_expression,
                next_mode,
            );
        } else {
            rule_expression_json_value = encode_rule_expression(
                next_expression.as_deref().unwrap_or(&previous_expression),
                next_mode.unwrap_or(previous_mode),
            );
        }
        if validate {
            // Opaque legacy operators may have display text but no Stage 2 text.
            let effective = crate::stored_rule_expression::stage2_category_expression(
                &rule_expression_json_value,
            );
            let text = if effective.text.is_empty() {
                &previous_expression
            } else {
                &effective.text
            };
            validate_authored_rule_expression(text, effective.regex_enabled, None)?;
        }
    }

    sqlx::query(
        r#"
        UPDATE category_rules
        SET category_id = $1,
            name = $2,
            rule_expression = $3,
            priority = $4,
            enabled = $5,
            updated_at = now(),
            version = version + 1
        WHERE id = $6 AND user_id = $7
        "#,
    )
    .bind(category_id)
    .bind(name)
    .bind(rule_expression_json_value)
    .bind(i64_to_i32(priority))
    .bind(enabled)
    .bind(rule_id)
    .bind(user_id)
    .execute(&mut *transaction)
    .await?;
    let Some(updated) = read_postgres_category_rule(&mut *transaction, rule_id, user_id).await?
    else {
        // 规则必须仍可读；否则不提交这次写入。
        return Ok(CategoryRuleUpdateOutcome::NotFoundOrNoChange);
    };
    transaction.commit().await?;
    Ok(CategoryRuleUpdateOutcome::Updated(updated))
}

fn patch_guarded_category_rule_expression(
    stored: &mut Value,
    expression: Option<String>,
    regex_enabled: Option<bool>,
) {
    if let Value::Object(object) = stored {
        // 仅写两个读取端优先查找的键，不展开旧 operator 或覆写其余数据。
        if let Some(expression) = expression {
            object.insert("expression".to_string(), Value::String(expression));
        }
        if let Some(regex_enabled) = regex_enabled {
            object.insert("regex_enabled".to_string(), Value::Bool(regex_enabled));
        }
    } else {
        let expression = expression.unwrap_or_else(|| rule_expression_string(stored));
        *stored = match regex_enabled {
            Some(regex_enabled) => encode_rule_expression(&expression, regex_enabled),
            None => Value::String(expression),
        };
    }
}

/// 中文说明：按用户边界删除分类识别规则，避免影响其他用户的自动分类配置。
pub async fn delete_postgres_category_rule(
    pool: &PostgresPool,
    rule_id: i64,
    user_id: i64,
) -> DbResult<bool> {
    let changed = sqlx::query("DELETE FROM category_rules WHERE id = $1 AND user_id = $2")
        .bind(rule_id)
        .bind(user_id)
        .execute(pool)
        .await?
        .rows_affected();
    Ok(changed > 0)
}

/// 中文说明：批量重排分类识别规则优先级，服务于规则中心排序操作。
pub async fn reorder_postgres_category_rules(
    pool: &PostgresPool,
    rule_ids: &[i64],
    user_id: i64,
) -> DbResult<bool> {
    let mut transaction = pool.begin().await?;
    let requested = rule_ids.iter().copied().collect::<BTreeSet<_>>();
    if requested.len() != rule_ids.len() || requested.first().is_none_or(|id| *id <= 0) {
        return Ok(false);
    }
    // Lock in ID order and use the same visible set as the rule list, including
    // disabled rules but not orphaned targets or empty legacy expressions.
    let rows = sqlx::query_as::<_, (i64, Value)>(
        "SELECT cr.id, cr.rule_expression FROM category_rules cr
         JOIN categories c ON c.id = cr.category_id AND c.user_id = cr.user_id
         WHERE cr.user_id = $1 ORDER BY cr.id FOR UPDATE OF cr",
    )
    .bind(user_id)
    .fetch_all(&mut *transaction)
    .await?;
    let visible = rows.into_iter().filter_map(|(id, expression)| {
        (!rule_expression_string(&expression).trim().is_empty()).then_some(id)
    });
    if !visible.eq(requested) {
        return Ok(false);
    }
    for (priority, rule_id) in rule_ids.iter().enumerate() {
        let updated = sqlx::query(
            r#"
            UPDATE category_rules
            SET priority = $1, updated_at = now(), version = version + 1
            WHERE id = $2 AND user_id = $3
            "#,
        )
        .bind(i64_to_i32(i64::try_from(priority + 1).unwrap_or(i64::MAX)))
        .bind(rule_id)
        .bind(user_id)
        .execute(&mut *transaction)
        .await?;
        if updated.rows_affected() != 1 {
            return Ok(false);
        }
    }
    transaction.commit().await?;
    Ok(true)
}

/// 中文说明：写入标准日常默认分类与规则包，注册默认包和手动补种共用此入口。
pub async fn ensure_postgres_category_rule_defaults(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<RegisterDefaultSeedSummary> {
    let mut summary = RegisterDefaultSeedSummary::empty(
        crate::auth_registration::RegisterDefaultSeedPackage::None,
    );

    for category in DEFAULT_DAILY_CATEGORIES {
        let parent_payload = json!({
            "main_category": category.name,
            "sub_category": "",
            "type": category.type_code,
            "priority": category.priority,
            "icon": category.icon,
            "color": category.color,
            "hidden": false,
        });
        match create_postgres_category(pool, &parent_payload, user_id).await? {
            Some(_) => summary.categories_created += 1,
            None => summary.categories_skipped += 1,
        }

        for (offset, sub_category) in category.sub_categories.iter().enumerate() {
            let child_payload = json!({
                "main_category": category.name,
                "sub_category": sub_category.name,
                "type": category.type_code,
                "priority": category.priority + i64::try_from(offset + 1).unwrap_or(i64::MAX),
                "icon": sub_category.icon,
                "color": sub_category.color,
                "hidden": false,
            });
            match create_postgres_category(pool, &child_payload, user_id).await? {
                Some(_) => summary.categories_created += 1,
                None => summary.categories_skipped += 1,
            }
        }
    }

    for rule in DEFAULT_DAILY_CATEGORY_RULES {
        let Some(category) =
            get_postgres_category_by_name(pool, rule.main_category, rule.sub_category, user_id)
                .await?
        else {
            summary.note_missing_category();
            continue;
        };
        if postgres_category_rule_name_exists(pool, user_id, rule.name).await? {
            summary.rules_skipped += 1;
            continue;
        }
        let Some(category_id) = int_value(category.get("id")) else {
            summary.note_missing_category();
            continue;
        };
        let payload = json!({
            "category_id": category_id,
            "name": rule.name,
            "priority": rule.priority,
            "rule_expression": rule.rule_expression,
            "regex_enabled": false,
            "enabled": true,
        });
        match create_postgres_category_rule(pool, &payload, user_id).await? {
            Some(_) => summary.rules_created += 1,
            None => summary.rules_skipped += 1,
        }
    }

    Ok(summary)
}

/// 中文说明：聚合规则中心概览数据，把 learning、分类规则和周期模板合成前端概览 payload。
pub async fn query_postgres_rules_overview_payload(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<Value> {
    let learning_rules = list_postgres_rules_overview_learning_rules(pool, user_id).await?;
    let learning_count = i64::try_from(learning_rules.len()).unwrap_or(i64::MAX);
    let category_rule_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM category_rules WHERE user_id = $1 AND enabled = true",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    let recurring_rules = list_postgres_rules_overview_recurring_rules(pool, user_id).await?;
    let recurring_rule_count = i64::try_from(recurring_rules.len()).unwrap_or(i64::MAX);

    Ok(json!({
        "learningRules": learning_rules,
        "learningRuleCount": learning_count,
        "categoryRuleCount": category_rule_count,
        "recurringRules": recurring_rules,
        "recurringRuleCount": recurring_rule_count,
        "totalRuleCount": learning_count + category_rule_count + recurring_rule_count,
    }))
}

async fn postgres_category_rule_name_exists(
    pool: &PostgresPool,
    user_id: i64,
    name: &str,
) -> DbResult<bool> {
    let exists = sqlx::query_scalar::<_, i64>(
        "SELECT 1 FROM category_rules WHERE user_id = $1 AND name = $2 LIMIT 1",
    )
    .bind(user_id)
    .bind(name)
    .fetch_optional(pool)
    .await?;
    Ok(exists.is_some())
}

async fn list_postgres_rules_overview_learning_rules(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<Vec<Value>> {
    let rows = sqlx::query(
        r#"
        SELECT id, recommendation_type, recommendation_key, status,
               accepted_count, auto_applied_count, metadata
        FROM import_learning_lifecycle
        WHERE user_id = $1
        ORDER BY updated_at DESC, id DESC
        LIMIT 500
        "#,
    )
    .bind(user_id)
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
            let metadata: Value = row.try_get("metadata")?;
            Ok(json!({
                "id": id,
                "matchType": metadata
                    .get("match_type")
                    .and_then(Value::as_str)
                    .unwrap_or(recommendation_type.as_str()),
                "matchValue": metadata
                    .get("match_value")
                    .and_then(Value::as_str)
                    .unwrap_or(recommendation_key.as_str()),
                "learnedType": metadata
                    .get("learned_type")
                    .and_then(Value::as_str)
                    .unwrap_or(recommendation_type.as_str()),
                "learnedCategoryId": metadata.get("learned_category_id").cloned().unwrap_or(Value::Null),
                "enabled": status != "suppressed" && status != "disabled",
                "appliedCount": i64::from(accepted_count) + i64::from(auto_applied_count),
                "source": "learning",
            }))
        })
        .collect()
}

async fn list_postgres_rules_overview_recurring_rules(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<Vec<Value>> {
    let rows = sqlx::query(
        r#"
        SELECT id, name, source_amount_minor_units, scheduled_frequency,
               scheduled_frequency_type, enabled, scheduled_next_date
        FROM transaction_templates
        WHERE user_id = $1 AND template_type = 2
        ORDER BY display_order, name
        "#,
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            let id: i64 = row.try_get("id")?;
            let name: String = row.try_get("name")?;
            let amount_minor: i64 = row.try_get("source_amount_minor_units")?;
            let scheduled_frequency: Option<String> = row.try_get("scheduled_frequency")?;
            let scheduled_frequency_type: Option<i32> = row.try_get("scheduled_frequency_type")?;
            let enabled: bool = row.try_get("enabled")?;
            let next_date: Option<String> = row.try_get("scheduled_next_date")?;
            Ok(rules_overview_recurring_rule_payload(
                id,
                name,
                amount_minor,
                scheduled_frequency,
                scheduled_frequency_type,
                enabled,
                next_date,
            ))
        })
        .collect()
}

fn rules_overview_recurring_rule_payload(
    id: i64,
    name: String,
    amount_minor: i64,
    scheduled_frequency: Option<String>,
    scheduled_frequency_type: Option<i32>,
    enabled: bool,
    next_date: Option<String>,
) -> Value {
    json!({
        "id": id,
        "name": name,
        "amountCents": amount_minor,
        "frequency": scheduled_frequency
            .or_else(|| scheduled_frequency_type.map(|value| value.to_string())),
        "enabled": enabled,
        "nextDate": next_date,
        "source": "recurring",
    })
}
