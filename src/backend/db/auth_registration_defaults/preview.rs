/// Public, read-only projection of the exact constants used by the registration writer.
/// Basic accounts remain visible even when the optional account package is skipped.
pub fn registration_defaults_preview(language: &str) -> serde_json::Value {
    use serde_json::json;
    let zh = language.to_ascii_lowercase().starts_with("zh");
    let rules = |main: &str, sub: &str| -> Vec<serde_json::Value> {
        STANDARD_DAILY_V1_CATEGORY_RULES.iter()
            .filter(|rule| rule.main_category == main && rule.sub_category == sub)
            .map(|rule| json!({"name": rule.name, "expression": rule.rule_expression, "priority": rule.priority}))
            .collect()
    };
    json!({
        "version": "standard_daily_v1",
        "baseAccounts": [
            {"name": if zh { "现金" } else { "Cash" }, "category": 1, "icon": "1", "color": "000000", "rules": []},
            {"name": if zh { "银行卡" } else { "Bank Card" }, "category": 2, "icon": "100", "color": "0a84ff", "rules": []}
        ],
        "accounts": STANDARD_DAILY_V1_ACCOUNTS.iter().map(|account| json!({
            "name": account.name, "category": account.category, "icon": account.icon, "color": account.color,
            "rules": STANDARD_DAILY_V1_ACCOUNT_RULES.iter().filter(|rule| rule.account_name == account.name)
                .map(|rule| json!({"name": rule.name, "expression": rule.rule_expression, "priority": rule.priority})).collect::<Vec<_>>()
        })).collect::<Vec<_>>(),
        "categories": STANDARD_DAILY_V1_CATEGORIES.iter().map(|category| json!({
            "name": category.name, "type": category.type_code, "icon": category.icon, "color": category.color,
            "rules": rules(category.name, ""),
            "subCategories": category.sub_categories.iter().map(|sub| json!({
                "name": sub.name, "icon": sub.icon, "color": sub.color, "rules": rules(category.name, sub.name)
            })).collect::<Vec<_>>()
        })).collect::<Vec<_>>()
    })
}
