// 中文导读：核心业务合同层，负责把金额、时间、分类、导入、匹配、预算、统计等规则从 HTTP/DB 细节中隔离。
// 维护重点：在这里记录跨路由复用的业务不变式，避免 handler 或 repository 重复推导。
// 不变式：金额单位、用户可见类型和API payload 在进入或离开本层时必须显式转换。

mod canonicalize;
mod matching;
mod parser;
mod selection;
mod terms;
#[cfg(test)]
mod tests;
mod types;

pub use canonicalize::canonicalize_or_only_rule_expression;
#[cfg(test)]
pub(crate) use matching::evaluate_rule_expression;
pub(crate) use matching::CandidateExpression;
pub use matching::{match_compiled_rule, match_compiled_rule_lowercase_text};
pub use parser::{compile_new_rule_expression, compile_rule_expression};
pub use selection::{
    resolve_category_rule_candidates, select_category_rule_candidate, CategoryRuleCandidate,
    CategoryRuleCandidateDraft, CategoryRuleSelection,
};
pub use terms::escape_rule_expression_term;
pub use types::{CompiledRuleDto, RuleExpressionNodeDto};

/// 直接编译并匹配分类规则表达式，适用于单次规则测试和低频调用。
pub fn match_rule_expression(text: &str, expr: &str, regex_enabled: bool) -> bool {
    let compiled = compile_rule_expression(expr, regex_enabled);
    match_compiled_rule(text, &compiled)
}
