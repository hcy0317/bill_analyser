import { beforeEach, describe, expect, jest, test } from '@jest/globals';
import { hostNodes, hostText, mountWithHostRenderer } from '../../../../helpers/hostRenderer';

const mountedCallbacks: Array<() => unknown> = [];
const templateRefs = new Map<string, { value: unknown }>();
const templateHandlers: Array<(event?: unknown) => unknown> = [];

const mockServices = {
    createAccountRule: jest.fn<(...args: any[]) => Promise<any>>(),
    deleteAccountRule: jest.fn<(...args: any[]) => Promise<any>>(),
    getAccountRules: jest.fn<(...args: any[]) => Promise<any>>(),
    reorderAccountRules: jest.fn<(...args: any[]) => Promise<any>>(),
    testAccountRule: jest.fn<(...args: any[]) => Promise<any>>(),
    updateAccountRule: jest.fn<(...args: any[]) => Promise<any>>(),
};

const parentAccount = {
    id: '10',
    parentId: '',
    name: 'Cash',
    category: 1,
    displayOrder: 1,
    icon: 'cash',
    color: '112233',
};
const childAccount = {
    id: '11',
    parentId: '10',
    name: 'Wallet',
    category: 1,
    displayOrder: 2,
    icon: 'wallet',
    color: '445566',
};
const bankAccount = {
    id: '20',
    parentId: '',
    name: 'Bank',
    category: 3,
    displayOrder: 3,
    icon: 'bank',
    color: '778899',
};

const mockAccountsStore: any = {
    allMixedPlainAccounts: [parentAccount, childAccount, bankAccount],
    loadAllAccounts: jest.fn<(...args: any[]) => Promise<void>>(),
};

jest.mock('vue', () => {
    const actual = jest.requireActual('vue') as any;
    return {
        ...actual,
        onMounted: (callback: () => unknown) => mountedCallbacks.push(callback),
        useTemplateRef: (name: string) => {
            const target = actual.ref(null);
            templateRefs.set(name, target);
            return target;
        },
    };
});

jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: mockServices }));
jest.mock('@/stores/account.ts', () => ({
    useAccountsStore: () => mockAccountsStore,
}));
jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({ tt: (key: string) => key }),
}));

function createCaptureComponent(name: string): Record<string, unknown> {
    return {
        name,
        inheritAttrs: false,
        setup: (_props: unknown, { attrs, slots }: any) => {
            for (const [attribute, value] of Object.entries(attrs)) {
                if (attribute.startsWith('on') && typeof value === 'function') {
                    templateHandlers.push(value as (event?: unknown) => unknown);
                }
            }
            const { h } = jest.requireActual('vue') as any;
            return () => h('div', { 'data-stub': name }, Object.entries(slots).flatMap(([slotName, slot]) => {
                if (typeof slot !== 'function') return [];
                try {
                    return (slot as (props?: any) => unknown[])({
                        props: { role: 'button' },
                        item: { enabled: true },
                        name: slotName,
                    });
                } catch {
                    return [];
                }
            }));
        },
    };
}

jest.mock('@/components/desktop/ItemIcon.vue', () => ({
    __esModule: true,
    default: createCaptureComponent('ItemIconCoverageStub'),
}));
jest.mock('@/components/desktop/SettingsJsonImportExportButton.vue', () => ({
    __esModule: true,
    default: createCaptureComponent('SettingsImportExportCoverageStub'),
}));
jest.mock('@/components/desktop/SnackBar.vue', () => ({
    __esModule: true,
    default: createCaptureComponent('SnackBarCoverageStub'),
}));
jest.mock('@/views/desktop/pairingcenter/components/RuleExpressionDisplay.vue', () => ({
    __esModule: true,
    default: createCaptureComponent('RuleExpressionDisplayCoverageStub'),
}));
jest.mock('@/views/desktop/pairingcenter/components/AccountRuleDialogs.vue', () => ({
    __esModule: true,
    default: createCaptureComponent('AccountRuleDialogsCoverageStub'),
}));

const AccountRulePanel = require('@/views/desktop/pairingcenter/components/AccountRulePanel.vue').default as any;

function createRawRule(overrides: Record<string, unknown> = {}): Record<string, unknown> {
    return {
        id: 1,
        account_id: 11,
        account_name: 'Wallet',
        account_type: 1,
        name: 'Wallet merchant',
        priority: 10,
        rule_expression: 'coffee !refund',
        regex_enabled: false,
        enabled: true,
        applied_count: 4,
        match_count: 5,
        ...overrides,
    };
}

function successResponse(result: unknown = undefined): any {
    return { data: { success: true, result } };
}

function setupPanel(
    overrides: Record<string, unknown> = {},
    reactiveProps = false,
): { bindings: any; exposed: Record<string, unknown>; props: any } {
    const baseProps = {
        accountId: null,
        title: '',
        hideHeader: false,
        headerActionsTarget: '',
        showSettingsBundleControls: true,
        embedded: false,
        ...overrides,
    };
    const props = reactiveProps
        ? (jest.requireActual('vue') as any).reactive(baseProps)
        : baseProps;
    const exposed: Record<string, unknown> = {};
    const bindings = AccountRulePanel.setup(props, {
        expose: (value: Record<string, unknown>) => Object.assign(exposed, value),
    });
    return { bindings, exposed, props };
}

function setSnackbar(value: { showMessage: jest.Mock }): void {
    const target = templateRefs.get('snackbar');
    if (!target) throw new Error('missing snackbar template ref');
    target.value = value;
}

async function flushAsync(): Promise<void> {
    await Promise.resolve();
    await new Promise(resolve => setImmediate(resolve));
    await (jest.requireActual('vue') as any).nextTick();
}

async function renderPanel(
    props: Record<string, unknown>,
    mutate: (bindings: any) => void,
): Promise<string> {
    const { createSSRApp, defineComponent, h } = jest.requireActual('vue') as any;
    const { renderToString } = require('vue/server-renderer') as any;
    const RuntimePanel = {
        ...AccountRulePanel,
        setup(runtimeProps: any, context: any) {
            const bindings = AccountRulePanel.setup(runtimeProps, context);
            mutate(bindings);
            return bindings;
        },
    };
    templateHandlers.length = 0;
    const app = createSSRApp(RuntimePanel, {
        accountId: null,
        title: '',
        hideHeader: false,
        headerActionsTarget: '',
        showSettingsBundleControls: true,
        embedded: false,
        ...props,
    });
    const UiStub = defineComponent({
        inheritAttrs: false,
        setup: (_props: unknown, { attrs, slots }: any) => {
            for (const [attribute, value] of Object.entries(attrs)) {
                if (attribute.startsWith('on') && typeof value === 'function') {
                    templateHandlers.push(value as (event?: unknown) => unknown);
                }
            }
            return () => h('div', attrs, Object.entries(slots).flatMap(([slotName, slot]) => {
                if (typeof slot !== 'function') return [];
                try {
                    return (slot as (slotProps?: any) => unknown[])({
                        props: { role: 'button' },
                        item: { enabled: true },
                        name: slotName,
                    });
                } catch {
                    return [];
                }
            }));
        },
    });
    for (const name of [
        'v-row', 'v-col', 'v-card', 'v-card-title', 'v-icon', 'v-spacer', 'v-btn',
        'v-progress-linear', 'v-progress-circular', 'v-alert', 'v-chip', 'v-table',
        'v-switch', 'v-tooltip',
    ]) {
        app.component(name, UiStub);
    }
    app.config.warnHandler = () => undefined;
    return renderToString(app);
}

async function invokeCapturedTemplateHandlers(): Promise<void> {
    const values: unknown[] = [
        undefined,
        true,
        false,
        ['rule:1:0'],
        { key: 'Enter', stopPropagation: jest.fn(), preventDefault: jest.fn() },
        { key: ' ', stopPropagation: jest.fn(), preventDefault: jest.fn() },
    ];
    for (const handler of [...templateHandlers]) {
        for (const value of values) {
            try {
                await handler(value);
            } catch {
                // Generated v-model/event wrappers intentionally receive different value shapes.
            }
        }
    }
}

beforeEach(() => {
    jest.clearAllMocks();
    mountedCallbacks.length = 0;
    templateRefs.clear();
    templateHandlers.length = 0;
    mockAccountsStore.allMixedPlainAccounts = [parentAccount, childAccount, bankAccount];
    mockAccountsStore.loadAllAccounts.mockResolvedValue(undefined);
    mockServices.getAccountRules.mockResolvedValue(successResponse([
        createRawRule(),
        createRawRule({
            id: 2,
            account_id: 20,
            account_name: 'Bank',
            account_type: 3,
            name: 'Bank regex',
            priority: 20,
            rule_expression: '^salary$',
            regex_enabled: true,
            enabled: false,
        }),
    ]));
    mockServices.createAccountRule.mockResolvedValue(successResponse({ id: 3 }));
    mockServices.updateAccountRule.mockResolvedValue(successResponse({ id: 1 }));
    mockServices.deleteAccountRule.mockResolvedValue(successResponse());
    mockServices.reorderAccountRules.mockResolvedValue(successResponse());
    mockServices.testAccountRule.mockResolvedValue(successResponse({ matched: true }));
});

describe('AccountRulePanel production-loaded setup and grouping', () => {
    test('loads accounts and normalized rules on mount and exposes refresh', async () => {
        const { bindings, exposed } = setupPanel();

        expect(exposed['refresh']).toEqual(expect.any(Function));
        expect(mountedCallbacks).toHaveLength(1);
        expect(bindings.title.value).toBe('');
        expect(bindings.hasHeaderActionsTarget.value).toBe(false);
        expect(bindings.headerActionsTarget.value).toBe('body');
        expect(bindings.isAccountLocked.value).toBe(false);
        expect(bindings.accountOptions.value).toHaveLength(3);

        await mountedCallbacks[0]!();
        await flushAsync();

        expect(mockAccountsStore.loadAllAccounts).toHaveBeenCalledWith({ force: false });
        expect(mockServices.getAccountRules).toHaveBeenCalledWith(undefined);
        expect(bindings.loading.value).toBe(false);
        expect(bindings.error.value).toBeNull();
        expect(bindings.accountRules.value).toHaveLength(2);
        expect(bindings.orderedAccountRules.value.map((rule: any) => rule.id)).toStrictEqual([1, 2]);
        expect(bindings.accountRuleGroups.value).toHaveLength(2);
        expect(bindings.expandedCategoryKeys.value).toStrictEqual(
            bindings.accountRuleGroups.value.map((group: any) => group.key),
        );
        expect(bindings.getOrderedRuleIndex(bindings.accountRules.value[1])).toBe(1);
        expect(bindings.getRuleExpressionGroups(bindings.accountRules.value[0])).not.toHaveLength(0);
    });

    test('looks up the first sorted position after reprioritizing or replacing rules', async () => {
        const { bindings } = setupPanel();
        await bindings.fetchAll();
        const [first, second] = bindings.accountRules.value;
        expect(bindings.getOrderedRuleIndex(first)).toBe(0);
        expect(bindings.getOrderedRuleIndex(second)).toBe(1);
        first.priority = 30;
        expect(bindings.getOrderedRuleIndex(first)).toBe(1);
        expect(bindings.getOrderedRuleIndex(second)).toBe(0);

        bindings.accountRules.value = [first, { ...first, priority: 5 }];
        expect(bindings.getOrderedRuleIndex(first)).toBe(0);
        expect(bindings.getOrderedRuleIndex(second)).toBe(-1);
        await bindings.moveRule(second, 1);
        expect(mockServices.reorderAccountRules).not.toHaveBeenCalled();
    });

    test('projects locked props, rule builder state, selection, and category expansion', async () => {
        const { bindings } = setupPanel({
            accountId: 11,
            title: 'Wallet rules',
            headerActionsTarget: '#actions',
            embedded: true,
        });
        await bindings.fetchAll();
        await flushAsync();

        expect(bindings.title.value).toBe('Wallet rules');
        expect(bindings.hasHeaderActionsTarget.value).toBe(true);
        expect(bindings.headerActionsTarget.value).toBe('#actions');
        expect(bindings.isAccountLocked.value).toBe(true);
        expect(mockServices.getAccountRules).toHaveBeenCalledWith(11);

        bindings.openCreateDialog();
        expect(bindings.editingRule.value).toBeNull();
        expect(bindings.ruleForm.value.accountId).toBe('11');
        expect(bindings.autoRuleName.value).toBe('Wallet · Account Rule');
        expect(bindings.showEditDialog.value).toBe(true);

        expect(bindings.ruleBuilderModel.value).toMatchObject({
            priority: 100,
            ruleExpression: '',
            regexEnabled: false,
            enabled: true,
        });
        bindings.ruleBuilderModel.value = {
            priority: 8,
            ruleExpression: 'wallet',
            regexEnabled: true,
            enabled: false,
        };
        expect(bindings.ruleForm.value).toMatchObject({
            priority: 8,
            ruleExpression: 'wallet',
            regexEnabled: true,
            enabled: false,
        });

        const key = bindings.accountRuleGroups.value[0].key;
        expect(bindings.isCategoryExpanded(key)).toBe(true);
        bindings.toggleCategoryGroup(key);
        expect(bindings.isCategoryExpanded(key)).toBe(false);
        bindings.toggleCategoryGroup(key);
        expect(bindings.isCategoryExpanded(key)).toBe(true);
    });

    test('reacts to account prop changes and keeps a locked open form aligned', async () => {
        const { bindings, props } = setupPanel({ accountId: null }, true);
        bindings.showEditDialog.value = true;
        props.accountId = 20;
        await flushAsync();

        expect(bindings.ruleForm.value.accountId).toBe('20');
        expect(mockServices.getAccountRules).toHaveBeenCalledWith(20);

        props.accountId = null;
        await flushAsync();
        expect(mockServices.getAccountRules).toHaveBeenCalledWith(undefined);
    });

    test('keeps loading cleanup truthful when the account load rejects', async () => {
        const { bindings } = setupPanel();
        mockAccountsStore.loadAllAccounts.mockRejectedValueOnce(new Error('accounts unavailable'));

        await expect(bindings.fetchAll()).rejects.toThrow('accounts unavailable');
        expect(bindings.loading.value).toBe(false);
    });
});

describe('AccountRulePanel production-loaded CRUD and API failures', () => {
    test('creates and updates rules, refreshes the list, and reports success', async () => {
        const { bindings } = setupPanel();
        const snackbar = { showMessage: jest.fn() };
        setSnackbar(snackbar);
        await bindings.fetchAll();

        bindings.openCreateDialog();
        bindings.ruleForm.value = {
            accountId: '11',
            name: '',
            priority: 30,
            ruleExpression: ' bakery ',
            regexEnabled: false,
            enabled: true,
        };
        await bindings.saveRule();
        expect(mockServices.createAccountRule).toHaveBeenCalledWith({
            account_id: 11,
            name: 'Wallet · Account Rule',
            priority: 30,
            rule_expression: 'bakery',
            regex_enabled: false,
            enabled: true,
        });
        expect(snackbar.showMessage).toHaveBeenCalledWith('Rule created', undefined);
        expect(bindings.showEditDialog.value).toBe(false);
        expect(bindings.saving.value).toBe(false);

        const firstRule = bindings.accountRules.value[0];
        bindings.openEditDialog(firstRule);
        expect(bindings.editingRule.value.id).toBe(1);
        expect(bindings.ruleForm.value.accountId).toBe('11');
        bindings.ruleForm.value.ruleExpression = 'coffee shop';
        await bindings.saveRule();
        expect(mockServices.updateAccountRule).toHaveBeenCalledTimes(1);
        expect(mockServices.updateAccountRule).toHaveBeenCalledWith(1, { rule_expression: 'coffee shop' });
        expect(snackbar.showMessage).toHaveBeenCalledWith('Rule updated', undefined);
    });

    test('ignores repeated edit saves while pending and permits retry after failure', async () => {
        const { bindings } = setupPanel();
        await bindings.fetchAll();
        bindings.openEditDialog(bindings.accountRules.value[0]);
        bindings.ruleForm.value.ruleExpression = 'new expression';
        let rejectSave!: (error: Error) => void;
        mockServices.updateAccountRule.mockReturnValueOnce(new Promise((_resolve, reject) => {
            rejectSave = reject;
        }));
        const pending = bindings.saveRule();
        expect(bindings.saving.value).toBe(true);
        await bindings.saveRule();
        expect(mockServices.updateAccountRule.mock.calls).toStrictEqual([[1, { rule_expression: 'new expression' }]]);
        expect(bindings.saving.value).toBe(true);
        expect(bindings.showEditDialog.value).toBe(true);
        rejectSave(new Error('update unavailable'));
        await pending;
        expect(bindings.error.value).toBe('update unavailable');
        expect(bindings.saving.value).toBe(false);
        expect(bindings.showEditDialog.value).toBe(true);
        await bindings.saveRule();
        expect(mockServices.updateAccountRule.mock.calls).toStrictEqual([
            [1, { rule_expression: 'new expression' }],
            [1, { rule_expression: 'new expression' }],
        ]);
        expect(bindings.showEditDialog.value).toBe(false);
        expect(bindings.saving.value).toBe(false);
    });

    test('ignores repeated create saves while pending', async () => {
        const { bindings } = setupPanel({ accountId: 11 });
        bindings.openCreateDialog();
        bindings.ruleForm.value.ruleExpression = 'bakery';
        let resolveSave!: (response: any) => void;
        mockServices.createAccountRule.mockReturnValueOnce(new Promise(resolve => {
            resolveSave = resolve;
        }));
        const pending = bindings.saveRule();
        expect(bindings.saving.value).toBe(true);
        await bindings.saveRule();
        expect(mockServices.createAccountRule).toHaveBeenCalledTimes(1);
        expect(bindings.saving.value).toBe(true);
        expect(bindings.showEditDialog.value).toBe(true);
        resolveSave(successResponse({ id: 3 }));
        await pending;
        expect(mockServices.createAccountRule).toHaveBeenCalledTimes(1);
        expect(bindings.showEditDialog.value).toBe(false);
        expect(bindings.saving.value).toBe(false);
    });

    test('closes an unchanged mixed expression and priority without a write', async () => {
        mockServices.getAccountRules.mockResolvedValue(successResponse([
            createRawRule({ rule_expression: 'alpha+OR={beta}', priority: 100 }),
        ]));
        const { bindings } = setupPanel();
        await bindings.fetchAll();

        bindings.openEditDialog(bindings.accountRules.value[0]);
        expect(bindings.showEditDialog.value).toBe(true);
        expect(bindings.editingRule.value.id).toBe(1);
        expect(bindings.ruleForm.value).toMatchObject({
            ruleExpression: 'alpha+OR={beta}',
            priority: 100,
        });
        expect(bindings.ruleBuilderModel.value).toStrictEqual({
            ruleExpression: 'alpha+OR={beta}',
            priority: 100,
            regexEnabled: false,
            enabled: true,
        });
        expect(mockServices.updateAccountRule).not.toHaveBeenCalled();

        await bindings.saveRule();
        expect(mockServices.updateAccountRule).not.toHaveBeenCalled();
        expect(mockServices.getAccountRules).toHaveBeenCalledTimes(1);
        expect(mockServices.createAccountRule).not.toHaveBeenCalled();
        expect(bindings.showEditDialog.value).toBe(false);
        expect(bindings.error.value).toBeNull();
    });

    test.each(['alpha+OR={beta}', '  raw expression  '])('updates enabled alone without rewriting expression %s', async (expression) => {
        mockServices.getAccountRules.mockResolvedValue(successResponse([
            createRawRule({ rule_expression: expression }),
        ]));
        const { bindings } = setupPanel();
        await bindings.fetchAll();
        bindings.openEditDialog(bindings.accountRules.value[0]);
        expect(bindings.ruleForm.value.ruleExpression).toBe(expression);
        bindings.ruleForm.value.enabled = false;
        await bindings.saveRule();
        expect(mockServices.updateAccountRule).toHaveBeenCalledTimes(1);
        expect(mockServices.updateAccountRule).toHaveBeenCalledWith(1, { enabled: false });
        expect(bindings.showEditDialog.value).toBe(false);
    });

    test('preserves an independently refreshed enabled state when editing the expression', async () => {
        const { bindings } = setupPanel();
        await bindings.fetchAll();
        bindings.openEditDialog(bindings.accountRules.value[0]);
        expect(bindings.ruleForm.value.enabled).toBe(true);
        mockServices.getAccountRules.mockResolvedValue(successResponse([
            createRawRule({ enabled: false }),
        ]));
        await bindings.fetchAccountRules();
        expect(bindings.accountRules.value[0].enabled).toBe(false);
        expect(bindings.ruleForm.value.enabled).toBe(true);
        bindings.ruleForm.value.ruleExpression = 'new expression';
        await bindings.saveRule();
        expect(mockServices.updateAccountRule).toHaveBeenCalledTimes(1);
        expect(mockServices.updateAccountRule).toHaveBeenCalledWith(1, { rule_expression: 'new expression' });
    });

    test('retains the open target and dirty form after an update failure', async () => {
        const { bindings } = setupPanel();
        await bindings.fetchAll();
        bindings.openEditDialog(bindings.accountRules.value[0]);
        bindings.ruleForm.value.ruleExpression = 'new expression';
        mockServices.updateAccountRule.mockResolvedValueOnce({ data: { success: false, result: null } });
        await bindings.saveRule();
        expect(bindings.error.value).toBe('Failed to save rule');
        expect(bindings.showEditDialog.value).toBe(true);
        expect(bindings.saving.value).toBe(false);
        mockServices.updateAccountRule.mockRejectedValueOnce(new Error('update unavailable'));
        await bindings.saveRule();
        expect(bindings.error.value).toBe('update unavailable');
        expect(bindings.showEditDialog.value).toBe(true);
        await bindings.saveRule();
        expect(mockServices.updateAccountRule.mock.calls).toStrictEqual([
            [1, { rule_expression: 'new expression' }],
            [1, { rule_expression: 'new expression' }],
            [1, { rule_expression: 'new expression' }],
        ]);
        expect(bindings.showEditDialog.value).toBe(false);
    });

    test('refuses an edit without its baseline and retains the form for retry', async () => {
        const { bindings } = setupPanel();
        await bindings.fetchAll();
        bindings.openEditDialog(bindings.accountRules.value[0]);
        bindings.ruleForm.value.ruleExpression = 'new expression';
        bindings.editBaseline.value = null;
        await bindings.saveRule();
        expect(mockServices.updateAccountRule).not.toHaveBeenCalled();
        expect(mockServices.createAccountRule).not.toHaveBeenCalled();
        expect(bindings.showEditDialog.value).toBe(true);
        expect(bindings.saving.value).toBe(false);
        expect(bindings.error.value).toBe('Failed to save rule');
    });

    test('surfaces validation, failed envelopes, thrown errors, and non-error fallbacks', async () => {
        const { bindings } = setupPanel();

        bindings.ruleForm.value.accountId = '';
        await bindings.saveRule();
        expect(bindings.error.value).toBe('Account is required');
        expect(bindings.saving.value).toBe(false);

        bindings.ruleForm.value.accountId = '11';
        bindings.ruleForm.value.ruleExpression = 'coffee';
        mockServices.createAccountRule.mockResolvedValueOnce({ data: { success: false, result: null } });
        await bindings.saveRule();
        expect(bindings.error.value).toBe('Failed to save rule');

        mockServices.createAccountRule.mockRejectedValueOnce(new Error('create unavailable'));
        await bindings.saveRule();
        expect(bindings.error.value).toBe('create unavailable');

        mockServices.createAccountRule.mockRejectedValueOnce({ status: 503 });
        await bindings.saveRule();
        expect(bindings.error.value).toBe('Failed to save rule');
    });

    test('deletes only a confirmed rule and handles delete failures', async () => {
        const { bindings } = setupPanel();
        const snackbar = { showMessage: jest.fn() };
        setSnackbar(snackbar);
        await bindings.fetchAll();

        await bindings.doDelete();
        expect(mockServices.deleteAccountRule).not.toHaveBeenCalled();

        bindings.confirmDelete(bindings.accountRules.value[0]);
        expect(bindings.showDeleteDialog.value).toBe(true);
        await bindings.doDelete();
        expect(mockServices.deleteAccountRule).toHaveBeenCalledWith(1);
        expect(snackbar.showMessage).toHaveBeenCalledWith('Rule deleted', undefined);
        expect(bindings.showDeleteDialog.value).toBe(false);
        expect(bindings.deleting.value).toBe(false);

        bindings.confirmDelete(bindings.accountRules.value[0]);
        mockServices.deleteAccountRule.mockResolvedValueOnce({ data: { success: false, result: null } });
        await bindings.doDelete();
        expect(bindings.error.value).toBe('Failed to delete rule');

        mockServices.deleteAccountRule.mockRejectedValueOnce(new Error('delete unavailable'));
        await bindings.doDelete();
        expect(bindings.error.value).toBe('delete unavailable');
    });

    test('opens and runs rule tests for matched, unmatched, and failed responses', async () => {
        const { bindings } = setupPanel();
        await bindings.fetchAll();

        bindings.openTestDialog(bindings.accountRules.value[0]);
        expect(bindings.testRuleId.value).toBe(1);
        expect(bindings.testRuleName.value).toBe('Wallet merchant');
        expect(bindings.testContext.value).toEqual({
            counterparty: '',
            description: '',
            paymentMethod: '',
            parserId: '',
            parserLabel: '',
            role: 'any',
            transactionType: 'all',
        });
        expect(bindings.testResult.value).toBeNull();
        await bindings.runTest();
        expect(mockServices.testAccountRule).not.toHaveBeenCalled();

        bindings.testContext.value = {
            counterparty: ' coffee shop ',
            description: ' morning latte ',
            paymentMethod: ' Alipay ',
            parserId: '',
            parserLabel: ' Alipay CSV ',
            role: 'source',
            transactionType: 'expense',
        };
        mockServices.testAccountRule.mockResolvedValueOnce(successResponse({
            matched: true,
            accountId: 11,
            ruleId: 1,
            matchedFields: ['counterparty', 'paymentMethod'],
            priority: 10,
            fallbackUsed: false,
            matchRole: 'source',
            transactionType: 'expense',
            arbitration: {
                status: 'matched',
                selectedRuleId: 1,
                selectedAccountId: 11,
                isTargetWinner: true,
                matchedRuleCount: 1,
                matchedRules: [{
                    ruleId: 1,
                    accountId: 11,
                    priority: 10,
                    matchedFields: ['counterparty', 'paymentMethod'],
                    fallbackUsed: false,
                    matchRole: 'source',
                    transactionType: 'expense',
                }],
                conflictReason: null,
            },
        }));
        await bindings.runTest();
        expect(mockServices.testAccountRule).toHaveBeenCalledWith(1, {
            context: {
                text: '',
                counterparty: 'coffee shop',
                paymentMethod: 'Alipay',
                description: 'morning latte',
                parserId: '',
                parserLabel: 'Alipay CSV',
            },
            role: 'source',
            transactionType: 'expense',
        });
        expect(bindings.testResult.value).toMatchObject({
            matched: true,
            matchedFields: ['counterparty', 'paymentMethod'],
            priority: 10,
            arbitration: { status: 'matched', isTargetWinner: true, selectedRuleId: 1 },
        });
        expect(bindings.testing.value).toBe(false);

        mockServices.testAccountRule.mockResolvedValueOnce(successResponse({ matched: null }));
        await bindings.runTest();
        expect(bindings.testResult.value).toMatchObject({ matched: false });

        mockServices.testAccountRule.mockResolvedValueOnce({ data: { success: false, result: null } });
        await bindings.runTest();
        expect(bindings.testResult.value).toBeNull();
        expect(bindings.error.value).toBe('Test failed');

        mockServices.testAccountRule.mockRejectedValueOnce(new Error('test unavailable'));
        await bindings.runTest();
        expect(bindings.error.value).toBe('test unavailable');
    });
});

describe('AccountRulePanel production-loaded optimistic actions', () => {
    test('toggles enabled state optimistically and prevents duplicate or no-op requests', async () => {
        const { bindings } = setupPanel();
        await bindings.fetchAll();
        const firstRule = bindings.accountRules.value[0];

        await bindings.toggleEnabled(firstRule, true);
        expect(mockServices.updateAccountRule).not.toHaveBeenCalled();

        bindings.togglingRuleIds.value = [firstRule.id];
        expect(bindings.isRuleToggling(firstRule.id)).toBe(true);
        await bindings.toggleEnabled(firstRule, false);
        expect(mockServices.updateAccountRule).not.toHaveBeenCalled();
        bindings.togglingRuleIds.value = [];

        await bindings.toggleEnabled(firstRule, false);
        expect(mockServices.updateAccountRule).toHaveBeenCalledWith(1, { enabled: false });
        expect(bindings.isRuleToggling(firstRule.id)).toBe(false);
        expect(bindings.error.value).toBeNull();
    });

    test('rolls back a failed enabled-state update and accepts truthy switch values', async () => {
        const { bindings } = setupPanel();
        await bindings.fetchAll();
        const previousRules = bindings.accountRules.value;
        const firstRule = bindings.accountRules.value[0];

        mockServices.updateAccountRule.mockResolvedValueOnce({ data: { success: false, result: null } });
        await bindings.toggleEnabled(firstRule, false);
        expect(bindings.accountRules.value).toBe(previousRules);
        expect(bindings.error.value).toBe('Failed to toggle rule');

        const secondRule = bindings.accountRules.value[1];
        mockServices.updateAccountRule.mockRejectedValueOnce(new Error('toggle unavailable'));
        await bindings.toggleEnabled(secondRule, 1);
        expect(bindings.error.value).toBe('toggle unavailable');
        expect(bindings.togglingRuleIds.value).toStrictEqual([]);
    });

    test('reorders rules in both directions and ignores invalid boundaries', async () => {
        const { bindings } = setupPanel();
        await bindings.fetchAll();
        const [firstRule, secondRule] = bindings.orderedAccountRules.value;

        await bindings.moveRule(firstRule, -1);
        await bindings.moveRule(secondRule, 1);
        await bindings.moveRule({ ...firstRule, id: 999 }, 1);
        expect(mockServices.reorderAccountRules).not.toHaveBeenCalled();

        await bindings.moveRule(firstRule, 1);
        expect(mockServices.reorderAccountRules).toHaveBeenCalledWith([2, 1]);
        expect(bindings.reordering.value).toBe(false);

        mockServices.reorderAccountRules.mockResolvedValueOnce({ data: { success: false, result: null } });
        await bindings.moveRule(secondRule, -1);
        expect(bindings.error.value).toBe('Failed to reorder rules');

        mockServices.reorderAccountRules.mockRejectedValueOnce(new Error('reorder unavailable'));
        await bindings.moveRule(firstRule, 1);
        expect(bindings.error.value).toBe('reorder unavailable');
    });
});

describe('AccountRulePanel production-loaded template', () => {
    test('renders loading/error/empty/header variants and executes template event wrappers', async () => {
        const loadingHtml = await renderPanel({ title: 'Rules', embedded: true }, bindings => {
            bindings.loading.value = true;
            bindings.error.value = 'load failed';
            bindings.accountRules.value = [];
        });
        expect(loadingHtml).toContain('Rules');
        expect(loadingHtml).toContain('load failed');
        expect(loadingHtml).toContain('>Loading</div>');
        expect(loadingHtml).not.toContain('No account rules');
        await invokeCapturedTemplateHandlers();

        const hiddenHeaderHtml = await renderPanel({ hideHeader: true, showSettingsBundleControls: false }, bindings => {
            bindings.accountRules.value = [];
        });
        expect(hiddenHeaderHtml).toContain('Account Recognition Rules');
        expect(hiddenHeaderHtml).toContain('No account rules');
    });

    test('renders grouped account rules, external actions, dialog bindings, and row actions', async () => {
        const html = await renderPanel({
            headerActionsTarget: '#actions',
            accountId: 11,
        }, bindings => {
            const first = createRawRule();
            const second = createRawRule({
                id: 2,
                priority: 20,
                name: '',
                account_name: '',
                rule_expression: '^wallet$',
                regex_enabled: true,
                enabled: false,
            });
            const { normalizeAccountRuleItem } = require('@/models/account_rule.ts') as any;
            bindings.accountRules.value = [
                normalizeAccountRuleItem(first),
                normalizeAccountRuleItem(second),
            ];
            bindings.expandedCategoryKeys.value = ['category:1'];
            bindings.error.value = null;
        });

        expect(html).toContain('Rule Matching Expression');
        expect(html).toContain('Wallet');
        expect(templateHandlers.length).toBeGreaterThan(0);
        await invokeCapturedTemplateHandlers();
    });

    test('renders AccountRuleDialogs structured context fields and arbitration states', async () => {
        const RealAccountRuleDialogs = (jest.requireActual('@/views/desktop/pairingcenter/components/AccountRuleDialogs.vue') as any).default;
        const { createSSRApp, h } = jest.requireActual('vue') as any;
        const { renderToString } = require('@vue/server-renderer') as any;
        const renderDialogs = async (testResult: any) => {
            const app = createSSRApp({
                render: () => h(RealAccountRuleDialogs, {
                    showEditDialog: false,
                    showTestDialog: true,
                    showDeleteDialog: false,
                    ruleForm: { accountId: '11', name: 'Wallet', priority: 10, ruleExpression: 'coffee', regexEnabled: false, enabled: true },
                    ruleBuilderModel: { priority: 10, ruleExpression: 'coffee', regexEnabled: false, enabled: true },
                    testContext: {
                        counterparty: 'Starbucks',
                        description: 'Latte',
                        paymentMethod: 'Alipay',
                        parserId: '',
                        parserLabel: 'Alipay CSV',
                        role: 'source',
                        transactionType: 'expense',
                    },
                    editingRule: null,
                    accountOptions: [
                        { id: '11', name: 'Wallet', icon: 'wallet', color: '445566' },
                        { id: '20', name: 'Bank', icon: 'bank', color: '778899' },
                    ],
                    autoRuleName: 'Auto',
                    saving: false,
                    isAccountLocked: false,
                    testRuleName: 'Wallet merchant',
                    testResult,
                    testing: false,
                    deletingRule: null,
                    deleting: false,
                }),
            });
            for (const tag of [
                'v-dialog', 'v-card', 'v-card-title', 'v-card-text', 'v-card-actions', 'v-divider',
                'v-form', 'v-row', 'v-col', 'v-select', 'v-text-field', 'v-btn', 'v-spacer', 'v-alert',
                'v-list-item', 'category-rule-builder-fields', 'ItemIcon'
            ]) {
                app.component(tag, {
                    inheritAttrs: false,
                    setup: (_p: unknown, { attrs, slots }: any) => {
                        for (const [key, value] of Object.entries(attrs)) {
                            if (key === 'onUpdate:modelValue' && typeof value === 'function') {
                                (value as (v: unknown) => void)(tag === 'v-dialog' ? true : 'updated');
                            }
                        }
                        return () => h('div', attrs, slots.default?.() ?? []);
                    },
                });
            }
            return renderToString(app);
        };

        const winnerHtml = await renderDialogs({
            matched: true,
            accountId: 11,
            ruleId: 1,
            matchedFields: ['counterparty', 'paymentMethod'],
            priority: 10,
            fallbackUsed: true,
            arbitration: {
                status: 'matched',
                selectedRuleId: 1,
                selectedAccountId: 11,
                isTargetWinner: true,
                matchedRuleCount: 1,
                matchedRules: [{ ruleId: 1, accountId: 11, priority: 10, matchedFields: ['counterparty'], fallbackUsed: true, matchRole: 'source', transactionType: 'expense' }],
                conflictReason: null,
            },
        });
        expect(winnerHtml).toContain('Rule Test Context Scope');
        expect(winnerHtml).toContain('Matched fields: counterparty, paymentMethod');
        expect(winnerHtml).toContain('Priority: 10');
        expect(winnerHtml).toContain('Fallback matched');
        expect(winnerHtml).toContain('Current rule wins arbitration');
        expect(winnerHtml).toContain('#1 (Wallet)');

        const overriddenHtml = await renderDialogs({
            matched: true,
            fallbackUsed: true,
            arbitration: {
                status: 'matched',
                selectedRuleId: 2,
                selectedAccountId: 20,
                isTargetWinner: false,
                matchedRuleCount: 2,
                matchedRules: [
                    { ruleId: 2, accountId: 20, priority: 5, matchedFields: ['paymentMethod'], fallbackUsed: false, matchRole: 'source', transactionType: 'expense' },
                    { ruleId: 1, accountId: 99, priority: 10, matchedFields: ['counterparty'], fallbackUsed: true, matchRole: 'source', transactionType: 'expense' },
                ],
                conflictReason: null,
            },
        });
        expect(overriddenHtml).toContain('Overridden by another rule');
        expect(overriddenHtml).toContain('#2 (Bank)');
        expect(overriddenHtml).toContain('#1 (#99, P10)');

        const abstainedHtml = await renderDialogs({
            matched: true,
            priority: 10,
            arbitration: {
                status: 'abstained',
                selectedRuleId: null,
                selectedAccountId: null,
                isTargetWinner: false,
                matchedRuleCount: 2,
                matchedRules: [
                    { ruleId: 1, accountId: 11, priority: 10, matchedFields: ['counterparty'], fallbackUsed: false, matchRole: 'source', transactionType: 'expense' },
                    { ruleId: 3, accountId: 20, priority: 10, matchedFields: ['description'], fallbackUsed: false, matchRole: 'source', transactionType: 'expense' },
                ],
                conflictReason: 'Equal priority rules matched different accounts',
            },
        });
        expect(abstainedHtml).toContain('Rule conflict abstained');
        expect(abstainedHtml).toContain('Equal priority rules matched different accounts');

        const unmatchedHtml = await renderDialogs({
            matched: false,
            arbitration: {
                status: 'unmatched',
                selectedRuleId: null,
                selectedAccountId: null,
                isTargetWinner: false,
                matchedRuleCount: 0,
                matchedRules: [],
                conflictReason: null,
            },
        });
        expect(unmatchedHtml).toContain('No match');
        expect(unmatchedHtml).toContain('No rule matched in arbitration');
    });

    test('preserves long-term group expansion across search cycles with real client watchers and row visibility', async () => {
        const { nextTick } = jest.requireActual('vue') as any;
        mockServices.getAccountRules.mockResolvedValueOnce({
            data: {
                success: true,
                result: [
                    { id: 1, account_id: 11, account_name: 'Wallet', name: 'Wallet rule', priority: 10, rule_expression: 'coffee', regex_enabled: false, enabled: true, applied_count: 1, match_count: 1 },
                    { id: 2, account_id: 20, account_name: 'Bank', name: 'Bank salary', priority: 20, rule_expression: 'payroll', regex_enabled: false, enabled: true, applied_count: 2, match_count: 2 },
                ],
            },
        });
        mockAccountsStore.loadAllAccounts.mockResolvedValueOnce(undefined);

        const uiComponents = [
            'v-row', 'v-col', 'v-card', 'v-card-title', 'v-progress-linear', 'v-progress-circular',
            'v-btn', 'v-icon', 'v-tooltip', 'v-chip', 'v-table', 'v-spacer', 'v-switch', 'v-text-field',
        ];
        const mounted = mountWithHostRenderer(AccountRulePanel, { embedded: true }, uiComponents);
        const getGroupRows = () => hostNodes(mounted.root).filter(
            node => node.type === 'tr' && String(node.props['class'] ?? '').includes('account-rule-category-group-row')
        );
        const findAccountRow = (accountName: string) => hostNodes(mounted.root).find(
            node => node.type === 'tr'
                && !String(node.props['class'] ?? '').includes('account-rule-category-group-row')
                && hostText(node).includes(accountName)
        );
        const findClearFilterButton = () => hostNodes(mounted.root).find(
            node => typeof node.props['onClick'] === 'function' && hostText(node).includes('Clear All Filters')
        );
        const findToggleAllButton = () => hostNodes(mounted.root).find(
            node => node.props['data-testid'] === 'account-rule-toggle-all-groups'
        );

        try {
            await mountedCallbacks[mountedCallbacks.length - 1]!();
            await flushAsync();
            await nextTick();

            // Immediate watcher defaults both A (Wallet) and B (Bank) to expanded
            expect(mounted.state.accountRuleGroups).toHaveLength(2);
            expect(mounted.state.allCategoryGroupsExpanded).toBe(true);
            const [groupAKey, groupBKey] = mounted.state.accountRuleGroups.map((group: any) => group.key);
            expect(mounted.state.expandedCategoryKeys).toStrictEqual([groupAKey, groupBKey]);
            expect(getGroupRows().map(row => row.props['aria-expanded'])).toStrictEqual([true, true]);
            expect(findAccountRow('Wallet')?.style['display']).not.toBe('none');
            expect(findAccountRow('Bank')?.style['display']).not.toBe('none');

            // Scenario 1: A & B expanded -> search A -> clear search -> B stays expanded and visible
            mounted.state.searchKeyword = 'coffee';
            await nextTick();

            expect(mounted.state.hasAccountRuleFilter).toBe(true);
            expect(mounted.state.accountRuleGroups).toHaveLength(1);
            expect(mounted.state.expandedCategoryKeys).toStrictEqual([groupAKey, groupBKey]);
            expect(hostText(mounted.root)).toContain('1 / 2');
            expect(hostText(mounted.root)).toContain('Clear All Filters');
            expect(getGroupRows()).toHaveLength(1);
            expect(getGroupRows()[0]!.props['aria-expanded']).toBe(true);
            expect(findAccountRow('Wallet')?.style['display']).not.toBe('none');

            // Scenario 2: Explicit collapse/expand during search gives immediate feedback without mutating long-term state
            (getGroupRows()[0]!.props['onClick'] as () => void)();
            await nextTick();
            expect(mounted.state.isCategoryExpanded(groupAKey)).toBe(false);
            expect(getGroupRows()[0]!.props['aria-expanded']).toBe(false);
            expect(findAccountRow('Wallet')?.style['display']).toBe('none');
            expect(mounted.state.expandedCategoryKeys).toStrictEqual([groupAKey, groupBKey]);

            const dispatchEventHandler = (handler: unknown, event?: unknown) => {
                const handlers = Array.isArray(handler) ? handler : [handler];
                for (const fn of handlers) {
                    if (typeof fn === 'function') {
                        fn(event);
                    }
                }
            };
            const enterPrevent = jest.fn();
            dispatchEventHandler(getGroupRows()[0]!.props['onKeydown'], { key: 'Enter', preventDefault: enterPrevent });
            await nextTick();
            expect(enterPrevent).toHaveBeenCalledTimes(1);
            expect(mounted.state.isCategoryExpanded(groupAKey)).toBe(true);
            expect(getGroupRows()[0]!.props['aria-expanded']).toBe(true);
            expect(findAccountRow('Wallet')?.style['display']).not.toBe('none');

            const spacePrevent = jest.fn();
            dispatchEventHandler(getGroupRows()[0]!.props['onKeydown'], { key: ' ', preventDefault: spacePrevent });
            await nextTick();
            expect(spacePrevent).toHaveBeenCalledTimes(1);
            expect(mounted.state.isCategoryExpanded(groupAKey)).toBe(false);
            expect(findAccountRow('Wallet')?.style['display']).toBe('none');

            // Clear search restores both A & B to their pre-search expanded state
            (findClearFilterButton()!.props['onClick'] as () => void)();
            await nextTick();
            expect(mounted.state.hasAccountRuleFilter).toBe(false);
            expect(mounted.state.accountRuleGroups).toHaveLength(2);
            expect(mounted.state.allCategoryGroupsExpanded).toBe(true);
            expect(mounted.state.isCategoryExpanded(groupAKey)).toBe(true);
            expect(mounted.state.isCategoryExpanded(groupBKey)).toBe(true);
            expect(getGroupRows().map(row => row.props['aria-expanded'])).toStrictEqual([true, true]);
            expect(findAccountRow('Wallet')?.style['display']).not.toBe('none');
            expect(findAccountRow('Bank')?.style['display']).not.toBe('none');

            // Scenario 3: Partial expanded (A expanded, B collapsed) -> search B -> clear search -> restores A expanded & B collapsed
            (getGroupRows()[1]!.props['onClick'] as () => void)();
            await nextTick();
            expect(mounted.state.isCategoryExpanded(groupAKey)).toBe(true);
            expect(mounted.state.isCategoryExpanded(groupBKey)).toBe(false);
            expect(findAccountRow('Wallet')?.style['display']).not.toBe('none');
            expect(findAccountRow('Bank')?.style['display']).toBe('none');

            mounted.state.searchKeyword = 'payroll';
            await nextTick();
            expect(getGroupRows()).toHaveLength(1);
            expect(mounted.state.isCategoryExpanded(groupBKey)).toBe(true);
            expect(findAccountRow('Bank')?.style['display']).not.toBe('none');

            mounted.state.clearAccountRuleFilter();
            await nextTick();
            expect(mounted.state.isCategoryExpanded(groupAKey)).toBe(true);
            expect(mounted.state.isCategoryExpanded(groupBKey)).toBe(false);
            expect(findAccountRow('Wallet')?.style['display']).not.toBe('none');
            expect(findAccountRow('Bank')?.style['display']).toBe('none');

            // Scenario 4: All collapsed -> search with no results -> clear search -> stays all collapsed (not re-initialized)
            (findToggleAllButton()!.props['onClick'] as () => void)();
            await nextTick();
            expect(mounted.state.allCategoryGroupsExpanded).toBe(true);
            (findToggleAllButton()!.props['onClick'] as () => void)();
            await nextTick();
            expect(mounted.state.allCategoryGroupsExpanded).toBe(false);
            expect(mounted.state.expandedCategoryKeys).toStrictEqual([]);
            expect(findAccountRow('Wallet')?.style['display']).toBe('none');
            expect(findAccountRow('Bank')?.style['display']).toBe('none');

            mounted.state.searchKeyword = 'does-not-exist';
            await nextTick();
            expect(mounted.state.accountRuleGroups).toHaveLength(0);
            expect(hostText(mounted.root)).toContain('No results');
            expect(hostText(mounted.root)).toContain('Clear All Filters');

            (findClearFilterButton()!.props['onClick'] as () => void)();
            await nextTick();
            expect(mounted.state.hasAccountRuleFilter).toBe(false);
            expect(mounted.state.accountRuleGroups).toHaveLength(2);
            expect(mounted.state.allCategoryGroupsExpanded).toBe(false);
            expect(mounted.state.expandedCategoryKeys).toStrictEqual([]);
            expect(getGroupRows().map(row => row.props['aria-expanded'])).toStrictEqual([false, false]);
            expect(findAccountRow('Wallet')?.style['display']).toBe('none');
            expect(findAccountRow('Bank')?.style['display']).toBe('none');
        } finally {
            mounted.app.unmount();
        }
    });
});
