// 中文说明：把前端账户 DTO 转成 repository payload，强制余额字段使用整数 cents。
fn frontend_account_to_backend(payload: &Value) -> Result<Map<String, Value>, String> {
    let Some(object) = payload.as_object() else {
        return Err("Account payload must be an object".to_string());
    };
    let balance_cents = account_balance_cents_value(object)?;
    let hidden = object
        .get("hidden")
        .map(value_truthy)
        .unwrap_or_else(|| !object.get("visible").map(value_truthy).unwrap_or(true));

    let mut result = Map::new();
    result.insert(
        "name".to_string(),
        Value::String(string_or_default(object.get("name"), "")),
    );
    result.insert(
        "parent_id".to_string(),
        Value::Number(Number::from(
            object
                .get("parentId")
                .or_else(|| object.get("parent_id"))
                .and_then(value_as_i64)
                .unwrap_or(0),
        )),
    );
    result.insert(
        "category".to_string(),
        object.get("category").cloned().unwrap_or(Value::Null),
    );
    result.insert(
        "type".to_string(),
        object
            .get("type")
            .cloned()
            .unwrap_or_else(|| Value::Number(Number::from(0))),
    );
    result.insert(
        "icon".to_string(),
        Value::String(string_or_default(object.get("icon"), "")),
    );
    result.insert(
        "color".to_string(),
        Value::String(string_or_default(object.get("color"), "")),
    );
    result.insert(
        "currency".to_string(),
        Value::String(string_or_default(object.get("currency"), "CNY")),
    );
    result.insert(
        "balance_cents".to_string(),
        Value::Number(Number::from(balance_cents)),
    );
    result.insert(
        "initial_balance_cents".to_string(),
        Value::Number(Number::from(balance_cents)),
    );
    result.insert(
        "comment".to_string(),
        Value::String(string_or_default(object.get("comment"), "")),
    );
    result.insert(
        "display_order".to_string(),
        Value::Number(Number::from(
            object
                .get("displayOrder")
                .or_else(|| object.get("display_order"))
                .and_then(value_as_i64)
                .unwrap_or(0),
        )),
    );
    result.insert("hidden".to_string(), Value::Bool(hidden));
    if let Some(Value::Array(sub_accounts)) = object.get("subAccounts") {
        let converted_sub_accounts = sub_accounts
            .iter()
            .map(frontend_account_to_backend)
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .map(Value::Object)
            .collect();
        result.insert(
            "subAccounts".to_string(),
            Value::Array(converted_sub_accounts),
        );
    }
    if let Some(statement_date) = object
        .get("creditCardStatementDate")
        .or_else(|| object.get("credit_card_statement_date"))
    {
        result.insert(
            "credit_card_statement_date".to_string(),
            statement_date.clone(),
        );
    }
    Ok(result)
}


/// Convert a partial edit without importing the creation defaults into the update path.
fn frontend_account_profile_patch(
    object: &Map<String, Value>,
) -> Result<AccountProfilePatch, String> {
    for field in [
        "balanceCents",
        "balance_cents",
        "initialBalanceCents",
        "initial_balance_cents",
        "balanceTime",
        "balance_time",
        "currency",
        "parentId",
        "parent_id",
    ] {
        if object.contains_key(field) {
            return Err(format!("{field} cannot be changed by account profile edit"));
        }
    }
    let name = optional_account_field(object, &["name"], |value| {
        value
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    })?;
    let account_type = optional_account_field(object, &["type"], |value| {
        value_as_i64(value).filter(|kind| matches!(kind, 1 | 2))
    })?;
    let hidden = optional_account_field(object, &["hidden"], Value::as_bool)?;
    let visible = optional_account_field(object, &["visible"], Value::as_bool)?;
    if matches!((hidden, visible), (Some(hidden), Some(visible)) if hidden == visible) {
        return Err("hidden and visible disagree".to_string());
    }
    Ok(AccountProfilePatch {
        name,
        account_type,
        hidden: hidden.or(visible.map(|visible| !visible)),
        display_order: optional_account_field(
            object,
            &["displayOrder", "display_order"],
            |value| i32::try_from(value_as_i64(value)?).ok(),
        )?,
        category: optional_account_field(object, &["category"], value_as_i64)?,
        icon: optional_account_field(object, &["icon"], account_profile_text)?,
        color: optional_account_field(object, &["color"], account_profile_text)?,
        comment: optional_account_field(object, &["comment"], account_profile_text)?,
        credit_card_statement_date: optional_account_field(
            object,
            &["creditCardStatementDate", "credit_card_statement_date"],
            |value| {
                if value.is_null() {
                    Some(None)
                } else {
                    value_as_i64(value).filter(|day| (0..=31).contains(day)).map(Some)
                }
            },
        )?,
    })
}

fn account_profile_text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn optional_account_field<T: PartialEq>(
    object: &Map<String, Value>,
    fields: &[&str],
    parse: impl Fn(&Value) -> Option<T>,
) -> Result<Option<T>, String> {
    let mut result = None;
    for &field in fields {
        if let Some(value) = object.get(field) {
            let parsed = parse(value).ok_or_else(|| format!("Invalid {field}"))?;
            if result.as_ref().is_some_and(|previous| previous != &parsed) {
                return Err(format!("Conflicting aliases for {field}"));
            }
            result = Some(parsed);
        }
    }
    Ok(result)
}

// 中文说明：读取账户余额/期初余额 cents 字段，兼容当前 camelCase 与旧 snake_case 输入。
fn account_balance_cents_value(object: &Map<String, Value>) -> Result<i64, String> {
    for field in [
        "balanceCents",
        "balance_cents",
        "initialBalanceCents",
        "initial_balance_cents",
    ] {
        if let Some(value) = object.get(field) {
            return strict_account_cents_value(value, field);
        }
    }
    Ok(0)
}

fn strict_account_cents_value(value: &Value, field: &str) -> Result<i64, String> {
    match value {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_u64().and_then(|value| i64::try_from(value).ok()))
            .ok_or_else(|| format!("{field} must be integer cents")),
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                Err(format!("{field} must be integer cents"))
            } else {
                trimmed
                    .parse::<i64>()
                    .map_err(|_| format!("{field} must be integer cents"))
            }
        }
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => {
            Err(format!("{field} must be integer cents"))
        }
    }
}
