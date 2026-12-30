//! Canonical stored rule JSON encoding and compatibility projections for reads.

use std::borrow::Cow;

use bill_analyser_core::category_rules::escape_rule_expression_term;
use serde_json::{Map, Value};

const EXPRESSION_KEY: &str = "expression";

pub(super) fn encode_rule_expression(expression: &str, regex_enabled: bool) -> Value {
    serde_json::json!({"expression": expression, "regex_enabled": regex_enabled})
}

#[derive(Clone, Copy)]
enum LegacyContainsAnyProjection {
    Stage2Category,
    RuleManagement,
}

impl LegacyContainsAnyProjection {
    fn accepts_operator(self, operator: &str) -> bool {
        match self {
            Self::Stage2Category => operator == "contains_any",
            Self::RuleManagement => operator.eq_ignore_ascii_case("contains_any"),
        }
    }

    fn project_term(self, value: &Value) -> Option<String> {
        let text = match (self, value) {
            (Self::RuleManagement, Value::String(text)) => Cow::Borrowed(text.trim()),
            (Self::Stage2Category, Value::String(text)) => Cow::Borrowed(text.as_str()),
            (_, Value::Number(number)) => Cow::Owned(number.to_string()),
            (_, Value::Bool(flag)) => Cow::Owned(flag.to_string()),
            (Self::Stage2Category, Value::Array(_) | Value::Object(_)) => {
                Cow::Owned(value.to_string())
            }
            _ => return None,
        };
        match self {
            Self::Stage2Category => {
                let escaped = escape_rule_expression_term(&text);
                (!escaped.trim().is_empty()).then_some(escaped)
            }
            Self::RuleManagement => (!text.is_empty()).then(|| escape_rule_expression_term(&text)),
        }
    }
}

/// The text and regex flag used to compile a Stage 2 category rule.
#[derive(Debug, Clone)]
pub struct ImportStage2CategoryRuleExpression {
    pub text: String,
    pub regex_enabled: bool,
}

pub(super) fn stage2_category_expression(value: &Value) -> ImportStage2CategoryRuleExpression {
    // A present snake_case key suppresses the legacy alias even when false or null.
    let regex_enabled = value
        .get("regex_enabled")
        .or_else(|| value.get("regexEnabled"))
        .is_some_and(|flag| match flag {
            Value::String(text) => matches!(
                text.trim().to_ascii_lowercase().as_str(),
                "true" | "1" | "yes" | "y" | "on"
            ),
            _ => bool_int_or_null_truthy(flag),
        });
    ImportStage2CategoryRuleExpression {
        text: decode(value, Some(LegacyContainsAnyProjection::Stage2Category)),
        regex_enabled,
    }
}

/// Reads Stage 2 account rule text without legacy fallbacks or coercion.
pub(super) fn stage2_account_expression_text(value: &Value) -> String {
    value
        .as_str()
        .or_else(|| value.get(EXPRESSION_KEY).and_then(Value::as_str))
        .map(ToOwned::to_owned)
        .unwrap_or_default()
}

pub(super) fn rule_management_expression_text(value: &Value) -> String {
    decode(value, Some(LegacyContainsAnyProjection::RuleManagement))
}

/// Reads the text for settings-import lookup without expanding legacy operators.
pub(super) fn settings_expression_text(value: &Value) -> String {
    decode(value, None)
}

pub(super) fn rule_management_regex_enabled(value: &Value) -> bool {
    // Management reads only snake_case and retains the generic taxonomy truthiness.
    value.get("regex_enabled").is_some_and(value_truthy)
}

pub(super) fn value_truthy(value: &Value) -> bool {
    match value {
        Value::String(text) => {
            let normalized = text.trim().to_ascii_lowercase();
            !matches!(normalized.as_str(), "" | "0" | "false" | "none" | "null")
        }
        Value::Array(values) => !values.is_empty(),
        Value::Object(values) => !values.is_empty(),
        _ => bool_int_or_null_truthy(value),
    }
}

fn bool_int_or_null_truthy(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_i64().unwrap_or_default() != 0,
        Value::Null | Value::String(_) | Value::Array(_) | Value::Object(_) => false,
    }
}

fn decode(value: &Value, contains_any_projection: Option<LegacyContainsAnyProjection>) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Object(object) => object
            // Presence of the primary key suppresses the alias even when its value is not text.
            .get(EXPRESSION_KEY)
            .or_else(|| object.get("rule_expression"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .or_else(|| {
                contains_any_projection
                    .and_then(|projection| decode_contains_any(object, projection))
            })
            .unwrap_or_default(),
        Value::Null => String::new(),
        Value::Number(_) | Value::Bool(_) | Value::Array(_) => value.to_string(),
    }
}

fn decode_contains_any(
    object: &Map<String, Value>,
    projection: LegacyContainsAnyProjection,
) -> Option<String> {
    let operator = object.get("operator")?.as_str()?;
    if !projection.accepts_operator(operator) {
        return None;
    }
    let terms = object
        .get("values")?
        .as_array()?
        .iter()
        .filter_map(|value| projection.project_term(value))
        .collect::<Vec<_>>();
    (!terms.is_empty()).then(|| format!("OR={{{}}}", terms.join(",")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import_stage2::ImportStage2CategoryRuleRecord;
    use serde_json::json;

    fn stage2_record(value: Value) -> ImportStage2CategoryRuleRecord {
        ImportStage2CategoryRuleRecord {
            id: 1,
            category_id: 2,
            priority: 3,
            rule_expression: value,
        }
    }

    fn assert_projections(value: Value, stage2: &str, management: &str) {
        let record = stage2_record(value);
        assert_eq!(
            record.project_expression().text,
            stage2,
            "Stage 2 category: {}",
            record.rule_expression,
        );
        assert_eq!(
            rule_management_expression_text(&record.rule_expression),
            management,
            "rule management: {}",
            record.rule_expression,
        );
    }

    fn assert_regex_flags(value: Value, expected: (bool, bool)) {
        let record = stage2_record(value);
        assert_eq!(
            (
                record.project_expression().regex_enabled,
                rule_management_regex_enabled(&record.rule_expression),
            ),
            expected,
            "Stage 2 and rule management regex flags for {}",
            record.rule_expression,
        );
    }

    #[test]
    fn canonical_encoding_preserves_expression_and_boolean_flag() {
        let expression = " \tmerchant=\"example\" \n";
        for regex_enabled in [false, true] {
            let value = encode_rule_expression(expression, regex_enabled);
            assert_eq!(
                value,
                json!({"expression": expression, "regex_enabled": regex_enabled})
            );

            let stage2 = stage2_category_expression(&value);
            assert_eq!(stage2.text, expression);
            assert_eq!(stage2.regex_enabled, regex_enabled);
            assert_eq!(rule_management_expression_text(&value), expression);
            assert_eq!(rule_management_regex_enabled(&value), regex_enabled);
            assert_eq!(settings_expression_text(&value), expression);
        }
    }

    #[test]
    fn regex_flag_values_keep_both_historical_policies() {
        // Flag value, Stage 2, management (when read from snake_case).
        for (flag, stage2, management) in [
            (Value::Null, false, false),
            (json!(true), true, true),
            (json!(false), false, false),
            (json!(0), false, false),
            (json!(1), true, true),
            (json!(2), true, true),
            (json!(i64::MIN), true, true),
            (json!(u64::MAX), false, false),
            (json!(1.0), false, false),
            (json!(" TrUe "), true, true),
            (json!("1"), true, true),
            (json!("yes"), true, true),
            (json!(" Y "), true, true),
            (json!("ON"), true, true),
            (json!(""), false, false),
            (json!(" \t"), false, false),
            (json!(" 0 "), false, false),
            (json!(" FaLsE "), false, false),
            (json!(" NoNe "), false, false),
            (json!(" NuLl "), false, false),
            (json!("off"), false, true),
            (json!("no"), false, true),
            (json!("2"), false, true),
            (json!("unknown"), false, true),
            (json!([]), false, false),
            (json!([null]), false, true),
            (json!({}), false, false),
            (json!({"object": true}), false, true),
        ] {
            assert_regex_flags(json!({"regex_enabled": flag}), (stage2, management));
            assert_regex_flags(json!({"regexEnabled": flag}), (stage2, false));
        }
    }

    #[test]
    fn regex_flag_keys_keep_historical_presence_and_precedence() {
        for (value, stage2, management) in [
            (json!({"expression": "商户"}), false, false),
            (Value::Null, false, false),
            (json!("regex_enabled"), false, false),
            (json!([{"regex_enabled": true}]), false, false),
            (
                json!({"regex_enabled": false, "regexEnabled": true}),
                false,
                false,
            ),
            (
                json!({"regex_enabled": null, "regexEnabled": true}),
                false,
                false,
            ),
            (
                json!({"regex_enabled": "off", "regexEnabled": true}),
                false,
                true,
            ),
            (
                json!({"regex_enabled": true, "regexEnabled": false}),
                true,
                true,
            ),
        ] {
            assert_regex_flags(value, (stage2, management));
        }
    }

    #[test]
    fn direct_shapes_have_identical_text_projections() {
        for (value, expected) in [
            (json!("星巴克"), "星巴克"),
            (json!("  原文  "), "  原文  "),
            (json!(""), ""),
            (Value::Null, ""),
            (json!(12), "12"),
            (json!(2.5), "2.5"),
            (json!(true), "true"),
            (json!(["a,b", {"key": true}]), r#"["a,b",{"key":true}]"#),
            (json!({"legacy_expression": "OR={旧规则}"}), ""),
        ] {
            assert_projections(value, expected, expected);
        }
    }

    #[test]
    fn expression_key_precedence_is_shared() {
        for (value, expected) in [
            (
                json!({"rule_expression": "counterparty*=咖啡"}),
                "counterparty*=咖啡",
            ),
            (
                json!({
                    "expression": " 原文 ",
                    "rule_expression": "别名",
                    "operator": "contains_any",
                    "values": ["兜底"],
                }),
                " 原文 ",
            ),
            (
                json!({
                    "expression": "",
                    "rule_expression": "别名",
                    "operator": "contains_any",
                    "values": ["兜底"],
                }),
                "",
            ),
            (
                json!({
                    "expression": "  ",
                    "rule_expression": "别名",
                    "operator": "contains_any",
                    "values": ["兜底"],
                }),
                "  ",
            ),
            (json!({"expression": null, "rule_expression": "别名"}), ""),
            (
                json!({
                    "expression": ["坏类型"],
                    "rule_expression": "别名",
                    "operator": "contains_any",
                    "values": ["兜底"],
                }),
                "OR={兜底}",
            ),
            (
                json!({"rule_expression": "", "operator": "contains_any", "values": ["兜底"]}),
                "",
            ),
            (
                json!({"rule_expression": false, "operator": "contains_any", "values": ["兜底"]}),
                "OR={兜底}",
            ),
        ] {
            assert_projections(value, expected, expected);
        }
    }

    #[test]
    fn stage2_account_text_is_stricter_than_compatibility_projections() {
        // Input, Stage 2 account, Stage 2 category / management, settings.
        for (value, account, category_and_management, settings) in [
            (
                json!(" \t原文 \n"),
                " \t原文 \n",
                " \t原文 \n",
                " \t原文 \n",
            ),
            (
                json!({"expression": " \t \n", "rule_expression": "旧规则"}),
                " \t \n",
                " \t \n",
                " \t \n",
            ),
            (
                json!({
                    "expression": "",
                    "rule_expression": "旧规则",
                    "operator": "contains_any",
                    "values": ["午餐"],
                }),
                "",
                "",
                "",
            ),
            (
                json!({"expression": null, "rule_expression": "旧规则"}),
                "",
                "",
                "",
            ),
            (
                json!({
                    "expression": 17,
                    "rule_expression": "旧规则",
                    "operator": "contains_any",
                    "values": ["午餐"],
                }),
                "",
                "OR={午餐}",
                "",
            ),
            (json!({"rule_expression": "旧规则"}), "", "旧规则", "旧规则"),
            (
                json!({"operator": "contains_any", "values": ["午餐"]}),
                "",
                "OR={午餐}",
                "",
            ),
            (
                json!({"regex_enabled": true, "regexEnabled": false}),
                "",
                "",
                "",
            ),
            (json!(17), "", "17", "17"),
            (json!(true), "", "true", "true"),
            (Value::Null, "", "", ""),
            (json!(["午餐"]), "", r#"["午餐"]"#, r#"["午餐"]"#),
        ] {
            assert_eq!(
                stage2_account_expression_text(&value),
                account,
                "Stage 2 account: {value}"
            );
            assert_eq!(
                settings_expression_text(&value),
                settings,
                "settings: {value}"
            );
            assert_projections(value, category_and_management, category_and_management);
        }
    }

    #[test]
    fn settings_lookup_reads_stored_text_without_expanding_contains_any() {
        for (value, expected) in [
            (json!("  OR={旧规则}  "), "  OR={旧规则}  "),
            (json!(17), "17"),
            (json!(2.5), "2.5"),
            (json!(false), "false"),
            (json!(["a,b", {"key": true}]), r#"["a,b",{"key":true}]"#),
            (Value::Null, ""),
            (
                json!({"expression": " 原文 ", "rule_expression": "别名"}),
                " 原文 ",
            ),
            (json!({"rule_expression": " 旧式字段 "}), " 旧式字段 "),
            (json!({"expression": "", "rule_expression": "别名"}), ""),
            (json!({"expression": null, "rule_expression": "别名"}), ""),
            (
                json!({
                    "expression": ["坏类型"],
                    "rule_expression": "别名",
                    "operator": "contains_any",
                    "values": ["兜底"],
                }),
                "",
            ),
            (json!({"operator": "contains_any", "values": ["午餐"]}), ""),
            (json!({"operator": "CONTAINS_ANY", "values": ["午餐"]}), ""),
            (json!({"legacy_expression": "OR={旧规则}"}), ""),
        ] {
            assert_eq!(
                settings_expression_text(&value),
                expected,
                "settings: {value}"
            );
        }
    }

    #[test]
    fn contains_any_keeps_both_historical_policies() {
        // Input, Stage 2 category, rule management.
        for (value, stage2, management) in [
            (
                json!({"operator": "contains_any", "values": ["a,b", "", "午餐", r"路径\甲/{乙}+丙"]}),
                r"OR={a\,b,午餐,路径\\甲\/\{乙\}\+丙}",
                r"OR={a\,b,午餐,路径\\甲\/\{乙\}\+丙}",
            ),
            (
                json!({
                    "operator": "contains_any",
                    "values": [" 招商 ", "\t", "余额+宝", 123, 2.5, true, null, [1, 2], {"key": "a/b"}]
                }),
                r#"OR={ 招商 ,余额\+宝,123,2.5,true,[1\,2],\{"key":"a\/b"\}}"#,
                r"OR={招商,余额\+宝,123,2.5,true}",
            ),
            (
                json!({"operator": "contains_any", "values": [[], {}]}),
                r"OR={[],\{\}}",
                "",
            ),
            (
                json!({"operator": "CONTAINS_ANY", "values": [" 午餐 "]}),
                "",
                "OR={午餐}",
            ),
            (
                json!({"operator": " contains_any ", "values": ["a"]}),
                "",
                "",
            ),
            (json!({"operator": "eq"}), "", ""),
            (json!({"operator": 1, "values": ["a"]}), "", ""),
            (json!({"values": ["a"]}), "", ""),
            (json!({"operator": "contains_any"}), "", ""),
            (json!({"operator": "contains_any", "values": "a"}), "", ""),
            (json!({"operator": "contains_any", "values": []}), "", ""),
            (
                json!({"operator": "contains_any", "values": [null, " \n　"]}),
                "",
                "",
            ),
        ] {
            assert_projections(value, stage2, management);
        }
    }
}
