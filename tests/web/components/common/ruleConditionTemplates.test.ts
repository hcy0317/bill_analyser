import { describe, expect, test } from '@jest/globals';
import { applyRuleTemplatePreview, loadRuleTemplates, normalizeTemplate, previewRuleTemplate, saveRuleTemplates, templateStorageKey } from '@/components/common/ruleConditionTemplates.ts';
import type { CategoryRuleItem } from '@/lib/services/categoryRuleEdits.ts';

const template = { name: '退款排除', expression: 'NOT={退款,a.b}', mode: 'literal' as const };
function rule(id: number, expression: string, regex = false, version: number | undefined = 3): CategoryRuleItem {
    return { id, version, name: 'test', category_id: 1, category_name: null, sub_category_name: null,
        priority: 1, rule_expression: expression, regex_enabled: regex, enabled: true, applied_count: 0 };
}

describe('rule condition templates', () => {
    test('saves named template in user-specific local storage', () => {
        const data = new Map<string, string>();
        const storage = { getItem: (key: string) => data.get(key) ?? null, setItem: (key: string, value: string) => { data.set(key, value); } };
        expect(templateStorageKey(undefined)).toBeNull();
        const key = templateStorageKey(1)!;
        saveRuleTemplates(storage, key, [template]);
        expect(loadRuleTemplates(storage, key)).toEqual([template]);
        expect(loadRuleTemplates(storage, templateStorageKey(2)!)).toEqual([]);
        const legacy = { name: template.name, mode: 'literal', operator: 'NOT', terms: ['退款', ' 退款 ', '', 'a.b'] };
        storage.setItem(key, JSON.stringify([legacy]));
        expect(loadRuleTemplates(storage, key)).toEqual([template]);
        expect(normalizeTemplate({ ...legacy, terms: ['regex:foo'] })).toBeNull();
        expect(normalizeTemplate({ ...template, expression: 'OR={foo}+NOT={regex:foo}' })).toBeNull();
        expect(normalizeTemplate(null)).toBeNull();
        expect(normalizeTemplate({ ...template, mode: 'other' })).toBeNull();
        storage.setItem(key, '{}');
        expect(() => loadRuleTemplates(storage, key)).toThrow();
    });
    test('preserves OR grouping and mode, escapes literal terms in regex targets', () => {
        const rows = previewRuleTemplate([rule(1, 'OR={a}/OR={b}'), rule(2, 'OR={a}', true)], template);
        expect(rows[0]?.patch).toEqual({ expected_version: 3, rule_expression: '(OR={a}/OR={b})+NOT={退款,a.b}' });
        expect(rows[1]?.patch).toEqual({ expected_version: 3, rule_expression: '(OR={a})+NOT={退款,a\\\\.b}' });
    });
    test('groups both sides of an append, including separate editor expressions and regex literals', () => {
        const composite = { ...template, expression: 'OR={a.b}|AND={c,d}+NOT={退款}' };
        expect(normalizeTemplate(composite)).toEqual(composite);
        const rows = previewRuleTemplate([rule(1, 'OR={x}|OR={y}'), rule(2, 'OR={z}', true)], composite);
        expect(rows[0]?.patch).toEqual({ expected_version: 3, rule_expression: '(OR={x}/OR={y})+(OR={a.b}/AND={c,d}+NOT={退款})' });
        expect(rows[1]?.patch?.rule_expression).toBe('(OR={z})+(OR={a\\\\.b}/AND={c,d}+NOT={退款})');
        expect(normalizeTemplate({ ...template, expression: 'OR={x}+' })).toBeNull();
        expect(normalizeTemplate({ ...template, expression: 'REGEX={x}' })).toBeNull();
    });
    test('skips incompatible or ambiguous expressions and missing versions', () => {
        const rows = previewRuleTemplate([rule(1, 'OR={a}|'), rule(2, 'REGEX={a}'), rule(3, 'legacy'), { ...rule(4, 'OR={a}'), version: undefined }], template);
        expect(rows.every(row => !row.patch && row.reason)).toBe(true);
        expect(previewRuleTemplate([rule(1, 'OR={a}')], { ...template, mode: 'regex' })[0]?.reason).toBeTruthy();
    });
    test('reports partial failure and version conflict without retrying, skips ineligible rows', async () => {
        const rows = previewRuleTemplate([rule(1, 'OR={a}'), rule(2, 'OR={b}'), rule(3, 'OR={c}'), rule(4, 'raw')], template);
        const written: number[] = [];
        const results = await applyRuleTemplatePreview(rows, async id => {
            written.push(id);
            if (id === 2) throw new Error('conflict');
            if (id === 3) throw new Error('failed');
        }, error => ({ conflict: String(error).includes('conflict'), message: String(error) }), () => true);
        expect(written).toEqual([1, 2, 3]);
        expect(results.map(result => result.status)).toEqual(['saved', 'conflict', 'failed', 'skipped']);
        expect((await applyRuleTemplatePreview(rows, async () => { throw Error('unexpected'); }, () => ({ conflict: false, message: '' }), () => false)).map(r => r.status)).toEqual(['skipped', 'skipped', 'skipped', 'skipped']);
    });
});
