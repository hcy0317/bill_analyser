import { normalizeRuleTerms, escapeCompositeTerm, parseExpression, serializeForFormat, type RuleClause } from './keywordExpression.ts';
import { isCategoryRuleVersion, type CategoryRuleItem, type VersionedCategoryRulePatch } from '@/lib/services/categoryRuleEdits.ts';

export interface RuleConditionTemplate {
    name: string;
    expression: string;
    mode: 'literal' | 'regex';
}

export interface RuleTemplatePreview {
    id: number;
    name: string;
    before: string;
    regex: boolean;
    patch?: VersionedCategoryRulePatch;
    reason?: string;
}

export function templateStorageKey(userId: number | undefined): string | null {
    return isCategoryRuleVersion(userId) ? 'bill-analyser:rule-condition-templates:v1:' + userId : null;
}

export function normalizeTemplate(value: unknown): RuleConditionTemplate | null {
    if (!value || typeof value !== 'object') return null;
    const t = value as Partial<RuleConditionTemplate> & { operator?: string; terms?: unknown[] };
    if (typeof t.name !== 'string' || !t.name.trim() || (t.mode !== 'literal' && t.mode !== 'regex')) return null;
    let expression = t.expression;
    // Read single-clause templates stored before the shared editor was introduced.
    if (expression === undefined && ['OR', 'AND', 'NOT'].includes(t.operator ?? '')
        && Array.isArray(t.terms) && t.terms.every(term => typeof term === 'string')) {
        expression = t.operator + '={' + normalizeRuleTerms(t.terms).map(escapeCompositeTerm).join(',') + '}';
    }
    if (typeof expression !== 'string' || !templateClauses(expression, t.mode)) return null;
    return { name: t.name.trim(), mode: t.mode, expression };
}

export function loadRuleTemplates(storage: Pick<Storage, 'getItem'>, key: string): RuleConditionTemplate[] {
    const raw: unknown = JSON.parse(storage.getItem(key) ?? '[]');
    if (!Array.isArray(raw)) throw new Error('模板存储格式无效');
    return raw.map(normalizeTemplate).filter((t): t is RuleConditionTemplate => t !== null);
}

export function saveRuleTemplates(storage: Pick<Storage, 'setItem'>, key: string, templates: RuleConditionTemplate[]): void {
    storage.setItem(key, JSON.stringify(templates));
}

// Only losslessly round-trippable structured expressions are eligible. The editor parser
// may repair historical syntax; exact equality prevents applying those repairs silently.
function structuredClauses(expression: string): RuleClause[] | null {
    const parsed = parseExpression(expression);
    if (parsed.sourceFormat !== 'composite' || parsed.errorKey) return null;
    const serialized = serializeForFormat(parsed.clauses, 'composite');
    return !serialized.errorKey && serialized.expression === expression ? parsed.clauses : null;
}

export function templateClauses(expression: string, mode: RuleConditionTemplate['mode']): RuleClause[] | null {
    const clauses = structuredClauses(expression);
    if (mode === 'literal' && clauses?.some(clause => clause.terms.some(term => term.toLowerCase().startsWith('regex:')))) return null;
    return clauses;
}

// The editor writes top-level OR as | and nested OR as /. Never replace delimiters inside terms.
function nestedExpression(clauses: RuleClause[], escapeRegex = false): string {
    return serializeForFormat(clauses.map(clause => ({
        ...clause, startsExpression: false,
        terms: escapeRegex ? clause.terms.map(literalRegex) : clause.terms,
    })), 'composite').expression;
}

function literalRegex(term: string): string {
    return [...term.toLowerCase()].map(char => '\\.*+?^$()[]{}|'.includes(char) ? '\\' + char : char).join('');
}

export function previewRuleTemplate(rules: readonly CategoryRuleItem[], template: RuleConditionTemplate): RuleTemplatePreview[] {
    const additions = templateClauses(template.expression, template.mode);
    return rules.map(rule => {
        const row: RuleTemplatePreview = { id: rule.id, name: rule.name, before: rule.rule_expression, regex: rule.regex_enabled };
        if (!isCategoryRuleVersion(rule.version)) return { ...row, reason: '缺少规则版本，请刷新' };
        const original = structuredClauses(row.before);
        if (!original) return { ...row, reason: '非规范结构化表达式，请先人工检查' };
        if (template.mode === 'regex' && !rule.regex_enabled) return { ...row, reason: '正则模板不能应用于字面规则' };
        if (!additions) return { ...row, reason: '追加表达式无法安全解析' };
        const extra = nestedExpression(additions, template.mode === 'literal' && rule.regex_enabled);
        const expression = `(${nestedExpression(original)})+${additions.length > 1 ? `(${extra})` : extra}`;
        if (!structuredClauses(expression)) return { ...row, reason: '追加表达式无法安全解析' };
        return { ...row, patch: { expected_version: rule.version, rule_expression: expression } };
    });
}

export interface RuleTemplateResult { id: number; status: 'saved' | 'failed' | 'conflict' | 'skipped'; message?: string }

export async function applyRuleTemplatePreview(
    preview: readonly RuleTemplatePreview[],
    update: (id: number, patch: VersionedCategoryRulePatch) => Promise<void>,
    describeError: (error: unknown) => { conflict: boolean; message: string },
    isCurrentUser: () => boolean,
): Promise<RuleTemplateResult[]> {
    const results: RuleTemplateResult[] = [];
    for (const row of preview) {
        if (!row.patch || !isCurrentUser()) {
            results.push({ id: row.id, status: 'skipped', message: row.reason ?? '用户已切换' });
            continue;
        }
        try {
            await update(row.id, row.patch);
            results.push({ id: row.id, status: 'saved' });
        } catch (error) {
            const detail = describeError(error);
            results.push({ id: row.id, status: detail.conflict ? 'conflict' : 'failed', message: detail.message });
        }
    }
    return results;
}
