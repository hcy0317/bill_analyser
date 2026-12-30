import { describe, expect, test } from '@jest/globals';
import { createAccountRuleEditDraft, buildAccountRuleEditPatch } from '@/components/common/accountRuleEditing.ts';
import { normalizeAccountRuleItem } from '@/models/account_rule.ts';

function createRule(overrides: Record<string, unknown> = {}) {
    return normalizeAccountRuleItem({
        id: 1,
        account_id: 12,
        name: 'Existing rule',
        priority: 100,
        rule_expression: 'OR={alpha}',
        regex_enabled: true,
        enabled: true,
        ...overrides,
    });
}

describe('account rule editing', () => {
    test('returns null for a valid unchanged form with an independent frozen baseline', () => {
        const { form, baseline } = createAccountRuleEditDraft(createRule());
        expect(form).toEqual(baseline);
        expect(form).not.toBe(baseline);
        expect(Object.isFrozen(baseline)).toBe(true);
        expect(buildAccountRuleEditPatch(form, baseline, 'fallback')).toBeNull();
        form.priority = 0;
        expect(baseline.priority).toBe(100);
        expect(buildAccountRuleEditPatch(form, baseline, 'fallback')).toEqual({ priority: 0 });
    });

    test('initial canonical display does not rewrite persisted composite expression', () => {
        const rule = createRule({ rule_expression: ' or={alpha, alpha} + and={beta} ' });
        const { form, baseline } = createAccountRuleEditDraft(rule);
        expect(form.ruleExpression).toBe('OR={alpha}+AND={beta}');
        expect(baseline.ruleExpression).toBe(form.ruleExpression);
        expect(rule.ruleExpression).toBe(' or={alpha, alpha} + and={beta} ');
        expect(buildAccountRuleEditPatch(form, baseline, 'fallback')).toBeNull();
        form.priority = 9;
        const patch = buildAccountRuleEditPatch(form, baseline, 'fallback');
        expect(patch).toEqual({ priority: 9 });
        expect({ rule_expression: rule.ruleExpression, enabled: false, ...patch }).toEqual({
            rule_expression: rule.ruleExpression,
            enabled: false,
            priority: 9,
        });
    });

    test('preserves nonblank stored composite syntax that serializes empty', () => {
        const rule = createRule({ rule_expression: 'OR={}' });
        const { form, baseline } = createAccountRuleEditDraft(rule);
        expect(form.ruleExpression).toBe('OR={}');
        expect(baseline.ruleExpression).toBe('OR={}');
        expect(buildAccountRuleEditPatch(form, baseline, 'fallback')).toBeNull();
        form.priority = 9;
        expect(buildAccountRuleEditPatch(form, baseline, 'fallback')).toEqual({ priority: 9 });
        form.ruleExpression = 'OR={edited}';
        expect(buildAccountRuleEditPatch(form, baseline, 'fallback')).toEqual({
            priority: 9, rule_expression: 'OR={edited}',
        });
    });

    test('preserves unsupported mixed expressions verbatim until edited explicitly', () => {
        const raw = '  alpha+OR={beta}  ';
        const { form, baseline } = createAccountRuleEditDraft(createRule({ rule_expression: raw }));
        expect(form.ruleExpression).toBe(raw);
        expect(baseline.ruleExpression).toBe(raw);
        expect(buildAccountRuleEditPatch(form, baseline, 'fallback')).toBeNull();
        form.ruleExpression = ' OR={beta} ';
        expect(buildAccountRuleEditPatch(form, baseline, 'fallback')).toEqual({ rule_expression: 'OR={beta}' });
    });

    test.each(['', '   ', 'Existing rule'])('independent name input preserves unchanged names: %j', (name) => {
        const { form, baseline } = createAccountRuleEditDraft(createRule({ name }));
        form.ruleExpression = 'OR={new}';
        expect(buildAccountRuleEditPatch(form, baseline, 'OR={new}')).toEqual({ rule_expression: 'OR={new}' });
    });

    test('clearing a name equal to its fallback is a no-op', () => {
        const { form, baseline } = createAccountRuleEditDraft(createRule({ name: 'generated' }));
        form.name = '';
        expect(buildAccountRuleEditPatch(form, baseline, 'generated')).toBeNull();
    });

    test('clearing a name equal to its fallback preserves other edits only', () => {
        const { form, baseline } = createAccountRuleEditDraft(createRule({ name: 'generated' }));
        form.name = '   ';
        form.priority = 9;
        expect(buildAccountRuleEditPatch(form, baseline, 'generated')).toEqual({ priority: 9 });
    });

    test('clearing a name sends a different fallback compared to the exact baseline', () => {
        const { form, baseline } = createAccountRuleEditDraft(createRule({ name: ' generated ' }));
        form.name = '';
        expect(buildAccountRuleEditPatch(form, baseline, 'generated')).toEqual({ name: 'generated' });
    });

    test('only includes normalized changes, including zero and false', () => {
        const { form, baseline } = createAccountRuleEditDraft(createRule());
        form.accountId = ' 012 ';
        form.name = ' Existing rule ';
        form.ruleExpression = ' OR={alpha} ';
        expect(buildAccountRuleEditPatch(form, baseline, 'fallback')).toBeNull();
        form.accountId = '15';
        form.name = ' Updated name ';
        form.priority = 0;
        form.regexEnabled = false;
        form.enabled = false;
        expect(buildAccountRuleEditPatch(form, baseline, 'fallback')).toEqual({
            account_id: 15,
            name: 'Updated name',
            priority: 0,
            regex_enabled: false,
            enabled: false,
        });
        form.name = '';
        expect(buildAccountRuleEditPatch(form, baseline, 'generated')).toHaveProperty('name', 'generated');
    });

    test('scoped override seeds both form and baseline without writing account id', () => {
        const { form, baseline } = createAccountRuleEditDraft(createRule(), '15');
        expect(form.accountId).toBe('15');
        expect(baseline.accountId).toBe('15');
        form.enabled = false;
        expect(buildAccountRuleEditPatch(form, baseline, 'fallback')).toEqual({ enabled: false });
    });

    test('validates current form but allows repairing an invalid legacy baseline', () => {
        const { form, baseline } = createAccountRuleEditDraft(createRule({ account_id: 0, rule_expression: '' }));
        expect(() => buildAccountRuleEditPatch(form, baseline, 'fallback')).toThrow('Account is required');
        form.accountId = '12';
        expect(() => buildAccountRuleEditPatch(form, baseline, 'fallback')).toThrow('Expression is required');
        form.ruleExpression = 'OR={new}';
        expect(buildAccountRuleEditPatch(form, baseline, 'fallback')).toEqual({ account_id: 12, rule_expression: 'OR={new}' });
    });

    test('normalizes nonfinite priority and allows a valid current value to repair legacy input', () => {
        const { form, baseline } = createAccountRuleEditDraft({ ...createRule(), priority: Number.NaN });
        expect(buildAccountRuleEditPatch(form, baseline, 'fallback')).toBeNull();
        form.priority = 75;
        expect(buildAccountRuleEditPatch(form, baseline, 'fallback')).toEqual({ priority: 75 });
    });
});
