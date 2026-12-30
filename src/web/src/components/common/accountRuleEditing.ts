import {
    accountRuleToForm,
    buildAccountRulePayload,
    type AccountRuleForm,
    type AccountRuleItem,
    type AccountRulePayload,
} from '@/models/account_rule.ts';
import { normalizeRuleExpressionForEditing } from './keywordExpression.ts';

export function createAccountRuleEditDraft(rule: AccountRuleItem, accountIdOverride?: string): {
    form: AccountRuleForm;
    baseline: Readonly<AccountRuleForm>;
} {
    const form = accountRuleToForm(rule);
    if (accountIdOverride !== undefined) {
        form.accountId = accountIdOverride;
    }

    // Match the builder's initial composite display without modifying the stored expression.
    form.ruleExpression = normalizeRuleExpressionForEditing(form.ruleExpression);

    return { form, baseline: Object.freeze({ ...form }) };
}

export function buildAccountRuleEditPatch(
    form: AccountRuleForm,
    baseline: Readonly<AccountRuleForm>,
    fallbackName: string,
): Partial<AccountRulePayload> | null {
    const payload = buildAccountRulePayload(form, fallbackName);
    const patch: Partial<AccountRulePayload> = {};

    // Compare normalized inputs independently: the baseline may contain legacy invalid values.
    if (payload.account_id !== Number.parseInt(String(baseline.accountId || ''), 10)) {
        patch.account_id = payload.account_id;
    }
    // A generated fallback is not a name edit unless the input and resulting name both changed.
    if (String(form.name || '').trim() !== String(baseline.name || '').trim() && payload.name !== baseline.name) {
        patch.name = payload.name;
    }
    const baselinePriority = Number(baseline.priority);
    if (payload.priority !== (Number.isFinite(baselinePriority) ? baselinePriority : 100)) {
        patch.priority = payload.priority;
    }
    if (payload.rule_expression !== String(baseline.ruleExpression || '').trim()) {
        patch.rule_expression = payload.rule_expression;
    }
    if (payload.regex_enabled !== !!baseline.regexEnabled) {
        patch.regex_enabled = payload.regex_enabled;
    }
    if (payload.enabled !== !!baseline.enabled) {
        patch.enabled = payload.enabled;
    }

    return Object.keys(patch).length > 0 ? patch : null;
}
