import { describe, expect, jest, test } from '@jest/globals';
import { collectHostCallbacks, mountWithHostRenderer, type HostNode } from '../../../../helpers/hostRenderer';

const actualVue = jest.requireActual('vue') as any;

jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({ tt: (key: string) => `tt:${key}` })
}));
jest.mock('@/components/common/CategoryRuleBuilderFields.vue', () => {
    const { defineComponent, h } = jest.requireActual('vue') as any;
    return {
        __esModule: true,
        default: defineComponent({
            name: 'CategoryRuleBuilderFieldsStub',
            inheritAttrs: false,
            setup: (_props: unknown, { attrs }: any) => () => h('rule-builder-stub', attrs)
        })
    };
});
jest.mock('@/components/desktop/ItemIcon.vue', () => {
    const { defineComponent, h } = jest.requireActual('vue') as any;
    return {
        __esModule: true,
        default: defineComponent({
            name: 'AccountRuleItemIconStub',
            inheritAttrs: false,
            setup: (_props: unknown, { attrs }: any) => () => h('item-icon-stub', attrs)
        })
    };
});

import AccountRuleDialogs from '@/views/desktop/pairingcenter/components/AccountRuleDialogs.vue';

const uiComponents = [
    'v-dialog', 'v-card', 'v-card-text', 'v-card-title', 'v-card-actions', 'v-form',
    'v-row', 'v-col', 'v-select', 'v-list-item', 'v-text-field', 'v-textarea',
    'v-alert', 'v-spacer', 'v-btn'
];

function createRule(overrides: Record<string, unknown> = {}): any {
    return {
        id: 7,
        accountId: 'wallet',
        name: 'Wallet merchant',
        priority: 10,
        ruleExpression: 'coffee !refund',
        regexEnabled: false,
        enabled: true,
        ...overrides
    };
}

function createProps(overrides: Record<string, unknown> = {}): any {
    return {
        editingRule: null,
        accountOptions: [
            { id: 'wallet', name: 'Wallet', icon: 'wallet', color: '#112233' },
            { id: 'bank', name: 'Bank', icon: 'bank', color: '#445566' }
        ],
        autoRuleName: 'Wallet merchant',
        saving: false,
        isAccountLocked: false,
        testRuleName: 'Wallet merchant',
        testResult: null,
        testing: false,
        deletingRule: null,
        deleting: false,
        showEditDialog: true,
        showTestDialog: true,
        showDeleteDialog: true,
        ruleForm: {
            accountId: 'wallet',
            name: 'Wallet merchant',
            priority: 10,
            ruleExpression: 'coffee',
            regexEnabled: false,
            enabled: true
        },
        ruleBuilderModel: {
            priority: 10,
            ruleExpression: 'coffee',
            regexEnabled: false,
            enabled: true
        },
        testContext: {
            counterparty: 'coffee shop',
            paymentMethod: '',
            description: '',
            parserLabel: '',
            role: 'any',
            transactionType: 'all'
        },
        ...overrides
    };
}

function createEvent(): any {
    return {
        stopPropagation: jest.fn(),
        preventDefault: jest.fn(),
        target: {}
    };
}

async function flush(): Promise<void> {
    await Promise.resolve();
    await actualVue.nextTick();
}

async function exerciseCallbacks(root: any): Promise<string[]> {
    const callbacks = collectHostCallbacks(root);
    for (const { name, callback } of callbacks) {
        if (name === 'onUpdate:modelValue') callback('updated-value');
        else callback(createEvent());
        await flush();
    }
    return callbacks.map(item => item.name);
}

function findSaveButton(node: HostNode): HostNode | undefined {
    if (node.type === 'stub' && node.props['color'] === 'primary' &&
        node.children.some(child => child.text.trim() === 'tt:Save')) {
        return node;
    }
    for (const child of node.children) {
        const result = findSaveButton(child);
        if (result) return result;
    }
    return undefined;
}

describe('AccountRuleDialogs model state and events', () => {
    test.each([false, true])('binds Save disabled and loading to saving=%s', (saving) => {
        const mounted = mountWithHostRenderer(AccountRuleDialogs as any, createProps({ saving }), uiComponents);
        try {
            const button = findSaveButton(mounted.root);
            expect(button).toBeDefined();
            expect(button?.props['disabled']).toBe(saving);
            expect(button?.props['loading']).toBe(saving);
        } finally {
            mounted.app.unmount();
        }
    });
    test('renders create, empty-test, and empty-delete states and emits all dialog actions', async () => {
        const onSave = jest.fn();
        const onRunTest = jest.fn();
        const onDelete = jest.fn();
        const onEditVisibility = jest.fn();
        const onTestVisibility = jest.fn();
        const onDeleteVisibility = jest.fn();
        const onRuleBuilder = jest.fn();
        const props = createProps({
            onSave,
            onRunTest,
            'onRun-test': onRunTest,
            onDelete,
            'onUpdate:showEditDialog': onEditVisibility,
            'onUpdate:showTestDialog': onTestVisibility,
            'onUpdate:showDeleteDialog': onDeleteVisibility,
            'onUpdate:ruleBuilderModel': onRuleBuilder
        });
        const mounted = mountWithHostRenderer(AccountRuleDialogs as any, props, uiComponents);
        try {
            const callbackNames = await exerciseCallbacks(mounted.root);
            expect(callbackNames).toEqual(expect.arrayContaining(['onClick', 'onUpdate:modelValue']));
            expect(onSave).toHaveBeenCalled();
            expect(onRunTest).toHaveBeenCalled();
            expect(onDelete).toHaveBeenCalled();
            expect(onEditVisibility).toHaveBeenCalled();
            expect(onTestVisibility).toHaveBeenCalled();
            expect(onDeleteVisibility).toHaveBeenCalled();
            expect(onRuleBuilder).toHaveBeenCalled();
            expect(props.testContext.counterparty).toBe('updated-value');
            expect(props.testContext.paymentMethod).toBe('updated-value');
            expect(props.testContext.description).toBe('updated-value');
            expect(props.testContext.parserLabel).toBe('updated-value');
            expect(mounted.root.children.length).toBeGreaterThan(0);
        } finally {
            mounted.app.unmount();
        }
    });

    test('renders edit, locked, saving, testing, deleting, and successful-match states', async () => {
        const mounted = mountWithHostRenderer(AccountRuleDialogs as any, createProps({
            editingRule: createRule(),
            deletingRule: createRule({ name: 'Delete me' }),
            saving: true,
            isAccountLocked: true,
            testResult: {
                matched: true,
                matchedFields: ['counterparty'],
                priority: 10,
                fallbackUsed: false,
                arbitration: {
                    status: 'matched',
                    selectedRuleId: 7,
                    selectedAccountId: 1,
                    isTargetWinner: true,
                    matchedRuleCount: 1,
                    matchedRules: [{ ruleId: 7, accountId: 1, priority: 10, matchedFields: ['counterparty'], fallbackUsed: false, matchRole: 'any', transactionType: 'all' }],
                    conflictReason: null
                }
            },
            testing: true,
            deleting: true
        }), uiComponents);
        try {
            expect(mounted.root.children.length).toBeGreaterThan(0);
            expect(collectHostCallbacks(mounted.root).map(item => item.name)).toContain('onClick');
        } finally {
            mounted.app.unmount();
        }
    });

    test('renders failed-match and unlocked idle branches', () => {
        const mounted = mountWithHostRenderer(AccountRuleDialogs as any, createProps({
            editingRule: createRule({ name: 'Editable rule' }),
            deletingRule: createRule({ name: 'Delete rule' }),
            saving: false,
            isAccountLocked: false,
            testResult: {
                matched: false,
                arbitration: {
                    status: 'unmatched',
                    selectedRuleId: null,
                    selectedAccountId: null,
                    isTargetWinner: false,
                    matchedRuleCount: 0,
                    matchedRules: [],
                    conflictReason: null
                }
            },
            testing: false,
            deleting: false,
            accountOptions: []
        }), uiComponents);
        try {
            expect(mounted.root.children.length).toBeGreaterThan(0);
        } finally {
            mounted.app.unmount();
        }
    });
});
