import { describe, expect, jest, test } from '@jest/globals';

import type { RuleExpressionDisplayGroup } from '@/views/desktop/pairingcenter/components/ruleExpressionDisplay.ts';

const { createSSRApp, defineComponent, h } = require('vue');
const { renderToString } = require('vue/server-renderer');
const RuleExpressionDisplay = require('@/views/desktop/pairingcenter/components/RuleExpressionDisplay.vue').default;
const groups: RuleExpressionDisplayGroup[] = [
    { clauses: [{ label: 'OR', operator: 'OR', negated: false, terms: ['早餐'] }] },
    { clauses: [
        { label: 'AND', operator: 'AND', negated: false, terms: ['消费'] },
        {
            connectorLabel: '+', openParenLabel: '(', closeParenLabel: ')',
            label: 'NOT', operator: 'NOT', negated: true,
            terms: ['退款', '退货', '撤销', '冲正', '返现', '优惠'],
        },
    ] },
];

async function render(expandedClauseKeys: string[], maxCollapsedTerms?: number) {
    const update = jest.fn<(keys: string[]) => void>();
    const clicks: Array<() => void> = [];
    const app = createSSRApp(RuleExpressionDisplay, {
        ruleId: 42, groups, expandedClauseKeys, maxCollapsedTerms,
        'onUpdate:expandedClauseKeys': update,
    });
    app.component('v-chip', defineComponent({
        setup(_: unknown, { attrs, slots }: { attrs: { onClick?: () => void }; slots: { default?: () => unknown } }) {
            if (attrs.onClick) clicks.push(attrs.onClick);
            return () => h('span', slots.default?.());
        },
    }));
    const html: string = await renderToString(app);
    return { html, clicks, update };
}

describe('RuleExpressionDisplay', () => {
    test('renders grouped operators and expands only the selected clause beyond four terms', async () => {
        const keys = ['41:1:1'];
        const { html, clicks, update } = await render(keys);
        expect(html.match(/rule-expression-line/g)).toHaveLength(2);
        expect(html.replace(/<[^>]*>/g, '').replace(/\s/g, '')).toBe('OR早餐AND消费+(NOT退款退货撤销冲正+2)');
        expect(html).toContain('color="warning"');
        expect(html).toContain('title="冲正"');
        expect(clicks).toHaveLength(1);
        clicks[0]!();
        expect(update).toHaveBeenCalledWith(['41:1:1', '42:1:1']);
        expect(keys).toEqual(['41:1:1']);

        const expanded = await render(update.mock.calls[0]![0]);
        expect(expanded.html).toContain('title="返现"');
        expect(expanded.html).toContain('title="优惠"');
        expect(expanded.html).not.toContain('rule-expression-more');
        expect(expanded.clicks).toHaveLength(0);
    });

    test('honors a custom limit and removes only the current key if expanded before click delivery', async () => {
        const keys = ['42:0:0'];
        const { html, clicks, update } = await render(keys, 1);
        expect(html).toContain('+5');
        expect(html).not.toContain('退货');
        // The parent can update the shared key list before Vue patches the old chip.
        keys.push('42:1:1');
        clicks[0]!();
        expect(update).toHaveBeenCalledWith(['42:0:0']);
        expect(keys).toEqual(['42:0:0', '42:1:1']);
    });
});
