// 中文导读：账户识别规则匹配引擎，负责规则候选编译、scope 归一和上下文字段匹配。
// 维护重点：本模块只处理与请求无关的规则语义，仓储和 HTTP 层不得重复实现匹配规则。
// 不变式：账户规则复用分类规则表达式语法；导入账户识别由稳定后的预览上下文决定角色、类型和字段包。

use std::{borrow::Cow, cell::OnceCell};

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(test)]
use crate::category_rules::{evaluate_rule_expression, RuleExpressionNodeDto};
use crate::{
    category_rules::{CandidateExpression, CompiledRuleDto},
    rule_priority::{RulePriority, RuleVerdict},
};

pub const ACCOUNT_ROLE_ANY: &str = "any";
pub const ACCOUNT_ROLE_SOURCE: &str = "source";
pub const ACCOUNT_ROLE_DESTINATION: &str = "destination";
pub const ACCOUNT_ROLE_INVESTMENT: &str = "investment";
pub const ACCOUNT_ROLE_PAYMENT_METHOD_SOURCE: &str = "payment_method_source";

pub const TRANSACTION_SCOPE_ALL: &str = "all";
pub const TRANSACTION_SCOPE_INCOME: &str = "income";
pub const TRANSACTION_SCOPE_EXPENSE: &str = "expense";
pub const TRANSACTION_SCOPE_TRANSFER: &str = "transfer";
pub const TRANSACTION_SCOPE_INVESTMENT: &str = "investment";

pub const FIELD_PARSER: &str = "parser";
pub const FIELD_COUNTERPARTY: &str = "counterparty";
pub const FIELD_PAYMENT_METHOD: &str = "payment_method";
pub const FIELD_DESCRIPTION: &str = "description";
pub const FIELD_EXPENSE_COUNTERPARTY: &str = "expense_counterparty";
pub const FIELD_EXPENSE_PAYMENT_METHOD: &str = "expense_payment_method";
pub const FIELD_EXPENSE_DESCRIPTION: &str = "expense_description";
pub const FIELD_INCOME_COUNTERPARTY: &str = "income_counterparty";
pub const FIELD_INCOME_PAYMENT_METHOD: &str = "income_payment_method";
pub const FIELD_INCOME_DESCRIPTION: &str = "income_description";
pub const FIELD_INVESTMENT_COUNTERPARTY: &str = "investment_counterparty";
pub const FIELD_INVESTMENT_DESCRIPTION: &str = "investment_description";

pub const DEFAULT_FIELD_SCOPES: &[&str] =
    &[FIELD_COUNTERPARTY, FIELD_PAYMENT_METHOD, FIELD_DESCRIPTION];

const ACCOUNT_ROLE_SCOPES: &[&str] = &[
    ACCOUNT_ROLE_ANY,
    ACCOUNT_ROLE_SOURCE,
    ACCOUNT_ROLE_DESTINATION,
    ACCOUNT_ROLE_INVESTMENT,
    ACCOUNT_ROLE_PAYMENT_METHOD_SOURCE,
];
const TRANSACTION_TYPE_SCOPES: &[&str] = &[
    TRANSACTION_SCOPE_ALL,
    TRANSACTION_SCOPE_INCOME,
    TRANSACTION_SCOPE_EXPENSE,
    TRANSACTION_SCOPE_TRANSFER,
    TRANSACTION_SCOPE_INVESTMENT,
];
const FIELD_SCOPES: &[&str] = &[
    FIELD_PARSER,
    FIELD_COUNTERPARTY,
    FIELD_PAYMENT_METHOD,
    FIELD_DESCRIPTION,
    FIELD_EXPENSE_COUNTERPARTY,
    FIELD_EXPENSE_PAYMENT_METHOD,
    FIELD_EXPENSE_DESCRIPTION,
    FIELD_INCOME_COUNTERPARTY,
    FIELD_INCOME_PAYMENT_METHOD,
    FIELD_INCOME_DESCRIPTION,
    FIELD_INVESTMENT_COUNTERPARTY,
    FIELD_INVESTMENT_DESCRIPTION,
];

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AccountRuleMatchContext {
    pub parser_id: String,
    pub parser_label: String,
    pub parser_tags: Vec<String>,
    pub counterparty: String,
    pub payment_method: String,
    pub description: String,
    pub expense_counterparty: String,
    pub expense_payment_method: String,
    pub expense_description: String,
    pub income_counterparty: String,
    pub income_payment_method: String,
    pub income_description: String,
    pub investment_counterparty: String,
    pub investment_description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRuleCandidate {
    pub rule_id: i64,
    pub account_id: i64,
    pub rule_expression: String,
    pub regex_enabled: bool,
    pub enabled: bool,
    pub priority: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledAccountRuleCandidate {
    pub rule: AccountRuleCandidate,
    compiled_expression: CandidateExpression,
}

#[derive(Debug, Clone)]
struct AccountRulePreparedField<'a> {
    field: &'a str,
    value: Cow<'a, str>,
    normalized_value: String,
    tokens: OnceCell<Vec<String>>,
    regex_text_lower: OnceCell<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountRuleMatch {
    pub account_id: i64,
    pub rule_id: i64,
    pub matched_fields: Vec<String>,
    pub priority: i64,
    pub fallback_used: bool,
    pub account_role_scope: String,
    pub transaction_type_scope: String,
}

#[tracing::instrument(level = "debug", skip_all)]
/// 编译账户规则候选并按优先级排序，避免导入链路每条账单重复解析表达式。
pub fn compile_account_rule_candidates(
    rules: &[AccountRuleCandidate],
) -> Vec<CompiledAccountRuleCandidate> {
    let mut compiled = rules
        .iter()
        .cloned()
        .map(|rule| {
            let compiled_expression =
                CandidateExpression::compile(&rule.rule_expression, rule.regex_enabled);
            CompiledAccountRuleCandidate {
                rule,
                compiled_expression,
            }
        })
        .collect::<Vec<_>>();
    compiled.sort_by_key(|candidate| (candidate.rule.priority, candidate.rule.rule_id));
    compiled
}

#[tracing::instrument(level = "debug", skip_all)]
/// 归一账户角色 scope，兼容历史 payload 中的大小写和连字符写法。
pub fn normalize_account_role_scope(value: Option<&str>) -> Result<String, String> {
    normalize_scope(
        value,
        ACCOUNT_ROLE_ANY,
        ACCOUNT_ROLE_SCOPES,
        "account_role_scope",
    )
}

#[tracing::instrument(level = "debug", skip_all)]
/// 归一交易类型 scope，并把旧版 `any` 映射到当前的 `all` 合同。
pub fn normalize_transaction_type_scope(value: Option<&str>) -> Result<String, String> {
    let normalized = value
        .map(|value| value.trim().to_ascii_lowercase().replace('-', "_"))
        .filter(|value| value == "any")
        .map(|_| TRANSACTION_SCOPE_ALL.to_string());
    if let Some(value) = normalized {
        return Ok(value);
    }
    normalize_scope(
        value,
        TRANSACTION_SCOPE_ALL,
        TRANSACTION_TYPE_SCOPES,
        "transaction_type_scope",
    )
}

#[tracing::instrument(level = "debug", skip_all)]
/// 解析账户规则字段 scope，支持数组、逗号字符串和默认三字段集合。
pub fn normalize_account_rule_field_scope(value: Option<&Value>) -> Result<Vec<String>, String> {
    let raw_values = match value {
        None | Some(Value::Null) => DEFAULT_FIELD_SCOPES
            .iter()
            .map(|value| (*value).to_string())
            .collect(),
        Some(Value::Array(items)) => items.iter().map(json_value_text).collect(),
        Some(Value::String(text)) => parse_field_scope_text(text),
        Some(Value::Bool(_)) | Some(Value::Number(_)) | Some(Value::Object(_)) => {
            return Err("field_scope must be a list or comma-separated string".to_string())
        }
    };

    let mut scopes = Vec::new();
    for raw in raw_values {
        let normalized = raw.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            continue;
        }
        if !FIELD_SCOPES.contains(&normalized.as_str()) {
            return Err(format!(
                "unsupported account rule field scope: {normalized}"
            ));
        }
        if !scopes.contains(&normalized) {
            scopes.push(normalized);
        }
    }
    if scopes.is_empty() {
        return Err("field_scope must contain at least one supported field".to_string());
    }
    Ok(scopes)
}

#[tracing::instrument(level = "debug", skip_all)]
/// 对未预编译的账户规则执行一次匹配，适用于测试端点和低频调用。
pub fn match_account_rules(
    rules: &[AccountRuleCandidate],
    context: &AccountRuleMatchContext,
    requested_role_scope: &str,
    transaction_type: &str,
) -> Option<AccountRuleMatch> {
    let compiled = compile_account_rule_candidates(rules);
    match_compiled_account_rules(&compiled, context, requested_role_scope, transaction_type)
}

#[tracing::instrument(level = "debug", skip_all)]
/// 在明确优先级内只应用唯一账户目标，同目标的重复规则仍可稳定命中。
pub fn match_compiled_account_rules(
    rules: &[CompiledAccountRuleCandidate],
    context: &AccountRuleMatchContext,
    requested_role_scope: &str,
    transaction_type: &str,
) -> Option<AccountRuleMatch> {
    match resolve_compiled_account_rules(rules, context, requested_role_scope, transaction_type) {
        AccountRuleSelection::Unique(rule) => Some(rule),
        AccountRuleSelection::NoMatch | AccountRuleSelection::Conflict(_) => None,
    }
}

pub enum AccountRuleSelection {
    NoMatch,
    Unique(AccountRuleMatch),
    Conflict(Vec<AccountRuleMatch>),
}

pub fn resolve_compiled_account_rules(
    rules: &[CompiledAccountRuleCandidate],
    context: &AccountRuleMatchContext,
    requested_role_scope: &str,
    transaction_type: &str,
) -> AccountRuleSelection {
    let Ok(requested_role_scope) = normalize_account_role_scope(Some(requested_role_scope)) else {
        return AccountRuleSelection::NoMatch;
    };
    let Ok(transaction_type) = normalize_transaction_type_scope(Some(transaction_type)) else {
        return AccountRuleSelection::NoMatch;
    };
    let field_values = context.contextual_prepared_field_values();
    let mut cross_field_regex_text_lower = None;
    let mut arbitration = RulePriority::new();
    for candidate in rules {
        let rule = &candidate.rule;
        if !rule.enabled || rule.account_id <= 0 {
            continue;
        }
        arbitration.consider(rule.priority, || {
            let tail = standalone_card_tail(candidate.compiled_expression.compiled());
            let matched_fields = field_values
                .iter()
                .filter(|field| {
                    !field.normalized_value.is_empty()
                        && if let Some(tail) = tail {
                            payment_field_matches_tail(field, tail)
                        } else {
                            match_compiled_account_rule_expression_prepared(
                                field,
                                &candidate.compiled_expression,
                                rule.regex_enabled,
                            )
                        }
                })
                .map(|field| field.field.to_owned())
                .collect::<Vec<_>>();
            let fallback_used = matched_fields.is_empty()
                && tail.is_none()
                && account_rule_compiled_cross_field_match(
                    &field_values,
                    &candidate.compiled_expression,
                    rule.regex_enabled,
                    &mut cross_field_regex_text_lower,
                );
            if matched_fields.is_empty() && !fallback_used {
                return None;
            }
            Some((
                AccountRuleMatch {
                    account_id: rule.account_id,
                    rule_id: rule.rule_id,
                    fallback_used,
                    matched_fields,
                    priority: rule.priority,
                    account_role_scope: requested_role_scope.clone(),
                    transaction_type_scope: transaction_type.clone(),
                },
                tail,
            ))
        });
    }
    match arbitration.finish(|(rule, _)| rule.rule_id, |(rule, _)| rule.account_id) {
        RuleVerdict::NoMatch => AccountRuleSelection::NoMatch,
        RuleVerdict::Conflict(evidence) => {
            AccountRuleSelection::Conflict(evidence.into_iter().map(|(hit, _)| hit).collect())
        }
        RuleVerdict::Unique((hit, None)) => AccountRuleSelection::Unique(hit),
        RuleVerdict::Unique((hit, Some(tail))) => {
            // A tail alone is not unique identification, even across priority bands.
            // Qualified bank/channel expressions still use normal arbitration.
            let mut evidence = Vec::new();
            for candidate in rules {
                let rule = &candidate.rule;
                if rule.enabled
                    && rule.account_id > 0
                    && rule.account_id != hit.account_id
                    && standalone_card_tail(candidate.compiled_expression.compiled()) == Some(tail)
                {
                    evidence.push(AccountRuleMatch {
                        rule_id: rule.rule_id,
                        account_id: rule.account_id,
                        priority: rule.priority,
                        ..hit.clone()
                    });
                }
            }
            if evidence.is_empty() {
                return AccountRuleSelection::Unique(hit);
            }
            evidence.push(hit);
            evidence.sort_by_key(|item| (item.priority, item.rule_id));
            AccountRuleSelection::Conflict(evidence)
        }
    }
}

#[cfg(test)]
/// 测试入口：用未编译表达式验证账户规则单字段匹配合同。
pub(super) fn match_account_rule_expression(text: &str, expr: &str, regex_enabled: bool) -> bool {
    let compiled = CandidateExpression::compile(expr, regex_enabled);
    let field = AccountRulePreparedField::new("", text.into());
    match_compiled_account_rule_expression_prepared(&field, &compiled, regex_enabled)
}

/// 在单个预处理字段上匹配已编译表达式，正则和普通表达式走不同合同。
fn match_compiled_account_rule_expression_prepared(
    field: &AccountRulePreparedField,
    expression: &CandidateExpression,
    regex_enabled: bool,
) -> bool {
    if regex_enabled {
        return expression.matches_lowercase(field.regex_text_lower());
    }
    !field.normalized_value.is_empty()
        && expression
            .evaluate(|pattern| account_rule_plain_pattern_matches_prepared(field, pattern))
}

#[cfg(test)]
/// 测试入口：直接验证账户规则 AST 节点在单字段上的匹配语义。
pub(super) fn match_account_rule_expression_node(text: &str, node: &RuleExpressionNodeDto) -> bool {
    let field = AccountRulePreparedField::new("", text.into());
    evaluate_rule_expression(node, &|pattern| {
        account_rule_plain_pattern_matches_prepared(&field, pattern)
    })
}

#[cfg(test)]
/// 测试入口：验证账户规则跨字段 fallback 是否保持 AND-only 合同。
pub(super) fn account_rule_cross_field_match(
    field_values: &[(String, String)],
    expr: &str,
    regex_enabled: bool,
) -> bool {
    let compiled = CandidateExpression::compile(expr, regex_enabled);
    let prepared = field_values
        .iter()
        .map(|(field, value)| AccountRulePreparedField::new(field, value.as_str().into()))
        .collect::<Vec<_>>();
    account_rule_compiled_cross_field_match(&prepared, &compiled, regex_enabled, &mut None)
}

/// 在单字段都未命中时执行跨字段 AND fallback，避免把 OR 表达式错误扩展到多字段拼接。
fn account_rule_compiled_cross_field_match(
    field_values: &[AccountRulePreparedField],
    expression: &CandidateExpression,
    regex_enabled: bool,
    cross_field_regex_text_lower: &mut Option<String>,
) -> bool {
    if regex_enabled {
        let combined_text_lower = cross_field_regex_text_lower.get_or_insert_with(|| {
            field_values
                .iter()
                .map(|field| field.value.as_ref())
                .filter(|value| !value.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        });
        return expression.matches_lowercase(combined_text_lower);
    }
    let compiled = expression.compiled();
    if compiled.is_empty || compiled.and_patterns.is_empty() || !compiled.or_blocks.is_empty() {
        return false;
    }
    let matches_any_field = |pattern: &String| {
        field_values
            .iter()
            .any(|field| account_rule_plain_pattern_matches_prepared(field, pattern))
    };
    !compiled.not_patterns.iter().any(&matches_any_field)
        && compiled.and_patterns.iter().all(matches_any_field)
}

#[cfg(test)]
/// 测试入口：验证普通 pattern 的完整值和 token 边界匹配。
pub(super) fn account_rule_plain_pattern_matches(text: &str, pattern: &str) -> bool {
    let field = AccountRulePreparedField::new("", text.into());
    let pattern = normalize_account_rule_match_piece(pattern);
    account_rule_plain_pattern_matches_prepared(&field, &pattern)
}

/// 对普通账户规则 pattern 执行完整值或分词匹配，防止 POS/渠道等短词命中嵌入文本。
fn account_rule_plain_pattern_matches_prepared(
    field: &AccountRulePreparedField,
    pattern: &str,
) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() || field.normalized_value.is_empty() {
        return false;
    }
    if let Some(tail) = card_tail(pattern) {
        return payment_field_matches_tail(field, tail);
    }
    if field.normalized_value == pattern {
        return true;
    }
    field
        .tokens
        .get_or_init(|| account_rule_match_tokens(&field.normalized_value))
        .iter()
        .any(|token| token == pattern)
}

fn standalone_card_tail(compiled: &CompiledRuleDto) -> Option<&str> {
    let node = compiled.expression_ast.as_ref()?;
    if !matches!(node.operator.as_str(), "OR" | "AND") || node.patterns.len() != 1 {
        return None;
    }
    let pattern = &node.patterns[0];
    card_tail(pattern.strip_prefix("regex:").unwrap_or(pattern))
}

fn card_tail(pattern: &str) -> Option<&str> {
    let digits = pattern
        .strip_prefix("尾号")
        .or_else(|| pattern.strip_prefix("****"))
        .or_else(|| pattern.strip_prefix('(')?.strip_suffix(')'))
        .or_else(|| pattern.strip_prefix('（')?.strip_suffix('）'))
        .unwrap_or(pattern)
        .trim();
    (digits.len() == 4 && digits.bytes().all(|b| b.is_ascii_digit())).then_some(digits)
}

fn payment_field_matches_tail(field: &AccountRulePreparedField, tail: &str) -> bool {
    if !matches!(
        field.field,
        FIELD_PAYMENT_METHOD | FIELD_EXPENSE_PAYMENT_METHOD | FIELD_INCOME_PAYMENT_METHOD
    ) {
        return false;
    }
    let text = &field.normalized_value;
    text == tail
        || text.match_indices(tail).any(|(start, _)| {
            let before = text[..start].trim_end();
            let after = text[start + tail.len()..].trim_start();
            (before.ends_with('(') && after.starts_with(')'))
                || (before.ends_with('（') && after.starts_with('）'))
                || ((before.ends_with("****") || before.ends_with("尾号"))
                    && !after.starts_with(|ch: char| ch.is_ascii_digit() || ch == '.'))
        })
}

fn normalize_account_rule_match_piece(value: &str) -> String {
    value.trim().to_lowercase()
}

/// 将账户规则候选文本按中英文常见分隔符拆成可精确比较的 token。
fn account_rule_match_tokens(value: &str) -> Vec<String> {
    value
        .split(|ch: char| {
            ch.is_whitespace()
                || matches!(
                    ch,
                    ',' | '，'
                        | ';'
                        | '；'
                        | ':'
                        | '：'
                        | '/'
                        | '\\'
                        | '|'
                        | '('
                        | ')'
                        | '（'
                        | '）'
                        | '['
                        | ']'
                        | '【'
                        | '】'
                        | '{'
                        | '}'
                        | '<'
                        | '>'
                        | '《'
                        | '》'
                        | '-'
                        | '_'
                        | '+'
                )
        })
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

impl AccountRuleMatchContext {
    /// 按稳定顺序借用非空字段。只有 parser 需要合并 id、label 和 tags。
    fn contextual_prepared_field_values(&self) -> Vec<AccountRulePreparedField<'_>> {
        FIELD_SCOPES
            .iter()
            .filter_map(|&field| {
                let value = match field {
                    FIELD_PARSER => {
                        let mut text = format!("{} {}", self.parser_id, self.parser_label);
                        for tag in &self.parser_tags {
                            text.push(' ');
                            text.push_str(tag);
                        }
                        Cow::Owned(text)
                    }
                    FIELD_COUNTERPARTY => Cow::Borrowed(self.counterparty.as_str()),
                    FIELD_PAYMENT_METHOD => Cow::Borrowed(self.payment_method.as_str()),
                    FIELD_DESCRIPTION => Cow::Borrowed(self.description.as_str()),
                    FIELD_EXPENSE_COUNTERPARTY => Cow::Borrowed(self.expense_counterparty.as_str()),
                    FIELD_EXPENSE_PAYMENT_METHOD => {
                        Cow::Borrowed(self.expense_payment_method.as_str())
                    }
                    FIELD_EXPENSE_DESCRIPTION => Cow::Borrowed(self.expense_description.as_str()),
                    FIELD_INCOME_COUNTERPARTY => Cow::Borrowed(self.income_counterparty.as_str()),
                    FIELD_INCOME_PAYMENT_METHOD => {
                        Cow::Borrowed(self.income_payment_method.as_str())
                    }
                    FIELD_INCOME_DESCRIPTION => Cow::Borrowed(self.income_description.as_str()),
                    FIELD_INVESTMENT_COUNTERPARTY => {
                        Cow::Borrowed(self.investment_counterparty.as_str())
                    }
                    FIELD_INVESTMENT_DESCRIPTION => {
                        Cow::Borrowed(self.investment_description.as_str())
                    }
                    _ => return None,
                };
                (!value.trim().is_empty()).then(|| AccountRulePreparedField::new(field, value))
            })
            .collect()
    }
}

impl<'a> AccountRulePreparedField<'a> {
    fn new(field: &'a str, value: Cow<'a, str>) -> Self {
        let normalized_value = normalize_account_rule_match_piece(&value);
        Self {
            field,
            value,
            normalized_value,
            tokens: OnceCell::new(),
            regex_text_lower: OnceCell::new(),
        }
    }

    /// 正则锚点需要保留首尾空白。没有空白时直接复用普通字段的小写文本。
    fn regex_text_lower(&self) -> &str {
        if self.value.trim().len() == self.value.len() {
            &self.normalized_value
        } else {
            self.regex_text_lower
                .get_or_init(|| self.value.to_lowercase())
        }
    }
}

/// 归一单值 scope，并在遇到未知值时返回可直接暴露给 API 的错误文案。
fn normalize_scope(
    value: Option<&str>,
    default_value: &str,
    allowed: &[&str],
    field: &str,
) -> Result<String, String> {
    let normalized = value
        .unwrap_or(default_value)
        .trim()
        .to_ascii_lowercase()
        .replace('-', "_");
    if normalized.is_empty() {
        return Ok(default_value.to_string());
    }
    if allowed.contains(&normalized.as_str()) {
        Ok(normalized)
    } else {
        Err(format!("unsupported {field}: {normalized}"))
    }
}

/// 解析旧版字段 scope 字符串，兼容 JSON 数组字符串和多种中英文分隔符。
fn parse_field_scope_text(text: &str) -> Vec<String> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    if text.starts_with('[') {
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(text) {
            return items.iter().map(json_value_text).collect();
        }
    }
    text.split([',', ';', '|', '，', '；'])
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn json_value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Null => String::new(),
        Value::Array(_) | Value::Object(_) => value.to_string(),
    }
}
