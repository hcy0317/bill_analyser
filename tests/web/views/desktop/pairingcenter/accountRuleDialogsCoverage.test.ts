/* eslint-disable @typescript-eslint/no-explicit-any */
import { describe, expect, jest, test } from '@jest/globals';
import { collectHostCallbacks, mountWithHostRenderer } from '../../../helpers/hostRenderer';

const actualVue = jest.requireActual('vue') as any;

jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({ tt: (key: string) => key }),
}));
jest.mock('@/components/common/CategoryRuleBuilderFields.vue', () => {
    const { defineComponent, h } = jest.requireActual('vue') as any;
    return {
        __esModule: true,
        default: defineComponent({
            name: 'CategoryRuleBuilderFieldsStub',
            inheritAttrs: false,
            setup: (_props: unknown, { attrs }: any) => () => h('div', attrs),
        }),
    };
});
jest.mock('@/components/desktop/ItemIcon.vue', () => {
    const { defineComponent, h } = jest.requireActual('vue') as any;
    return {
        __esModule: true,
        default: defineComponent({
            name: 'ItemIconStub',
            inheritAttrs: false,
            setup: (_props: unknown, { attrs }: any) => () => h('div', attrs),
        }),
    };
});

import AccountRuleDialogs from '@/views/desktop/pairingcenter/components/AccountRuleDialogs.vue';

const uiStubs = [
    'v-dialog', 'v-card', 'v-card-text', 'v-card-title', 'v-card-actions', 'v-divider',
    'v-form', 'v-row', 'v-col', 'v-select', 'v-list-item', 'v-text-field',
    'v-textarea', 'v-alert', 'v-spacer', 'v-btn',
];

describe('AccountRuleDialogs coverage', () => {
    test('exercises edit, test, and delete dialogs across states', async () => {
        const onSave = jest.fn();
        const onRunTest = jest.fn();
        const onDelete = jest.fn();
        const mounted = mountWithHostRenderer(AccountRuleDialogs as any, {
            editingRule: { id: 1, name: 'Wallet rule' },
            accountOptions: [{ id: '1', name: 'Wallet', icon: '1', color: '#c67e48' }],
            autoRuleName: 'Wallet rule',
            saving: false,
            isAccountLocked: false,
            testRuleName: 'Wallet rule',
            testResult: true,
            testing: false,
            deletingRule: { id: 1, name: 'Wallet rule' },
            deleting: false,
            showEditDialog: true,
            showTestDialog: true,
            showDeleteDialog: true,
            ruleForm: { accountId: '1', priority: 10 },
            ruleBuilderModel: { priority: 10, ruleExpression: 'coffee', regexEnabled: false, enabled: true },
            testText: 'coffee',
            onSave,
            onRunTest,
            onDelete,
        }, uiStubs);

        for (const { name, callback } of collectHostCallbacks(mounted.root)) {
            callback(name === 'onUpdate:modelValue' ? 'updated' : { stopPropagation: jest.fn(), preventDefault: jest.fn() });
            await actualVue.nextTick();
        }
        expect(onSave).toHaveBeenCalled();
        expect(onRunTest).toHaveBeenCalled();
        expect(onDelete).toHaveBeenCalled();
        mounted.app.unmount();

        const mountedAlt = mountWithHostRenderer(AccountRuleDialogs as any, {
            editingRule: null,
            accountOptions: [],
            autoRuleName: 'New rule',
            saving: true,
            isAccountLocked: true,
            testRuleName: 'New rule',
            testResult: false,
            testing: true,
            deletingRule: null,
            deleting: true,
            showEditDialog: true,
            showTestDialog: true,
            showDeleteDialog: true,
            ruleForm: { accountId: '', priority: 0 },
            ruleBuilderModel: { priority: 0, ruleExpression: '', regexEnabled: false, enabled: true },
            testText: '',
        }, uiStubs);
        mountedAlt.app.unmount();
    });
});
