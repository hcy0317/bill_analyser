use super::*;

#[tracing::instrument(level = "debug", skip_all)]
/// 归一普通学习文本，用于分类、账户和规则标签的稳定比较。
pub fn normalize_learning_text(raw_value: Option<&Value>) -> String {
    let text = value_to_string(raw_value).trim().to_lowercase();
    collapse_whitespace(&text)
}

#[tracing::instrument(level = "debug", skip_all)]
/// 归一导入学习文本，额外保留复合字段中的管道分隔语义。
pub fn normalize_import_learning_text(raw_value: Option<&Value>) -> String {
    let text = value_to_string(raw_value).trim().to_lowercase();
    if text.is_empty() {
        return String::new();
    }
    let pipe_parts: Vec<String> = text
        .split('|')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    let normalized = if pipe_parts.is_empty() {
        text
    } else {
        pipe_parts.join(" | ")
    };
    collapse_whitespace(&normalized)
}

#[tracing::instrument(level = "debug", skip_all)]
/// 从 JSON 值中提取合法的正数学习建议 ID。
pub fn normalize_import_learning_suggestion_id(raw_value: Option<&Value>) -> Option<i64> {
    let normalized = optional_positive_i64(raw_value);
    normalized.filter(|value| *value > 0)
}

#[tracing::instrument(level = "debug", skip_all)]
/// 构造复合匹配特征，至少保留两个非空维度才允许进入学习匹配。
pub fn build_composite_match_features(
    parser_id: &str,
    counterparty: &str,
    description: &str,
    payment_method: &str,
) -> Option<BTreeMap<String, String>> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "build_composite_match_features",
        "business operation entered"
    );
    let mut features = BTreeMap::new();
    for (key, raw_value) in [
        ("parser_id", parser_id),
        ("counterparty", counterparty),
        ("description", description),
        ("payment_method", payment_method),
    ] {
        let normalized =
            normalize_import_learning_text(Some(&Value::String(raw_value.to_string())));
        if !normalized.is_empty() {
            features.insert(key.to_string(), normalized);
        }
    }
    if features.len() < 2 {
        None
    } else {
        Some(features)
    }
}

#[tracing::instrument(level = "debug", skip_all)]
/// 基于复合匹配特征生成稳定哈希字符串，供导入学习候选复用。
pub fn build_composite_match_hash(
    parser_id: &str,
    counterparty: &str,
    description: &str,
    payment_method: &str,
) -> Option<String> {
    #[cfg(not(coverage))]
    tracing::debug!(
        domain = "import_parser",
        operation = "build_composite_match_hash",
        "business operation entered"
    );
    build_composite_match_features(parser_id, counterparty, description, payment_method)
        .map(|features| composite_hash_from_features(&features))
}

#[tracing::instrument(level = "debug", skip_all)]
/// 将复合特征 map 序列化为稳定短键格式，避免顺序差异影响匹配。
pub fn composite_hash_from_features(features: &BTreeMap<String, String>) -> String {
    features
        .iter()
        .filter_map(|(key, value)| {
            let alias = match key.as_str() {
                "parser_id" => "p",
                "counterparty" => "c",
                "description" => "d",
                "payment_method" => "m",
                _ => return None,
            };
            Some(format!("{alias}={value}"))
        })
        .collect::<Vec<_>>()
        .join("|")
}

#[tracing::instrument(level = "debug", skip_all)]
/// 解析历史复合匹配值，兼容短键和旧式字段名。
pub fn parse_composite_match_value(raw_value: Option<&Value>) -> Option<BTreeMap<String, String>> {
    let mut features = BTreeMap::new();
    for part in value_to_string(raw_value).split('|') {
        let Some((raw_key, raw_feature_value)) = part.split_once('=') else {
            continue;
        };
        let key = match normalize_import_learning_text(Some(&Value::String(raw_key.to_string())))
            .as_str()
        {
            "p" | "parser" | "parser_id" => "parser_id",
            "c" | "counterparty" => "counterparty",
            "d" | "description" => "description",
            "m" | "payment" | "payment_method" => "payment_method",
            _ => continue,
        };
        let value =
            normalize_import_learning_text(Some(&Value::String(raw_feature_value.to_string())));
        if !value.is_empty() {
            features.insert(key.to_string(), value);
        }
    }
    if features.len() < 2 {
        None
    } else {
        Some(features)
    }
}

#[tracing::instrument(level = "debug", skip_all)]
/// 将金额分桶为粗粒度区间，避免学习特征直接绑定精确金额。
pub fn amount_cents_bucket(raw_amount_cents: Option<&Value>) -> &'static str {
    let amount_cents = raw_amount_cents.map(value_to_i64).unwrap_or_default().abs();
    if amount_cents == 0 {
        "zero"
    } else if amount_cents < 2_000 {
        "lt20"
    } else if amount_cents < 10_000 {
        "lt100"
    } else if amount_cents < 50_000 {
        "lt500"
    } else {
        "gte500"
    }
}
