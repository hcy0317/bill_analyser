import { describe, expect, test, jest } from '@jest/globals';
import { mountWithHostRenderer, type HostNode } from '../../helpers/hostRenderer';
import Preview from '@/components/common/RegistrationPresetPreview.vue';
jest.mock('@/locales/helpers', () => ({ useI18n: () => ({ tt: (key: string) => key }) }));
const plain = { name: '现金', icon: '1', color: '000000', rules: [] };
const rule = { name: 'wechat-rule', expression: 'OR={微信支付,财付通}', priority: 100 };
const defaults = { version: 'standard_daily_v1', baseAccounts: [plain], accounts: [{ ...plain, name: '微信', rules: [rule] }], categories: [{ ...plain, name: '餐饮', type: 3, rules: [rule], subCategories: [plain, { ...plain, name: '外卖', rules: [rule] }] }] };
function text(node: HostNode): string { return node.text + node.children.map(text).join(' '); }
describe('registration preview renders authoritative rules without writing data', () => {
    test.each([['accounts', false], ['accounts', true], ['categories', false], ['categories', true]])('%s selected=%s', (kind, enabled) => {
        const view = mountWithHostRenderer(Preview, { defaults, kind, enabled }, ['ItemIcon']);
        try {
            const rendered = text(view.root);
            expect(rendered).toContain(kind === 'accounts' ? enabled ? '微信' : '现金' : '餐饮');
            if (kind === 'categories' || enabled) expect(rendered).toContain(rule.expression);
            if (kind === 'categories') expect(rendered).toContain('No keyword rule; choose this category manually.');
        } finally { view.app.unmount(); }
    });
});
