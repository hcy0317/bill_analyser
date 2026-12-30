// 中文导读：分类规则候选编译与选择内核，统一目标资格、表达式 fail-closed 和优先级决策。
// 维护重点：调用方只提供当前允许的分类类型；数据库读取、转账授权和结果写回仍由各 adapter 负责。

use super::CandidateExpression;
use crate::rule_priority::{RulePriority, RuleVerdict};

#[derive(Debug, Clone)]
pub struct CategoryRuleCandidateDraft {
    pub id: i64,
    pub category_id: i64,
    pub category_type: i32,
    pub main_category: String,
    pub sub_category: String,
    pub priority: i32,
    pub rule_expression: String,
    pub regex_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryRuleCandidate {
    pub id: i64,
    pub category_id: i64,
    pub category_type: i32,
    pub main_category: String,
    pub sub_category: String,
    pub priority: i32,
    pub rule_expression: String,
    pub regex_enabled: bool,
    compiled_expression: CandidateExpression,
}

impl CategoryRuleCandidate {
    pub fn compile(draft: CategoryRuleCandidateDraft) -> Option<Self> {
        let main_category = draft.main_category.trim().to_string();
        let sub_category = draft.sub_category.trim().to_string();
        if draft.category_id <= 0 || (main_category.is_empty() && sub_category.is_empty()) {
            return None;
        }

        let rule_expression = draft.rule_expression.trim().to_string();
        let compiled_expression =
            CandidateExpression::compile(&rule_expression, draft.regex_enabled);
        if compiled_expression.compiled().is_empty {
            return None;
        }

        Some(Self {
            id: draft.id,
            category_id: draft.category_id,
            category_type: draft.category_type,
            main_category,
            sub_category,
            priority: draft.priority,
            rule_expression,
            regex_enabled: draft.regex_enabled,
            compiled_expression,
        })
    }
}

pub fn select_category_rule_candidate<'a>(
    candidates: &'a [CategoryRuleCandidate],
    allowed_category_types: &[i32],
    text: &str,
) -> Option<&'a CategoryRuleCandidate> {
    match resolve_category_rule_candidates(candidates, allowed_category_types, text) {
        CategoryRuleSelection::Unique(rule) => Some(rule),
        CategoryRuleSelection::NoMatch | CategoryRuleSelection::Conflict(_) => None,
    }
}

pub enum CategoryRuleSelection<'a> {
    NoMatch,
    Unique(&'a CategoryRuleCandidate),
    Conflict(Vec<&'a CategoryRuleCandidate>),
}

/// Matching, priority and target uniqueness have one owner for every adapter.
pub fn resolve_category_rule_candidates<'a>(
    candidates: &'a [CategoryRuleCandidate],
    allowed_category_types: &[i32],
    text: &str,
) -> CategoryRuleSelection<'a> {
    if text.is_empty() || allowed_category_types.is_empty() {
        return CategoryRuleSelection::NoMatch;
    }
    let text_lower = text.to_lowercase();
    let mut arbitration = RulePriority::new();
    for candidate in candidates {
        if allowed_category_types.contains(&candidate.category_type) {
            arbitration.consider(i64::from(candidate.priority), || {
                candidate
                    .compiled_expression
                    .matches_lowercase(&text_lower)
                    .then_some(candidate)
            });
        }
    }
    match arbitration.finish(
        |rule| rule.id,
        |rule| (rule.category_id, rule.category_type),
    ) {
        RuleVerdict::NoMatch => CategoryRuleSelection::NoMatch,
        RuleVerdict::Unique(rule) => CategoryRuleSelection::Unique(rule),
        RuleVerdict::Conflict(evidence) => CategoryRuleSelection::Conflict(evidence),
    }
}
