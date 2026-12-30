// 中文导读：分类规则表达式匹配器，负责 AST、普通关键词和正则表达式的命中判断。
// 维护重点：保持大小写、正则缓存和 NOT/AND/OR 语义稳定，避免影响导入与规则中心。

use std::{
    collections::HashMap,
    hash::BuildHasher,
    sync::{Arc, OnceLock, RwLock},
};

use regex::Regex;

use super::types::{CompiledRuleDto, RuleExpressionNodeDto};

const RULE_REGEX_CACHE_LIMIT: usize = 1024;
static RULE_REGEX_CACHE: OnceLock<RwLock<RuleRegexCache>> = OnceLock::new();

/// Only the parser can supply a candidate's AST. Public, mutable DTOs still
/// require validation at each call to `match_compiled_rule_lowercase_text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CandidateExpression(CompiledRuleDto);

impl CandidateExpression {
    pub(crate) fn compile(expression: &str, regex_enabled: bool) -> Self {
        Self(super::compile_rule_expression(expression, regex_enabled))
    }

    pub(crate) fn compiled(&self) -> &CompiledRuleDto {
        &self.0
    }

    pub(crate) fn evaluate(&self, matches_pattern: impl Fn(&str) -> bool) -> bool {
        self.0
            .expression_ast
            .as_ref()
            .is_some_and(|ast| evaluate_valid_rule_expression(ast, &matches_pattern))
    }

    pub(crate) fn matches_lowercase(&self, text: &str) -> bool {
        !text.is_empty() && self.evaluate(|pattern| match_rule_pattern(text, pattern))
    }
}

/// 匹配已编译分类规则，外层负责大小写归一和空表达式 fail closed。
pub fn match_compiled_rule(text: &str, compiled: &CompiledRuleDto) -> bool {
    if compiled.is_empty || text.is_empty() {
        return false;
    }

    let text_lower = text.to_lowercase();
    match_compiled_rule_lowercase_text(&text_lower, compiled)
}

/// 在已转小写文本上匹配 compiled 结构，优先使用 AST，缺失时保留旧字段语义。
pub fn match_compiled_rule_lowercase_text(text_lower: &str, compiled: &CompiledRuleDto) -> bool {
    if compiled.is_empty || text_lower.is_empty() {
        return false;
    }

    if let Some(expression_ast) = &compiled.expression_ast {
        return evaluate_rule_expression(expression_ast, &|pattern| {
            match_rule_pattern(text_lower, pattern)
        });
    }

    if !compiled
        .not_patterns
        .iter()
        .chain(&compiled.and_patterns)
        .chain(compiled.or_blocks.iter().flatten())
        .all(|pattern| rule_pattern_is_valid(pattern))
    {
        return false;
    }

    if compiled
        .not_patterns
        .iter()
        .any(|pattern| match_rule_pattern(text_lower, pattern))
    {
        return false;
    }

    if compiled
        .and_patterns
        .iter()
        .any(|pattern| !match_rule_pattern(text_lower, pattern))
    {
        return false;
    }

    if !compiled.or_blocks.is_empty() {
        return compiled.or_blocks.iter().all(|block| {
            block
                .iter()
                .any(|pattern| match_rule_pattern(text_lower, pattern))
        });
    }

    !compiled.and_patterns.is_empty() || !compiled.not_patterns.is_empty()
}

/// 在布尔求值前检查有效 AST 中所有正则，避免非法正则被 NOT 或 OR 掩盖。
pub(super) fn rule_expression_is_valid(node: &RuleExpressionNodeDto) -> bool {
    match node.kind.as_str() {
        "all" | "any" => node.children.iter().all(rule_expression_is_valid),
        "not" if node.children.len() == 1 => rule_expression_is_valid(&node.children[0]),
        "clause" if matches!(node.operator.as_str(), "OR" | "AND" | "NOT") => node
            .patterns
            .iter()
            .all(|pattern| rule_pattern_is_valid(pattern)),
        _ => true,
    }
}

fn rule_pattern_is_valid(pattern: &str) -> bool {
    pattern.strip_prefix("regex:").is_none_or(|regex_pattern| {
        regex_pattern_is_plain_literal(regex_pattern) || cached_rule_regex(regex_pattern).is_some()
    })
}

/// 按既有顺序短路求值规则 AST，单个 pattern 的匹配由调用方决定。
pub(crate) fn evaluate_rule_expression(
    node: &RuleExpressionNodeDto,
    matches_pattern: &impl Fn(&str) -> bool,
) -> bool {
    rule_expression_is_valid(node) && evaluate_valid_rule_expression(node, matches_pattern)
}

fn evaluate_valid_rule_expression(
    node: &RuleExpressionNodeDto,
    matches_pattern: &impl Fn(&str) -> bool,
) -> bool {
    match node.kind.as_str() {
        "all" => {
            !node.children.is_empty()
                && node
                    .children
                    .iter()
                    .all(|child| evaluate_valid_rule_expression(child, matches_pattern))
        }
        "any" => node
            .children
            .iter()
            .any(|child| evaluate_valid_rule_expression(child, matches_pattern)),
        "not" => {
            node.children.len() == 1
                && !evaluate_valid_rule_expression(&node.children[0], matches_pattern)
        }
        "clause" if node.operator == "OR" => {
            node.patterns.iter().any(|pattern| matches_pattern(pattern))
        }
        "clause" if node.operator == "AND" => {
            !node.patterns.is_empty()
                && node.patterns.iter().all(|pattern| matches_pattern(pattern))
        }
        "clause" if node.operator == "NOT" => {
            !node.patterns.iter().any(|pattern| matches_pattern(pattern))
        }
        _ => false,
    }
}

/// 匹配单个 pattern，正则 pattern 使用缓存并对不可编译正则 fail closed。
fn match_rule_pattern(text_lower: &str, pattern: &str) -> bool {
    if let Some(regex_pattern) = pattern.strip_prefix("regex:") {
        if regex_pattern_is_plain_literal(regex_pattern) {
            return plain_regex_literal_matches(text_lower, regex_pattern);
        }
        return cached_rule_regex(regex_pattern).is_some_and(|regex| regex.is_match(text_lower));
    }
    text_lower.contains(pattern)
}

/// 对没有正则元字符的 `regex:` pattern 走普通 contains，避免无意义正则编译。
fn plain_regex_literal_matches(text_lower: &str, pattern: &str) -> bool {
    text_lower.contains(&pattern.to_lowercase())
}

/// 判断 regex pattern 是否只是普通字面量，用于正则匹配的快速路径。
fn regex_pattern_is_plain_literal(pattern: &str) -> bool {
    !pattern.is_empty()
        && !pattern.chars().any(|ch| {
            matches!(
                ch,
                '\\' | '.' | '+' | '*' | '?' | '^' | '$' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
            )
        })
}

#[derive(Default)]
struct RuleRegexCache {
    entries: HashMap<Arc<str>, Option<Arc<Regex>>>,
    slots: Vec<Arc<str>>,
    eviction_sequence: u64,
}

impl RuleRegexCache {
    fn insert(&mut self, pattern: &str, compiled: Option<Arc<Regex>>) {
        // Another thread may have compiled the pattern while we were unlocked.
        if self.entries.contains_key(pattern) {
            return;
        }
        let key: Arc<str> = pattern.into();
        if self.slots.len() == RULE_REGEX_CACHE_LIMIT {
            // FIFO thrashes on cyclic scans just over capacity. Hashing the
            // pattern itself would pin colliding hot patterns to the same slot.
            self.eviction_sequence = self.eviction_sequence.wrapping_add(1);
            let slot = self.entries.hasher().hash_one(self.eviction_sequence) as usize
                % RULE_REGEX_CACHE_LIMIT;
            self.entries.remove(&self.slots[slot]);
            self.slots[slot] = key.clone();
        } else {
            self.slots.push(key.clone());
        }
        self.entries.insert(key, compiled);
    }
}

/// Share the compiled regex and its search pool across matches. Negative
/// entries count toward the same limit. Never hold a lock while matching.
fn cached_rule_regex(pattern: &str) -> Option<Arc<Regex>> {
    let cache = RULE_REGEX_CACHE.get_or_init(RwLock::default);
    if let Ok(reader) = cache.read() {
        if let Some(regex) = reader.entries.get(pattern) {
            return regex.clone();
        }
    }

    let compiled = regex::RegexBuilder::new(pattern)
        .case_insensitive(true)
        .build()
        .ok()
        .map(Arc::new);
    if let Ok(mut writer) = cache.write() {
        writer.insert(pattern, compiled.clone());
    }
    compiled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_or_overflowing_inserts_never_flush_the_cache() {
        let mut cache = RuleRegexCache::default();
        for n in 0..RULE_REGEX_CACHE_LIMIT {
            cache.insert(&format!("pattern-{n}"), None);
        }
        cache.insert("pattern-0", None);
        assert_eq!(cache.eviction_sequence, 0);
        assert_eq!(cache.slots.len(), RULE_REGEX_CACHE_LIMIT);
        assert_eq!(cache.entries.len(), RULE_REGEX_CACHE_LIMIT);
        cache.eviction_sequence = u64::MAX - 1;
        for n in 0..64 {
            let pattern = format!("overflow-{n}");
            let sequence = (u64::MAX - 1).wrapping_add(n + 1);
            let slot = cache.entries.hasher().hash_one(sequence) as usize % RULE_REGEX_CACHE_LIMIT;
            let victim = cache.slots[slot].clone();
            cache.insert(&pattern, None);
            // A concurrent duplicate must not advance the replacement sequence.
            cache.insert(&pattern, None);
            assert_eq!(cache.eviction_sequence, sequence);
            assert_eq!(cache.slots[slot].as_ref(), pattern);
            assert!(!cache.entries.contains_key(&victim));
            assert!(cache.entries.contains_key(pattern.as_str()));
            assert_eq!(cache.entries.len(), RULE_REGEX_CACHE_LIMIT);
        }
        assert!(cache
            .slots
            .iter()
            .all(|key| cache.entries.contains_key(key)));
    }

    #[test]
    fn regex_cache_bounds_both_valid_and_invalid_patterns() {
        for prefix in ["^", "["] {
            for n in 0..=RULE_REGEX_CACHE_LIMIT {
                assert_eq!(
                    cached_rule_regex(&format!("{prefix}{n}")).is_some(),
                    prefix == "^"
                );
                assert!(
                    RULE_REGEX_CACHE
                        .get()
                        .unwrap()
                        .read()
                        .unwrap()
                        .entries
                        .len()
                        <= RULE_REGEX_CACHE_LIMIT
                );
            }
        }
        assert!(cached_rule_regex("^ok$").unwrap().is_match("OK"));
        assert!(cached_rule_regex("[").is_none());
    }
}
