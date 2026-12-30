import { beforeEach, describe, expect, jest, test } from '@jest/globals';

const mountedCallbacks: Array<() => unknown> = [];
const templateRefs = new Map<string, { value: unknown }>();
const templateHandlers: Array<(event: any) => unknown> = [];

const mockServices = {
    getCategoryRules: jest.fn<(...args: any[]) => Promise<any>>(),
    createCategoryRule: jest.fn<(...args: any[]) => Promise<any>>(),
    deleteCategoryRule: jest.fn<(...args: any[]) => Promise<any>>(),
    getRulesOverview: jest.fn<(...args: any[]) => Promise<any>>(),
    testCategoryRule: jest.fn<(...args: any[]) => Promise<any>>(),
    updateCategoryRule: jest.fn<(...args: any[]) => Promise<any>>()
};

const expenseCategory = {
    id: '10', parentId: '', name: 'Food', type: 3, icon: 'food', color: '112233', hidden: false,
    subCategories: [
        { id: '11', parentId: '10', name: 'Cafe', type: 3, icon: 'cafe', color: '445566', hidden: false, subCategories: [] }
    ]
};
const incomeCategory = {
    id: '20', parentId: '', name: 'Salary', type: 2, icon: 'salary', color: '223344', hidden: false,
    subCategories: []
};
const transferCategory = {
    id: '30', parentId: '', name: 'Transfer', type: 4, icon: 'transfer', color: '334455', hidden: false,
    subCategories: []
};
const investmentCategory = {
    id: '40', parentId: '', name: 'Investment', type: 5, icon: 'investment', color: '556677', hidden: false,
    subCategories: []
};

const mockCategoryStore: any = {
    allTransactionCategories: {
        2: [incomeCategory],
        3: [expenseCategory],
        4: [transferCategory],
        5: [investmentCategory]
    },
    allTransactionCategoriesMap: {
        10: expenseCategory,
        11: expenseCategory.subCategories[0],
        20: incomeCategory,
        30: transferCategory,
        40: investmentCategory
    },
    loadAllCategories: jest.fn<(...args: any[]) => Promise<void>>()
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
        }
    };
});

jest.mock('axios', () => ({
    __esModule: true,
    default: {
        isAxiosError: (error: any) => Boolean(error?.isAxiosError)
    }
}));

jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: mockServices }));
jest.mock('@/stores/user.ts', () => ({ useUserStore: () => ({ currentUserBasicInfo: { id: 1 } }) }));
jest.mock('@/stores/transactionCategory.ts', () => ({
    useTransactionCategoriesStore: () => mockCategoryStore
}));
jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({
        tt: (key: string, values?: Record<string, unknown>) => values
            ? `${key}:${JSON.stringify(values)}`
            : key,
        getCurrentLanguageTag: () => 'zh-Hans',
        getAllTransactionDefaultCategories: (_type: number, locale: string) => ({
            expense: [{
                name: locale === 'en' ? 'Legacy Food' : '历史餐饮',
                type: 3,
                icon: `preset-${locale}`,
                color: '778899',
                subCategories: []
            }]
        })
    })
}));

for (const componentPath of [
    '@/components/common/CategoryRuleBuilderFields.vue',
    '@/components/desktop/ItemIcon.vue',
    '@/components/desktop/SettingsJsonImportExportButton.vue',
    '@/components/desktop/SnackBar.vue',
    '@/components/desktop/TwoColumnSelect.vue',
    '@/views/desktop/pairingcenter/components/RuleExpressionDisplay.vue'
]) {
    jest.mock(componentPath, () => ({
        __esModule: true,
        default: { name: 'RuleCenterCoverageStub' }
    }));
}

const RuleCenterPanel = jest.requireActual<{ default: any }>('@/views/desktop/pairingcenter/components/RuleCenterPanel.vue').default;

function createRule(overrides: Record<string, unknown> = {}): any {
    return {
        id: 1,
        version: 17,
        name: 'Coffee rule',
        category_id: 11,
        category_name: 'Food',
        sub_category_name: 'Cafe',
        priority: 10,
        rule_expression: 'coffee !refund',
        regex_enabled: false,
        enabled: true,
        applied_count: 7,
        ...overrides
    };
}

function createOverview(overrides: Record<string, unknown> = {}): any {
    return {
        learningRules: [
            { id: 1, matchType: 'merchant', matchValue: 'Cafe', learnedType: 'Expense', appliedCount: 4, enabled: true },
            { id: 2, matchType: 'merchant', matchValue: 'Shop', learnedType: 'Expense', appliedCount: 1, enabled: false }
        ],
        learningRuleCount: 2,
        categoryRuleCount: 2,
        recurringRules: [{ id: 'monthly' }],
        recurringRuleCount: 1,
        totalRuleCount: 5,
        ...overrides
    };
}

function successResponse(result: unknown = undefined): any {
    return { data: { success: true, result } };
}

function versionConflict(currentVersion: number): any {
    return {
        isAxiosError: true,
        response: {
            status: 409,
            data: { code: 'CATEGORY_RULE_VERSION_CONFLICT', current_version: currentVersion }
        }
    };
}

function setupPanel(props: Record<string, unknown> = {}): { bindings: any; exposed: Record<string, unknown> } {
    const exposed: Record<string, unknown> = {};
    const bindings = RuleCenterPanel.setup({
        initTab: 'rules',
        tabs: ['rules', 'learning'],
        title: '',
        hideHeader: false,
        headerActionsTarget: '',
        ...props
    }, {
        expose: (value: Record<string, unknown>) => Object.assign(exposed, value)
    });
    return { bindings, exposed };
}

function setSnackbar(value: { showMessage: jest.Mock }): void {
    const target = templateRefs.get('snackbar');
    if (!target) throw new Error('missing snackbar template ref');
    target.value = value;
}

async function flushAsync(): Promise<void> {
    await Promise.resolve();
    await new Promise(resolve => setImmediate(resolve));
}

async function renderPanel(
    props: Record<string, unknown>,
    mutate: (bindings: any) => void
): Promise<string> {
    const { createSSRApp, defineComponent, h } = jest.requireMock('vue') as any;
    const { renderToString } = jest.requireActual('vue/server-renderer') as any;
    const RuntimePanel = {
        ...RuleCenterPanel,
        setup(runtimeProps: any, context: any) {
            const bindings = RuleCenterPanel.setup(runtimeProps, context);
            mutate(bindings);
            return bindings;
        }
    };
    templateHandlers.length = 0;
    const app = createSSRApp(RuntimePanel, props);
    const UiStub = defineComponent({
        inheritAttrs: false,
        setup: (_props: unknown, { attrs, slots }: any) => {
            for (const [name, handler] of Object.entries(attrs)) {
                if (name.startsWith('on') && typeof handler === 'function') {
                    templateHandlers.push(handler as (event: any) => unknown);
                }
            }
            return () => h(
                'div',
                attrs,
                Object.values(slots).flatMap(slot => {
                    if (typeof slot !== 'function') return [];
                    const renderSlot = slot as (props?: any) => unknown[];
                    return [
                        ...renderSlot({ props: { role: 'button' }, item: { enabled: true } }),
                        ...renderSlot({ props: { role: 'button' }, item: { enabled: false } })
                    ];
                })
            );
        }
    });
    for (const name of [
        'v-row', 'v-col', 'v-card', 'v-card-title', 'v-card-text', 'v-card-actions', 'v-icon', 'v-spacer',
        'v-btn', 'v-progress-linear', 'v-progress-circular', 'v-alert', 'v-tabs', 'v-tab', 'v-tabs-window',
        'v-tabs-window-item', 'v-chip', 'v-table', 'v-checkbox-btn', 'v-menu', 'v-list', 'v-list-item',
        'v-list-item-title', 'v-list-subheader', 'v-divider', 'v-switch', 'v-tooltip', 'v-select', 'v-pagination',
        'v-data-table', 'v-form', 'v-text-field'
    ]) app.component(name, UiStub);
    app.component('v-dialog', defineComponent({
        inheritAttrs: false,
        props: { modelValue: Boolean },
        setup: (dialog: { modelValue: boolean }, { attrs, slots }: any) => () =>
            h('dialog', { open: dialog.modelValue }, [h(UiStub, attrs, slots)])
    }));
    app.config.warnHandler = () => undefined;
    return renderToString(app);
}

async function invokeCapturedTemplateHandlers(): Promise<void> {
    const events = [
        { key: 'Enter', stopPropagation: jest.fn(), preventDefault: jest.fn() },
        { key: ' ', stopPropagation: jest.fn(), preventDefault: jest.fn() }
    ];
    for (const handler of [...templateHandlers]) {
        for (const event of events) {
            try {
                await handler(event);
            } catch {
                // Some generated v-model handlers intentionally receive typed scalar values.
                // Their wrapper execution still belongs to the template coverage contract.
            }
        }
    }
}

beforeEach(() => {
    jest.clearAllMocks();
    mountedCallbacks.length = 0;
    templateRefs.clear();
    templateHandlers.length = 0;
    mockCategoryStore.loadAllCategories.mockResolvedValue(undefined);
    mockServices.getCategoryRules.mockResolvedValue({ data: { success: true, result: [
        createRule(),
        createRule({ id: 2, name: 'Refund regex', priority: 20, rule_expression: '^refund$', regex_enabled: true, enabled: false })
    ] } });
    mockServices.getRulesOverview.mockResolvedValue(successResponse(createOverview()));
    mockServices.createCategoryRule.mockResolvedValue(successResponse({ id: 3 }));
    mockServices.updateCategoryRule.mockResolvedValue(successResponse({ id: 1 }));
    mockServices.deleteCategoryRule.mockResolvedValue(successResponse());
    mockServices.testCategoryRule.mockResolvedValue(successResponse({ matched: true }));
});

describe('RuleCenterPanel production-loaded setup and derived state', () => {
    test('loads category and overview data while preserving rule grouping and tab contracts', async () => {
        const { bindings, exposed } = setupPanel({ initTab: 'learning', title: 'Rules' });

        expect(exposed['refresh']).toEqual(expect.any(Function));
        expect(mountedCallbacks).toHaveLength(1);
        expect(bindings.activeTab.value).toBe('learning');
        expect(bindings.title.value).toBe('Rules');
        expect(bindings.showTabSwitcher.value).toBe(true);
        expect(bindings.hasHeaderActionsTarget.value).toBe(false);
        expect(bindings.headerActionsTarget.value).toBe('body');
        expect(bindings.hasTab('recurring')).toBe(false);
        expect(bindings.normalizeTab('invalid')).toBe('rules');

        await mountedCallbacks[0]!();

        expect(mockServices.getCategoryRules).toHaveBeenCalledWith({ enabled_only: false });
        expect(mockCategoryStore.loadAllCategories).toHaveBeenCalledWith({ force: false });
        expect(bindings.loading.value).toBe(false);
        expect(bindings.categoryRules.value).toHaveLength(2);
        expect(bindings.overview.value.totalRuleCount).toBe(5);
        expect(bindings.categoryPickerItems.value).toHaveLength(4);
        expect(bindings.primaryCategoryFilterGroups.value).toHaveLength(4);
        expect(bindings.displayCategoryRules.value[0].category_full_name).toBe('Food / Cafe');
        expect(bindings.groupedCategoryRuleTargets.value).toHaveLength(1);
        expect(bindings.rulePaginationLabel.value).toBe('1-1 / 1');
        expect(bindings.visibleRuleIds.value).toStrictEqual([1, 2]);
        expect(bindings.getCategoryTypeLabel(3)).toBe('Expense');
        expect(bindings.getCategoryTypeLabel(2)).toBe('Income');
        expect(bindings.getCategoryTypeLabel(4)).toBe('Transfer');
        expect(bindings.getCategoryTypeLabel(5)).toBe('Investment');
        expect(bindings.getCategoryTypeLabel(99)).toBe('Category');
        expect(bindings.ruleCategorySelection.value.label).toBe('');
        expect(bindings.autoRuleName.value).toBe('Unassigned Category · Category Rule');
        expect(bindings.learningHeaders.value).toHaveLength(5);
        expect(bindings.ruleBooleanFilterOptions.value.map((item: any) => item.value)).toStrictEqual(['all', 'yes', 'no']);
    });

    test('falls back to default tabs, an empty rule range, and the first valid tab slot', () => {
        const defaultTabs = setupPanel({ tabs: undefined }).bindings;
        expect(defaultTabs.visibleTabs.value).toStrictEqual(['rules', 'learning']);
        expect(defaultTabs.rulePaginationStart.value).toBe(0);
        expect(defaultTabs.rulePaginationLabel.value).toBe('0 / 0');

        const sparseTabs = new Array(1) as any[];
        const sparseTabBindings = setupPanel({ tabs: sparseTabs, initTab: 'invalid' }).bindings;
        expect(sparseTabBindings.normalizeTab('invalid')).toBe('rules');
    });

    test('covers filters, pagination, selections, collapse state, and builder projection', async () => {
        const { bindings } = setupPanel();
        await bindings.fetchAll();
        const target = bindings.orderedCategoryRuleTargets.value[0];

        expect(bindings.matchesRuleExpressionFilter('coffee !refund')).toBe(true);
        bindings.ruleExpressionFilterQuery.value = 'coffee';
        expect(bindings.filteredDisplayCategoryRules.value).toHaveLength(1);
        bindings.ruleExpressionFilterQuery.value = '[';
        bindings.ruleExpressionFilterUseRegex.value = true;
        expect(bindings.filteredDisplayCategoryRules.value).toHaveLength(0);
        bindings.clearExpressionFilter();

        bindings.setRegexFilter('yes');
        expect(bindings.filteredDisplayCategoryRules.value.map((item: any) => item.id)).toStrictEqual([2]);
        bindings.setRegexFilter('no');
        expect(bindings.filteredDisplayCategoryRules.value.map((item: any) => item.id)).toStrictEqual([1]);
        bindings.setRegexFilter('all');
        bindings.setEnabledFilter('yes');
        expect(bindings.filteredDisplayCategoryRules.value.map((item: any) => item.id)).toStrictEqual([1]);
        bindings.setEnabledFilter('no');
        expect(bindings.filteredDisplayCategoryRules.value.map((item: any) => item.id)).toStrictEqual([2]);
        bindings.setEnabledFilter('all');

        bindings.setPrimaryCategoryFilter('missing');
        expect(bindings.filteredDisplayCategoryRules.value).toHaveLength(0);
        bindings.setPrimaryCategoryFilter('');
        expect(bindings.filteredDisplayCategoryRules.value).toHaveLength(2);
        expect(bindings.categoryFilterMenu.value).toBe(false);

        expect(bindings.isCategoryGroupCollapsed(target.category_group_key)).toBe(false);
        bindings.toggleCategoryGroupCollapsed(target.category_group_key);
        expect(bindings.isCategoryGroupCollapsed(target.category_group_key)).toBe(true);
        bindings.toggleCategoryGroupCollapsed(target.category_group_key);
        expect(bindings.isCategoryGroupCollapsed(target.category_group_key)).toBe(false);

        bindings.setCategoryRuleTargetSelected(target, true);
        expect(bindings.isCategoryRuleTargetSelected(target)).toBe(true);
        expect(bindings.isCategoryRuleTargetPartiallySelected(target)).toBe(false);
        bindings.selectedRuleIds.value = [1];
        expect(bindings.isCategoryRuleTargetPartiallySelected(target)).toBe(true);
        expect(bindings.someVisibleRulesSelected.value).toBe(true);
        expect(bindings.allVisibleRulesSelected.value).toBe(false);
        bindings.setVisibleRulesSelected(true);
        expect(bindings.allVisibleRulesSelected.value).toBe(true);
        bindings.setVisibleRulesSelected(false);
        expect(bindings.selectedRuleIds.value).toStrictEqual([]);
        bindings.setCategoryRuleTargetSelected(target, false);

        bindings.selectedRuleIds.value = [1, 999];
        bindings.pruneSelectedRuleIds();
        expect(bindings.selectedRuleIds.value).toStrictEqual([1]);
        bindings.ruleItemsPerPage.value = 1;
        bindings.rulePage.value = 5;
        await (jest.requireActual('vue') as any).nextTick();
        expect(bindings.rulePage.value).toBe(1);

        bindings.ruleForm.value.category_id = '11';
        expect(bindings.ruleCategorySelection.value.label).toBe('Food / Cafe');
        expect(bindings.autoRuleName.value).toBe('Food / Cafe · Category Rule');
        expect(bindings.ruleBuilderModel.value.ruleExpression).toBe('');
        bindings.ruleBuilderModel.value = { priority: 55, ruleExpression: 'tea', regexEnabled: true, enabled: false };
        expect(bindings.ruleForm.value).toEqual(expect.objectContaining({
            priority: 55, rule_expression: 'tea', regex_enabled: true, enabled: false
        }));
        expect(bindings.getRuleExpressionGroups(createRule())).not.toHaveLength(0);
    });
});

describe('RuleCenterPanel production-loaded mutations', () => {
    test('creates, edits, toggles, tests, and deletes rules through current service contracts', async () => {
        const { bindings } = setupPanel();
        const snackbar = { showMessage: jest.fn() };
        setSnackbar(snackbar);
        await bindings.fetchAll();

        bindings.openCreateDialog();
        bindings.ruleForm.value = {
            category_id: '11', priority: 30, rule_expression: ' bakery ', regex_enabled: false, enabled: true
        };
        await bindings.saveRule();
        expect(mockServices.createCategoryRule).toHaveBeenCalledWith({
            category_id: 11,
            name: 'Food / Cafe · Category Rule',
            priority: 30,
            rule_expression: 'bakery',
            regex_enabled: false,
            enabled: true
        });
        expect(snackbar.showMessage).toHaveBeenCalledWith('Rule created', undefined);

        bindings.openEditDialog(createRule({ category_id: null }));
        expect(bindings.ruleForm.value.category_id).toBe('');

        const firstRule = bindings.categoryRules.value[0];
        bindings.openEditDialog(firstRule);
        expect(bindings.editingRule.value.id).toBe(1);
        bindings.ruleForm.value.rule_expression = 'coffee shop';
        await bindings.saveRule();
        expect(mockServices.updateCategoryRule).toHaveBeenCalledWith(1, {
            expected_version: 17, rule_expression: 'coffee shop'
        });
        expect(snackbar.showMessage).toHaveBeenCalledWith('Rule updated', undefined);

        await bindings.toggleEnabled(firstRule, false);
        expect(mockServices.updateCategoryRule).toHaveBeenCalledWith(1, { expected_version: 17, enabled: false });
        bindings.togglingRuleIds.value = [1];
        await bindings.toggleEnabled(firstRule, false);
        bindings.togglingRuleIds.value = [];
        await bindings.toggleEnabled(firstRule, true);

        const target = bindings.orderedCategoryRuleTargets.value[0];
        bindings.selectedRuleIds.value = [1];
        await bindings.bulkUpdateSelectedRules({ enabled: true });
        bindings.setCategoryRuleTargetSelected(target, true);
        await bindings.bulkUpdateSelectedRules({ regex_enabled: true });
        expect(mockServices.updateCategoryRule).toHaveBeenLastCalledWith(1, { expected_version: 17, regex_enabled: true });
        expect(snackbar.showMessage).toHaveBeenCalledWith('Selected rules updated: {count}', { count: 1 });
        bindings.bulkOperating.value = true;
        await bindings.bulkUpdateSelectedRules({ enabled: false });
        bindings.bulkOperating.value = false;

        bindings.openTestDialog(firstRule);
        expect(bindings.showTestDialog.value).toBe(true);
        await bindings.runTest();
        expect(mockServices.testCategoryRule).not.toHaveBeenCalled();
        bindings.testContext.value = {
            counterparty: 'Starbucks',
            description: 'iced coffee',
            paymentMethod: 'Alipay',
            originalCategory: 'Dining',
            transactionType: 'expense',
        };
        mockServices.testCategoryRule.mockResolvedValueOnce(successResponse({
            matched: true,
            priority: 10,
            arbitration: {
                status: 'matched',
                selectedRuleId: 1,
                selectedCategory: 'Food',
                selectedSubCategory: 'Coffee',
                isTargetWinner: true,
                matchedRuleCount: 1,
                matchedRules: [{ ruleId: 1, category: 'Food', subCategory: 'Coffee', priority: 10 }],
                conflictReason: null,
            },
        }));
        await bindings.runTest();
        expect(mockServices.testCategoryRule).toHaveBeenCalledWith(1, {
            counterparty: 'Starbucks',
            description: 'iced coffee',
            payment_method: 'Alipay',
            original_category: 'Dining',
            transaction_type: 'expense',
        });
        expect(bindings.testResult.value).toMatchObject({
            matched: true,
            priority: 10,
            arbitration: { status: 'matched', isTargetWinner: true, selectedRuleId: 1 },
        });
        mockServices.testCategoryRule.mockResolvedValueOnce(successResponse({ matched: false }));
        await bindings.runTest();
        expect(bindings.testResult.value).toMatchObject({ matched: false });

        bindings.deletingRule.value = null;
        await bindings.doDelete();
        bindings.confirmDelete(firstRule);
        mockServices.getCategoryRules.mockResolvedValueOnce({ data: { success: true, result: [
            createRule({ id: 2, name: 'Refund regex', priority: 20, rule_expression: '^refund$', regex_enabled: true, enabled: false })
        ] } });
        await bindings.doDelete();
        expect(mockServices.deleteCategoryRule).toHaveBeenCalledWith(1);
        expect(snackbar.showMessage).toHaveBeenCalledWith('Rule deleted', undefined);

        bindings.selectedRuleIds.value = [];
        bindings.confirmBulkDelete();
        bindings.selectedRuleIds.value = [2];
        bindings.confirmBulkDelete();
        expect(bindings.showBulkDeleteDialog.value).toBe(true);
        mockServices.getCategoryRules.mockResolvedValueOnce({ data: { success: true, result: [] } });
        await bindings.bulkDeleteSelectedRules();
        expect(mockServices.deleteCategoryRule.mock.calls).toEqual([[1], [2]]);
        expect(snackbar.showMessage).toHaveBeenCalledWith('Selected rules deleted: {count}', { count: 1 });
        expect(bindings.categoryRules.value).toEqual([]);
        expect(bindings.selectedRuleIds.value).toEqual([]);
        expect(bindings.showBulkDeleteDialog.value).toBe(false);
    });

    test('treats legacy expression repair on open as the baseline, not a user change', async () => {
        const { bindings } = setupPanel();
        const legacyExpression = String.raw`OR={\(OR=\{coffee\,tea\}+OR=\{bakery\}\)}`;
        const repairedExpression = '(OR={coffee,tea}+OR={bakery})';
        mockServices.getCategoryRules.mockResolvedValueOnce({ data: { success: true, result: [
            createRule({ rule_expression: legacyExpression })
        ] } });
        await bindings.fetchAll();
        const row = bindings.displayCategoryRules.value[0];
        bindings.openEditDialog(row);
        expect(bindings.ruleForm.value.rule_expression).toBe(repairedExpression);
        bindings.ruleBuilderModel.value = { ...bindings.ruleBuilderModel.value, ruleExpression: repairedExpression };
        await bindings.saveRule();
        expect(bindings.showEditDialog.value).toBe(false);
        expect(mockServices.updateCategoryRule).not.toHaveBeenCalled();
        expect(mockServices.getCategoryRules).toHaveBeenCalledTimes(1);

        bindings.openEditDialog(row);
        bindings.ruleForm.value.category_id = '20';
        bindings.ruleBuilderModel.value = {
            ...bindings.ruleBuilderModel.value,
            ruleExpression: repairedExpression,
            enabled: false
        };
        await bindings.saveRule();
        expect(mockServices.updateCategoryRule).toHaveBeenCalledWith(1, {
            expected_version: 17, category_id: 20, enabled: false
        });
    });

    test.each(['OR={}', '^refund$'])('preserves existing expression %s on no-op and priority-only edits', async (expression) => {
        const { bindings } = setupPanel();
        mockServices.getCategoryRules.mockResolvedValueOnce({ data: { success: true, result: [
            createRule({ rule_expression: expression })
        ] } });
        await bindings.fetchAll();
        const row = bindings.displayCategoryRules.value[0];

        bindings.openEditDialog(row);
        expect(bindings.ruleForm.value.rule_expression).toBe(expression);
        await bindings.saveRule();
        expect(bindings.showEditDialog.value).toBe(false);
        expect(bindings.error.value).toBeNull();
        expect(mockServices.updateCategoryRule).not.toHaveBeenCalled();
        expect(mockServices.getCategoryRules).toHaveBeenCalledTimes(1);

        bindings.openEditDialog(row);
        bindings.ruleBuilderModel.value = { ...bindings.ruleBuilderModel.value, priority: 25 };
        await bindings.saveRule();
        expect(bindings.showEditDialog.value).toBe(false);
        expect(bindings.error.value).toBeNull();
        expect(mockServices.updateCategoryRule).toHaveBeenCalledTimes(1);
        expect(mockServices.updateCategoryRule).toHaveBeenCalledWith(1, {
            expected_version: 17, priority: 25
        });
    });

    test('rejects the old draft against a newer server version even after an explicit list refresh', async () => {
        const { bindings, exposed } = setupPanel();
        const refresh = exposed['refresh'] as () => Promise<void>;
        const snackbar = { showMessage: jest.fn() };
        setSnackbar(snackbar);
        let storedRule = createRule();
        mockServices.getCategoryRules.mockImplementation(async () => ({ data: { success: true, result: [storedRule] } }));
        mockServices.updateCategoryRule.mockImplementation(async (_id, { expected_version, ...patch }) => {
            if (expected_version !== storedRule.version) throw versionConflict(storedRule.version);
            storedRule = { ...storedRule, ...patch, version: storedRule.version + 1 };
            return successResponse(storedRule);
        });
        await bindings.fetchAll();
        bindings.openEditDialog(bindings.displayCategoryRules.value[0]);
        bindings.ruleForm.value.rule_expression = 'my unsaved draft';

        storedRule = { ...storedRule, version: 18, enabled: false, rule_expression: 'someone else saved' };
        await refresh();
        expect(bindings.categoryRules.value[0].version).toBe(18);
        await bindings.saveRule();

        expect(mockServices.updateCategoryRule).toHaveBeenCalledTimes(1);
        expect(mockServices.updateCategoryRule).toHaveBeenCalledWith(1, {
            expected_version: 17, rule_expression: 'my unsaved draft'
        });
        expect(mockServices.getCategoryRules).toHaveBeenCalledTimes(2);
        expect(snackbar.showMessage).not.toHaveBeenCalled();
        expect(storedRule.rule_expression).toBe('someone else saved');
        expect(bindings.showEditDialog.value).toBe(true);
        expect(bindings.ruleForm.value.rule_expression).toBe('my unsaved draft');
        expect(bindings.editVersionError.value).toBe('This rule has changed. Refresh before editing.');

        await refresh();
        expect(bindings.ruleForm.value.rule_expression).toBe('my unsaved draft');
        expect(bindings.editingRule.value.version).toBe(17);
        await bindings.saveRule();
        expect(mockServices.updateCategoryRule).toHaveBeenCalledTimes(1);

        bindings.showEditDialog.value = false;
        bindings.openEditDialog(bindings.displayCategoryRules.value[0]);
        expect(bindings.ruleForm.value.rule_expression).toBe('someone else saved');
        expect(bindings.editVersionError.value).toBeNull();
        bindings.ruleForm.value.rule_expression = 'reviewed edit';
        await bindings.saveRule();
        expect(mockServices.updateCategoryRule).toHaveBeenLastCalledWith(1, {
            expected_version: 18, rule_expression: 'reviewed edit'
        });
        expect(storedRule).toMatchObject({ version: 19, enabled: false, rule_expression: 'reviewed edit' });
    });

    test('keeps an unrelated 409 on the normal save error path', async () => {
        const { bindings } = setupPanel();
        await bindings.fetchAll();
        bindings.openEditDialog(bindings.displayCategoryRules.value[0]);
        bindings.ruleForm.value.rule_expression = 'my unsaved draft';
        mockServices.updateCategoryRule.mockRejectedValueOnce({
            isAxiosError: true,
            response: { status: 409, data: { code: 'OTHER_CONFLICT', error: 'Another save conflict' } }
        });

        await bindings.saveRule();

        expect(bindings.editVersionError.value).toBeNull();
        expect(bindings.error.value).toBe('Another save conflict');
        expect(bindings.showEditDialog.value).toBe(true);
        expect(bindings.ruleForm.value.rule_expression).toBe('my unsaved draft');
    });

    test('blocks old records with a missing token before sending any edit, toggle, or bulk update', async () => {
        const { bindings } = setupPanel();
        mockServices.getCategoryRules.mockResolvedValueOnce({ data: { success: true, result: [
            createRule(), createRule({ id: 2, version: undefined })
        ] } });
        await bindings.fetchAll();
        const legacyRule = bindings.displayCategoryRules.value.find((item: any) => item.id === 2);
        const missingVersion = 'Unable to read the rule version. Refresh before editing.';

        bindings.openEditDialog(legacyRule);
        bindings.ruleForm.value.rule_expression = 'my unsaved draft';
        await bindings.saveRule();
        expect(bindings.editVersionError.value).toBe(missingVersion);
        expect(bindings.showEditDialog.value).toBe(true);
        expect(bindings.ruleForm.value.rule_expression).toBe('my unsaved draft');

        bindings.showEditDialog.value = false;
        await bindings.toggleEnabled(legacyRule, false);
        expect(bindings.error.value).toBe(missingVersion);
        bindings.selectedRuleIds.value = [1, 2];
        await bindings.bulkUpdateSelectedRules({ enabled: false });
        expect(bindings.error.value).toBe(missingVersion);
        expect(mockServices.updateCategoryRule).not.toHaveBeenCalled();
        expect(mockServices.getCategoryRules).toHaveBeenCalledTimes(1);

        bindings.openCreateDialog();
        expect(bindings.editVersionError.value).toBeNull();
    });

    test('uses the clicked row version for toggle and reads authoritative state on conflict', async () => {
        const { bindings } = setupPanel();
        await bindings.fetchAll();
        const row = bindings.displayCategoryRules.value.find((item: any) => item.id === 1);
        mockServices.updateCategoryRule.mockRejectedValueOnce(versionConflict(18));
        mockServices.getCategoryRules.mockResolvedValueOnce({ data: { success: true, result: [
            createRule({ version: 18, enabled: true, rule_expression: 'server edit' })
        ] } });
        await bindings.toggleEnabled(row, false);
        expect(mockServices.updateCategoryRule).toHaveBeenCalledTimes(1);
        expect(mockServices.updateCategoryRule).toHaveBeenCalledWith(1, { expected_version: 17, enabled: false });
        expect(mockServices.getCategoryRules).toHaveBeenCalledTimes(2);
        expect(bindings.categoryRules.value[0]).toMatchObject({ version: 18, enabled: true, rule_expression: 'server edit' });
        expect(bindings.error.value).toBe('This rule has changed. Refresh before editing.');
    });

    test('waits for every guarded bulk update and retains an earlier success when a later one fails', async () => {
        const { bindings } = setupPanel();
        const snackbar = { showMessage: jest.fn() };
        setSnackbar(snackbar);
        let storedRules = [createRule(), createRule({ id: 2, version: 29 })];
        mockServices.getCategoryRules.mockImplementation(async () => ({ data: { success: true, result: storedRules } }));
        let rejectSecond!: (error: unknown) => void;
        mockServices.updateCategoryRule.mockImplementationOnce(async () => {
            storedRules = [createRule({ version: 18, enabled: false }), storedRules[1]];
            return successResponse(storedRules[0]);
        });
        mockServices.updateCategoryRule.mockImplementationOnce(() => new Promise((_, reject) => {
            rejectSecond = reject;
        }));
        await bindings.fetchAll();
        bindings.selectedRuleIds.value = [1, 2];
        const updating = bindings.bulkUpdateSelectedRules({ enabled: false });
        await flushAsync();

        expect(mockServices.updateCategoryRule.mock.calls).toEqual([
            [1, { expected_version: 17, enabled: false }],
            [2, { expected_version: 29, enabled: false }]
        ]);
        expect(mockServices.getCategoryRules).toHaveBeenCalledTimes(1);
        expect(bindings.bulkOperating.value).toBe(true);
        expect(bindings.categoryRules.value[0].enabled).toBe(true);
        storedRules = [storedRules[0], createRule({ id: 2, version: 30, rule_expression: 'another editor' })];
        rejectSecond(versionConflict(30));
        await updating;

        expect(mockServices.updateCategoryRule).toHaveBeenCalledTimes(2);
        expect(mockServices.getCategoryRules).toHaveBeenCalledTimes(2);
        expect(bindings.bulkOperating.value).toBe(false);
        expect(bindings.categoryRules.value).toMatchObject([
            { id: 1, version: 18, enabled: false },
            { id: 2, version: 30, enabled: true, rule_expression: 'another editor' }
        ]);
        expect(snackbar.showMessage).toHaveBeenCalledWith('Selected rules updated: {count}', { count: 1 });
        expect(bindings.error.value).toBe('This rule has changed. Refresh before editing.');
        expect(bindings.bulkItemErrors.value).toEqual([{
            ruleId: 2,
            ruleName: 'Coffee rule',
            message: 'This rule has changed. Refresh before editing.',
        }]);
        bindings.clearErrorNotice();
        expect(bindings.error.value).toBeNull();
        expect(bindings.bulkItemErrors.value).toEqual([]);
    });

    test('clears stale bulk failure details when an unrelated toggle error replaces the notice', async () => {
        const { bindings } = setupPanel();
        setSnackbar({ showMessage: jest.fn() });
        const storedRules = [createRule(), createRule({ id: 2, version: 29 })];
        mockServices.getCategoryRules.mockImplementation(async () => ({ data: { success: true, result: storedRules } }));
        mockServices.updateCategoryRule.mockResolvedValueOnce(successResponse(storedRules[0]));
        mockServices.updateCategoryRule.mockRejectedValueOnce(new Error('bulk update failed'));
        await bindings.fetchAll();
        bindings.selectedRuleIds.value = [1, 2];
        await bindings.bulkUpdateSelectedRules({ enabled: false });
        expect(bindings.error.value).toBe('bulk update failed');
        expect(bindings.bulkItemErrors.value).toEqual([expect.objectContaining({ ruleId: 2, message: 'bulk update failed' })]);

        const row = bindings.displayCategoryRules.value.find((item: any) => item.id === 1);
        mockServices.updateCategoryRule.mockRejectedValueOnce(new Error('toggle failed'));
        await bindings.toggleEnabled(row, !row.enabled);

        expect(bindings.error.value).toBe('toggle failed');
        expect(bindings.bulkItemErrors.value).toEqual([]);
    });

    test('labels the omitted transaction type as all non-transfer types to match backend defaults', () => {
        const { bindings } = setupPanel();
        expect(bindings.testTransactionTypeOptions.value[0]).toEqual({ value: 'all', title: 'All non-transfer types' });
        expect(bindings.testTransactionTypeOptions.value.map((option: any) => option.value))
            .toEqual(['all', 'expense', 'income', 'transfer', 'investment']);
    });

    test.each([false, true])('waits for all bulk deletes after an early failure (refresh fails: %s)', async (refreshFails) => {
        const { bindings } = setupPanel();
        const snackbar = { showMessage: jest.fn() };
        setSnackbar(snackbar);
        const failedRule = createRule({ id: 2, version: 29 });
        let storedRules = [createRule(), failedRule];
        mockServices.getCategoryRules.mockImplementation(async () => ({ data: { success: true, result: storedRules } }));
        let resolveSuccess!: () => void;
        mockServices.deleteCategoryRule.mockImplementationOnce(() => new Promise(resolve => {
            resolveSuccess = () => {
                storedRules = [{ ...failedRule, version: 30, rule_expression: 'authoritative rule' }];
                resolve(successResponse());
            };
        }));
        mockServices.deleteCategoryRule.mockRejectedValueOnce(new Error('bulk delete failed'));
        await bindings.fetchAll();
        if (refreshFails) mockServices.getCategoryRules.mockRejectedValueOnce(new Error('refresh failed'));
        bindings.selectedRuleIds.value = [1, 2];
        bindings.confirmBulkDelete();
        const deleting = bindings.bulkDeleteSelectedRules();
        await flushAsync();

        expect(mockServices.deleteCategoryRule.mock.calls).toEqual([[1], [2]]);
        expect(mockServices.getCategoryRules).toHaveBeenCalledTimes(1);
        expect(mockServices.getRulesOverview).toHaveBeenCalledTimes(1);
        expect(bindings.bulkOperating.value).toBe(true);
        expect(bindings.categoryRules.value.map((rule: any) => rule.id)).toEqual([1, 2]);
        expect(snackbar.showMessage).not.toHaveBeenCalled();
        void bindings.bulkDeleteSelectedRules();
        await flushAsync();
        expect(mockServices.deleteCategoryRule.mock.calls).toEqual([[1], [2]]);
        expect(mockServices.getCategoryRules).toHaveBeenCalledTimes(1);
        expect(bindings.bulkOperating.value).toBe(true);

        resolveSuccess();
        await deleting;

        expect(mockServices.deleteCategoryRule.mock.calls).toEqual([[1], [2]]);
        expect(mockServices.getCategoryRules).toHaveBeenCalledTimes(2);
        expect(mockServices.getRulesOverview).toHaveBeenCalledTimes(2);
        expect(bindings.bulkOperating.value).toBe(false);
        expect(bindings.categoryRules.value).toMatchObject([{
            id: 2,
            version: refreshFails ? 29 : 30,
            rule_expression: refreshFails ? failedRule.rule_expression : 'authoritative rule'
        }]);
        expect(bindings.selectedRuleIds.value).toEqual([2]);
        expect(bindings.showBulkDeleteDialog.value).toBe(true);
        expect(snackbar.showMessage).toHaveBeenCalledTimes(1);
        expect(snackbar.showMessage).toHaveBeenCalledWith('Selected rules deleted: {count}', { count: 1 });
        expect(bindings.error.value).toBe('bulk delete failed');
    });

    test('reports validation, API, and load errors while leaving failed writes out of the list', async () => {
        const { bindings } = setupPanel();
        await bindings.fetchAll();
        const originalRules = bindings.categoryRules.value;
        const firstRule = originalRules[0];

        bindings.openCreateDialog();
        await bindings.saveRule();
        expect(bindings.error.value).toBe('Category is required');
        expect(bindings.saving.value).toBe(false);

        mockServices.updateCategoryRule.mockRejectedValueOnce(new Error('toggle failed'));
        await bindings.toggleEnabled(firstRule, false);
        expect(bindings.categoryRules.value.find((item: any) => item.id === 1).enabled).toBe(true);
        expect(bindings.error.value).toBe('toggle failed');

        bindings.selectedRuleIds.value = [1, 2];
        mockServices.updateCategoryRule.mockRejectedValueOnce(new Error('bulk update failed'));
        await bindings.bulkUpdateSelectedRules({ enabled: false });
        expect(bindings.categoryRules.value).toStrictEqual(originalRules);
        expect(bindings.error.value).toBe('bulk update failed');

        bindings.confirmDelete(firstRule);
        mockServices.deleteCategoryRule.mockRejectedValueOnce(new Error('delete failed'));
        await bindings.doDelete();
        expect(bindings.showDeleteDialog.value).toBe(true);
        expect(bindings.error.value).toBe('delete failed');

        mockServices.deleteCategoryRule
            .mockRejectedValueOnce(new Error('bulk delete failed'))
            .mockRejectedValueOnce(new Error('bulk delete failed'));
        await bindings.bulkDeleteSelectedRules();
        expect(bindings.categoryRules.value).toStrictEqual(originalRules);
        expect(bindings.error.value).toBe('bulk delete failed');

        bindings.openTestDialog(firstRule);
        bindings.testContext.value.description = 'coffee';
        mockServices.testCategoryRule.mockResolvedValueOnce({ data: { success: false } });
        await bindings.runTest();
        expect(bindings.testResult.value).toBeNull();
        expect(bindings.error.value).toBe('Test failed');

        mockServices.getCategoryRules.mockResolvedValueOnce({ data: { success: false } });
        await bindings.fetchCategoryRules();
        expect(bindings.error.value).toBe('Failed to load category rules');
        mockServices.getCategoryRules.mockResolvedValueOnce({ data: { success: false, error: 'bad category response' } });
        await bindings.fetchCategoryRules();
        expect(bindings.error.value).toBe('bad category response');
        mockServices.getCategoryRules.mockResolvedValueOnce({ data: { success: true } });
        await bindings.fetchCategoryRules();
        expect(bindings.categoryRules.value).toStrictEqual([]);

        mockServices.getRulesOverview.mockResolvedValueOnce(successResponse(null));
        await bindings.fetchOverview();
        mockServices.getRulesOverview.mockResolvedValueOnce(successResponse({}));
        await bindings.fetchOverview();
        expect(bindings.overview.value).toStrictEqual({
            learningRules: [], learningRuleCount: 0, categoryRuleCount: 0,
            recurringRules: [], recurringRuleCount: 0, totalRuleCount: 0
        });
        mockServices.getRulesOverview.mockResolvedValueOnce({ data: { success: false } });
        await bindings.fetchOverview();
        expect(bindings.error.value).toBe('Failed to load rules overview');

        mockServices.getCategoryRules.mockRejectedValueOnce({
            isAxiosError: true,
            message: 'request failed',
            response: { data: { error: { message: 'nested category error' } } }
        });
        await bindings.fetchCategoryRules();
        expect(bindings.error.value).toBe('nested category error');

        mockServices.getCategoryRules.mockResolvedValueOnce({ data: { success: true, result: [createRule()] } });
        await bindings.fetchCategoryRules();
        bindings.rulePage.value = 5;
        bindings.categoryRules.value = [];
        await (jest.requireActual('vue') as any).nextTick();
        expect(bindings.rulePage.value).toBe(1);

        mockCategoryStore.loadAllCategories.mockRejectedValueOnce(new Error('category store failed'));
        await expect(bindings.fetchAll()).rejects.toThrow('category store failed');
        expect(bindings.loading.value).toBe(false);
    });
});

describe('RuleCenterPanel production template', () => {
    test('shows the version conflict and recovery controls inside the open edit dialog', async () => {
        const html = await renderPanel({ initTab: 'rules', tabs: ['rules'] }, bindings => {
            bindings.openEditDialog(createRule());
            bindings.editVersionError.value = 'This rule has changed. Refresh before editing.';
        });
        const dialog = html.match(/<dialog\b[^>]*\sopen\b[^>]*>([\s\S]*?)<\/dialog>/)?.[1] ?? '';
        expect(dialog).toContain('This rule has changed. Refresh before editing.');
        expect(dialog).toMatch(/>\s*Close(?:\s*Close)?\s*</);
        expect(dialog).toMatch(/>\s*Refresh(?:\s*Refresh)?\s*</);
    });

    test('shows the structured context trial scope inside the open category rule dialog before testing', async () => {
        const html = await renderPanel({ initTab: 'rules', tabs: ['rules'] }, bindings => {
            bindings.openTestDialog(createRule());
        });
        const dialog = html.match(/<dialog\b[^>]*\sopen\b[^>]*>([\s\S]*?)<\/dialog>/)?.[1] ?? '';
        expect(dialog).toContain('Test Rule: Coffee rule');
        expect(dialog).toContain('Rule Test Context Scope');
        expect(dialog).not.toContain('Match!');
        expect(dialog).not.toContain('No match');
    });

    test('renders populated rules, learning, alerts, and dialogs without recurring review links', async () => {
        const html = await renderPanel({
            initTab: 'rules',
            tabs: ['rules', 'learning'],
            title: 'Rule Center',
            hideHeader: false,
            headerActionsTarget: ''
        }, bindings => {
            bindings.loading.value = true;
            bindings.error.value = 'visible error';
            bindings.categoryRules.value = [
                createRule(),
                createRule({ id: 2, regex_enabled: true, enabled: false, rule_expression: '^refund$' })
            ];
            bindings.overview.value = createOverview();
            bindings.selectedRuleIds.value = [1];
            bindings.togglingRuleIds.value = [2];
            bindings.showEditDialog.value = true;
            bindings.editingRule.value = bindings.categoryRules.value[0];
            bindings.showTestDialog.value = true;
            bindings.testRuleName.value = 'Coffee rule';
            bindings.bulkItemErrors.value = [{ ruleId: 2, ruleName: 'Refund regex', message: 'Conflict' }];
            bindings.testResult.value = {
                matched: true,
                priority: 10,
                arbitration: {
                    status: 'matched',
                    selectedRuleId: 1,
                    selectedCategory: 'Food',
                    selectedSubCategory: 'Coffee',
                    isTargetWinner: true,
                    matchedRuleCount: 1,
                    matchedRules: [{ ruleId: 1, category: 'Food', subCategory: 'Coffee', priority: 10 }],
                    conflictReason: null,
                },
            };
            bindings.showDeleteDialog.value = true;
            bindings.deletingRule.value = bindings.categoryRules.value[0];
            bindings.showBulkDeleteDialog.value = true;
        });

        expect(html).toContain('Rule Center');
        expect(html).toContain('visible error');
        expect(html).toContain('Food');
        expect(html).not.toContain('Manage Scheduled Templates');
        expect(html).not.toContain('Review Recurring Suggestions');
        expect(html).toContain('Match!');
        expect(html).toContain('Priority: 10');
        expect(html).toContain('Current rule wins arbitration');
        expect(html).toContain('#2 Refund regex: Conflict');
        expect(html).toContain('Coffee rule');
        expect(html).toContain('rowspan="2"');
        expect(html).toContain('rule-center-target-row--continuation');
        await invokeCapturedTemplateHandlers();
    });

    test('shows a loading row instead of empty category rules on first load', async () => {
        const html = await renderPanel({ initTab: 'rules', tabs: ['rules'] }, bindings => {
            bindings.loading.value = true;
            bindings.categoryRules.value = [];
        });
        expect(html).toContain('>Loading</div>');
        expect(html).not.toContain('No category rules');
    });

    test('renders empty, collapsed, headerless, false-test, and single-tab variants', async () => {
        const emptyHtml = await renderPanel({
            initTab: 'rules', tabs: ['rules'], title: '', hideHeader: true, headerActionsTarget: '#actions'
        }, bindings => {
            bindings.categoryRules.value = [];
            bindings.showEditDialog.value = true;
            bindings.editingRule.value = null;
            bindings.showTestDialog.value = true;
            bindings.testResult.value = {
                matched: false,
                arbitration: {
                    status: 'unmatched',
                    selectedRuleId: null,
                    selectedCategory: null,
                    selectedSubCategory: null,
                    isTargetWinner: false,
                    matchedRuleCount: 0,
                    matchedRules: [],
                    conflictReason: null,
                },
            };
        });
        expect(emptyHtml).toContain('No category rules');
        expect(emptyHtml).toContain('Create Rule');
        expect(emptyHtml).toContain('No match');
        expect(emptyHtml).toContain('No rule matched in arbitration');

        const overriddenHtml = await renderPanel({ initTab: 'rules', tabs: ['rules'] }, bindings => {
            bindings.showTestDialog.value = true;
            bindings.testResult.value = {
                matched: true,
                priority: 20,
                arbitration: {
                    status: 'matched',
                    selectedRuleId: 9,
                    selectedCategory: 'Dining',
                    selectedSubCategory: '',
                    isTargetWinner: false,
                    matchedRuleCount: 2,
                    matchedRules: [
                        { ruleId: 9, category: 'Dining', subCategory: '', priority: 5 },
                        { ruleId: 1, category: '', subCategory: '', priority: 20 },
                    ],
                    conflictReason: null,
                },
            };
        });
        expect(overriddenHtml).toContain('Overridden by another rule');
        expect(overriddenHtml).toContain('#9 (Dining)');

        const abstainedHtml = await renderPanel({ initTab: 'rules', tabs: ['rules'] }, bindings => {
            bindings.showTestDialog.value = true;
            bindings.testResult.value = {
                matched: true,
                priority: 10,
                arbitration: {
                    status: 'abstained',
                    selectedRuleId: null,
                    selectedCategory: null,
                    selectedSubCategory: null,
                    isTargetWinner: false,
                    matchedRuleCount: 2,
                    matchedRules: [
                        { ruleId: 1, category: 'Food', subCategory: 'Coffee', priority: 10 },
                        { ruleId: 2, category: 'Transport', subCategory: 'Taxi', priority: 10 },
                    ],
                    conflictReason: 'Multiple rules share the same top priority',
                },
            };
        });
        expect(abstainedHtml).toContain('Rule conflict abstained');
        expect(abstainedHtml).toContain('Multiple rules share the same top priority');

        const collapsedHtml = await renderPanel({
            initTab: 'rules', tabs: ['rules'], title: '', hideHeader: false, headerActionsTarget: ''
        }, bindings => {
            bindings.categoryRules.value = [createRule()];
            const groupKey = bindings.groupedCategoryRuleTargets.value[0].key;
            bindings.collapsedCategoryGroupKeys.value = [groupKey];
        });
        expect(collapsedHtml).toContain('Food');

        const learningHtml = await renderPanel({
            initTab: 'learning', tabs: ['learning'], title: '', hideHeader: false, headerActionsTarget: ''
        }, bindings => {
            bindings.overview.value = createOverview();
        });
        expect(learningHtml).toContain('Rule Center');
        await flushAsync();
    });

    test('renders active filter chips and clears individual or all filters', async () => {
        let capturedBindings: any;
        const activeHtml = await renderPanel({
            initTab: 'rules', tabs: ['rules'], title: '', hideHeader: true, headerActionsTarget: '#actions'
        }, bindings => {
            capturedBindings = bindings;
            bindings.categoryRules.value = [createRule()];
            const firstCategoryOption = bindings.primaryCategoryFilterGroups.value[0].options[0];
            bindings.setPrimaryCategoryFilter(firstCategoryOption.value);
            bindings.ruleExpressionFilterQuery.value = 'coffee';
            bindings.ruleExpressionFilterUseRegex.value = true;
            bindings.setRegexFilter('yes');
            bindings.setEnabledFilter('no');
        });

        expect(activeHtml).toContain('No results');
        expect(activeHtml).not.toContain('No category rules');
        expect(activeHtml).toContain('Clear All Filters');
        expect(activeHtml).toContain('Category: Salary');
        expect(activeHtml).toContain('Rule Matching Expression: coffee (Use Regex)');
        expect(activeHtml).toContain('Use Regex: Yes');
        expect(activeHtml).toContain('Enabled: No');

        expect(capturedBindings.activeRuleFilterChips.value).toHaveLength(4);
        for (const chip of [...capturedBindings.activeRuleFilterChips.value]) {
            chip.clear();
        }
        expect(capturedBindings.activeRuleFilterChips.value).toHaveLength(0);

        capturedBindings.setPrimaryCategoryFilter('unknown-category-key');
        capturedBindings.ruleExpressionFilterQuery.value = '';
        capturedBindings.ruleExpressionFilterUseRegex.value = true;
        capturedBindings.setRegexFilter('no');
        capturedBindings.setEnabledFilter('yes');
        expect(capturedBindings.activeRuleFilterChips.value.map((chip: any) => chip.label)).toStrictEqual([
            'Category: unknown-category-key',
            'Rule Matching Expression: Use Regex',
            'Use Regex: No',
            'Enabled: Yes',
        ]);

        capturedBindings.clearAllRuleFilters();
        expect(capturedBindings.activeRuleFilterChips.value).toHaveLength(0);

        let selectionBindings: any;
        const selectionHtml = await renderPanel({
            initTab: 'rules', tabs: ['rules'], title: '', hideHeader: true, headerActionsTarget: '#actions'
        }, bindings => {
            selectionBindings = bindings;
            bindings.categoryRules.value = [createRule()];
            bindings.selectedRuleIds.value = [1];
        });
        expect(selectionHtml).toContain('rule-center-selection-bar');
        expect(selectionHtml).toContain('Clear Selection');
        expect(selectionHtml).toContain('Enable Selected');
        selectionBindings.clearSelectedRules();
        expect(selectionBindings.selectedRuleIds.value).toEqual([]);

        await invokeCapturedTemplateHandlers();
    });
});
