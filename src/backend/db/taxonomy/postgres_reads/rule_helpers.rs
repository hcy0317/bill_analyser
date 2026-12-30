fn bool_as_i64(value: bool) -> i64 {
    if value {
        1
    } else {
        0
    }
}

fn payload_scalar_text(value: &Value) -> DbResult<String> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Number(number) => Ok(number.to_string()),
        Value::Bool(flag) => Ok(flag.to_string()),
        Value::Null => Ok(String::new()),
        Value::Array(_) | Value::Object(_) => Err(DbError::InvalidOperation(
            "text field must be scalar".to_string(),
        )),
    }
}

fn payload_bool_value(value: &Value) -> DbResult<bool> {
    match value {
        Value::Bool(flag) => Ok(*flag),
        Value::Number(number) => number.as_i64().map(|value| value != 0).ok_or_else(|| {
            DbError::InvalidOperation("boolean field must be an integer".to_string())
        }),
        Value::String(text) => {
            let normalized = text.trim().to_ascii_lowercase();
            match normalized.as_str() {
                "true" | "1" | "yes" | "on" => Ok(true),
                "false" | "0" | "no" | "off" | "" => Ok(false),
                _ => Err(DbError::InvalidOperation(
                    "boolean field must be truthy or falsy".to_string(),
                )),
            }
        }
        Value::Null | Value::Array(_) | Value::Object(_) => Err(DbError::InvalidOperation(
            "boolean field must be truthy or falsy".to_string(),
        )),
    }
}

fn required_postgres_i64(value: &Value, field: &str) -> DbResult<i64> {
    int_value(Some(value))
        .ok_or_else(|| DbError::InvalidOperation(format!("{field} must be an integer-like value")))
}

// 中文说明：解析规则表达式必填字段，兼容标量输入并拒绝空表达式。
fn required_postgres_rule_expression(value: Option<&Value>) -> DbResult<String> {
    match value {
        Some(Value::Null) | None => Err(DbError::InvalidOperation(
            "rule_expression is required".to_string(),
        )),
        Some(value) => {
            let expression = payload_scalar_text(value)?;
            if expression.trim().is_empty() {
                Err(DbError::InvalidOperation(
                    "rule_expression is required".to_string(),
                ))
            } else {
                Ok(expression)
            }
        }
    }
}

// Validate authored text separately from restoration and existing saved-rule reads.
fn validate_authored_rule_expression(
    expression: &str,
    regex_enabled: bool,
    previous_expression: Option<&str>,
) -> DbResult<()> {
    if previous_expression == Some(expression) {
        return Ok(());
    }
    if bill_analyser_core::category_rules::compile_new_rule_expression(expression, regex_enabled)
        .is_empty
    {
        return Err(DbError::InvalidOperation(
            "invalid rule_expression; use the regex_enabled flag with OR/AND/NOT clauses"
                .to_string(),
        ));
    }
    Ok(())
}

fn json_array(values: &[&str]) -> Value {
    Value::Array(
        values
            .iter()
            .map(|value| Value::String((*value).to_string()))
            .collect(),
    )
}

async fn postgres_category_belongs_to_user<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    category_id: i64,
    user_id: i64,
) -> DbResult<bool> {
    let exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM categories WHERE id = $1 AND user_id = $2)",
    )
    .bind(category_id)
    .bind(user_id)
    .fetch_one(executor)
    .await?;
    Ok(exists)
}

async fn postgres_account_belongs_to_user<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    account_id: i64,
    user_id: i64,
) -> DbResult<bool> {
    let exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM accounts WHERE id = $1 AND user_id = $2)",
    )
    .bind(account_id)
    .bind(user_id)
    .fetch_one(executor)
    .await?;
    Ok(exists)
}

// 中文说明：读取可选金额字段，只有显式整数 cents/minor units 才允许进入业务 payload。
fn optional_strict_minor_units(value: Option<&Value>, field: &str) -> DbResult<Option<i64>> {
    value
        .map(|value| strict_minor_units_value(value, field))
        .transpose()
}

fn strict_minor_units_value(value: &Value, field: &str) -> DbResult<i64> {
    strict_cents_value(value).ok_or_else(|| {
        DbError::InvalidOperation(format!("{field} must be integer cents/minor units"))
    })
}

fn i64_to_i32(value: i64) -> i32 {
    i32::try_from(value).unwrap_or_else(|_| {
        if value.is_negative() {
            i32::MIN
        } else {
            i32::MAX
        }
    })
}
