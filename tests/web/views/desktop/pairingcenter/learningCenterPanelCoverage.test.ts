/* eslint-disable @typescript-eslint/no-explicit-any */
import { beforeEach, describe, expect, jest, test } from '@jest/globals';
import fs from 'node:fs';
import { collectHostCallbacks, hostNodes, hostText, mountWithHostRenderer } from '../../../helpers/hostRenderer';
import path from 'node:path';

const actualVue = jest.requireActual('vue') as any;
const mockLoadSuggestions = jest.fn<() => Promise<void>>();
const mockLoadRules = jest.fn<() => Promise<void>>();
const mockGenerateSuggestions = jest.fn<() => Promise<any>>();
const mockAcceptSuggestion = jest.fn<() => Promise<void>>();
const mockRejectSuggestion = jest.fn<() => Promise<void>>();
const mockBatchAccept = jest.fn<(...args: any[]) => Promise<void>>();
const mockToggleRule = jest.fn<(...args: any[]) => Promise<void>>();
const mockDeleteRule = jest.fn<(...args: any[]) => Promise<void>>();
const mockUpdateRule = jest.fn<(...args: any[]) => Promise<any>>();
const mockLoadLlmCandidates = jest.fn<() => Promise<void>>();
const mockLoadLlmConfigs = jest.fn<() => Promise<void>>();
let capturedLlmHooks: any = null;

const mockStore = actualVue.reactive({
    error: null as string | null,
    suggestionsLoading: false,
    rulesLoading: false,
    suggestionsTotal: 3,
    rulesTotal: 2,
    suggestions: [
        { id: 1, matchType: 'counterparty', matchValue: 'Metro', status: 'pending', sampleCount: 5, summary: 'Transit' },
        { id: 2, matchType: 'keyword', matchValue: 'Cafe', status: 'pending', sampleCount: 3, summary: 'Food' },
        { id: 3, matchType: 'description', matchValue: 'Rent', status: 'accepted', sampleCount: 4, summary: 'Home' },
    ],
    rules: [
        {
            id: 10,
            matchType: 'counterparty',
            matchValue: 'Metro',
            learnedType: 'Expense',
            learnedCategoryName: '交通/地铁',
            learnedSourceAccountName: '交通卡',
            learnedDestinationAccountName: '储蓄卡',
            enabled: true,
            appliedCount: 12
        },
        { id: 11, matchType: 'keyword', matchValue: 'Cafe', learnedType: 'Expense', enabled: false, appliedCount: 0 },
    ],
    loadSuggestions: mockLoadSuggestions,
    loadRules: mockLoadRules,
    generateSuggestions: mockGenerateSuggestions,
    acceptSuggestion: mockAcceptSuggestion,
    rejectSuggestion: mockRejectSuggestion,
    batchAcceptSuggestions: mockBatchAccept,
    toggleRule: mockToggleRule,
    deleteRule: mockDeleteRule,
});

const mockLlmLoading = actualVue.ref(false);
const mockLlmConfigLoading = actualVue.ref(false);
const mockLlmSavedConfigs = actualVue.ref([
    { id: 1, name: 'Daily Model', provider: 'openai_compatible', model: 'gpt-4o-mini', base_url: 'https://api.example.test/v1', is_active: true, advanced_settings: { api_protocol: 'chat_completions' } },
    { id: 2, name: 'Backup Model', provider: 'anthropic', model: 'claude-3', base_url: '', is_active: false, advanced_settings: {} },
]);
const mockFilteredLLMCandidates = actualVue.computed(() => [
    { id: 20, rule_type: 'keyword', rule_content: 'coffee', reason: 'frequent', target_name: 'Food', confidence: 0.92, status: 'pending' },
    { id: 21, rule_type: 'regex', rule_content: 'metro', target_name: 'Transit', confidence: 0.65, status: 'accepted' },
]);

jest.mock('@/locales/helpers.ts', () => ({ useI18n: () => ({ tt: (key: string) => key }) }));
jest.mock('@/stores/learning.ts', () => ({ useLearningStore: () => mockStore }));
jest.mock('@/models/learning_center.ts', () => ({
    getSuggestionFeatureChips: (item: any) => [{ key: 'k', labelKey: 'Keyword', value: item.matchValue }],
    getRuleFeatureChips: (rule: any) => (rule.id === 10 ? [{ key: 'k', labelKey: 'Keyword', value: rule.matchValue }] : []),
    getRuleFeatureSummary: (rule: any) => `${rule.matchValue} ${rule.learnedType}`,
}));
jest.mock('@/lib/services.ts', () => ({
    __esModule: true,
    default: { updateLearningRule: mockUpdateRule },
}));
jest.mock('@/views/desktop/pairingcenter/components/learning-center/useLearningCenterLlmConfig.ts', () => ({
    useLearningCenterLlmConfig: (options: any) => {
        capturedLlmHooks = options;
        return {
            llmLoading: mockLlmLoading,
            llmConfigLoading: mockLlmConfigLoading,
            llmSavedConfigs: mockLlmSavedConfigs,
            llmStatusFilter: actualVue.ref(''),
            selectedLLMIds: actualVue.ref([]),
            llmProviderOptions: actualVue.computed(() => []),
            llmReasoningDepthOptions: actualVue.computed(() => []),
            llmApiProtocolOptions: actualVue.computed(() => []),
            llmOAuthCredentialModeOptions: actualVue.computed(() => []),
            llmConnectionMode: actualVue.ref('api'),
            addConfigDialog: actualVue.ref(false),
            addConfigSaving: actualVue.ref(false),
            testingConfigId: actualVue.ref(null),
            editingConfigId: actualVue.ref(null),
            autofillFieldsLocked: actualVue.ref(false),
            newConfigForm: actualVue.ref({ customPrompts: false }),
            selectedLLMProviderOption: actualVue.computed(() => null),
            llmConfigDialogTitle: actualVue.computed(() => 'Add model connection'),
            llmConfigSaveLabel: actualVue.computed(() => 'Save'),
            baseUrlFieldLabel: actualVue.computed(() => 'Base URL'),
            llmConfigFieldNames: actualVue.computed(() => ({})),
            llmPendingCount: actualVue.computed(() => 1),
            llmStatusOptions: actualVue.computed(() => []),
            filteredLLMCandidates: mockFilteredLLMCandidates,
            selectAllLLM: actualVue.computed({ get: () => false, set: () => undefined }),
            llmIndeterminate: actualVue.computed(() => false),
            unlockAutofillFields: jest.fn(),
            closeAddConfigDialog: jest.fn(),
            loadLLMConfigs: mockLoadLlmConfigs,
            openAddConfigDialog: jest.fn(),
            openEditConfigDialog: jest.fn(),
            selectLLMProvider: jest.fn(),
            restoreRecommendedPrompts: jest.fn(),
            saveNewConfig: jest.fn<() => Promise<void>>(),
            llmProviderLabel: (provider: string) => provider,
            llmApiProtocolLabel: (protocol?: string) => protocol || 'chat_completions',
            handleActivateConfig: jest.fn<() => Promise<void>>(),
            handleTestConfig: jest.fn<() => Promise<void>>(),
            handleDeleteConfig: jest.fn<() => Promise<void>>(),
            loadLLMCandidates: mockLoadLlmCandidates,
            handleLLMGenerate: jest.fn<() => Promise<void>>(),
            handleLLMBatchAccept: jest.fn<() => Promise<void>>(),
            handleLLMAccept: jest.fn<() => Promise<void>>(),
            handleLLMReject: jest.fn<() => Promise<void>>(),
        };
    },
}));

for (const componentPath of [
    '@/components/desktop/SnackBar.vue',
    '@/components/desktop/SettingsJsonImportExportButton.vue',
]) {
    jest.mock(componentPath, () => ({
        __esModule: true,
        default: { name: 'StubComponent', render: () => null },
    }));
}

import LearningCenterPanel from '@/views/desktop/pairingcenter/components/LearningCenterPanel.vue';

beforeEach(() => {
    jest.clearAllMocks();
    capturedLlmHooks = null;
    mockStore.error = null;
    mockStore.suggestionsLoading = false;
    mockStore.rulesLoading = false;
    mockLlmLoading.value = false;
    mockLlmConfigLoading.value = false;
    mockLoadSuggestions.mockResolvedValue(undefined);
    mockLoadRules.mockResolvedValue(undefined);
    mockLoadLlmCandidates.mockResolvedValue(undefined);
    mockLoadLlmConfigs.mockResolvedValue(undefined);
    mockGenerateSuggestions.mockResolvedValue({ generated: 2 });
    mockAcceptSuggestion.mockResolvedValue(undefined);
    mockRejectSuggestion.mockResolvedValue(undefined);
    mockBatchAccept.mockResolvedValue(undefined);
    mockToggleRule.mockResolvedValue(undefined);
    mockDeleteRule.mockResolvedValue(undefined);
    mockUpdateRule.mockResolvedValue({ data: { success: true, result: {} } });
});

describe('LearningCenterPanel comprehensive coverage', () => {
    test('covers all tabs, computed loading branches, error hooks, filters, and CRUD actions', async () => {
        const props = actualVue.reactive({ initTab: 'suggestions', hideSectionTitle: false, headerActionsTarget: '' });
        const scope = actualVue.effectScope();
        const bindings = scope.run(() => (LearningCenterPanel as any).setup(props, { emit: jest.fn(), expose: jest.fn() }))!;

        try {
            expect(bindings.hideSectionTitle.value).toBe(false);
            expect(bindings.hasHeaderActionsTarget.value).toBe(false);
            expect(bindings.headerActionsTarget.value).toBe('body');
            expect(bindings.error.value).toBeNull();
            expect(bindings.rulesTotal.value).toBe(2);
            expect(bindings.suggestionStatusOptions.value).toHaveLength(4);
            expect(bindings.ruleMatchTypeOptions.value.length).toBeGreaterThan(1);
            expect(bindings.ruleEnabledFilterOptions.value).toHaveLength(3);
            expect(bindings.ruleAppliedFilterOptions.value).toHaveLength(3);

            mockStore.suggestionsLoading = true;
            expect(bindings.loading.value).toBe(true);
            mockStore.suggestionsLoading = false;

            capturedLlmHooks.setError('llm error');
            expect(mockStore.error).toBe('llm error');
            expect(capturedLlmHooks.getPayloadErrorMessage({ message: 'payload err' }, 'fb')).toBe('payload err');
            expect(capturedLlmHooks.getPayloadErrorMessage({}, 'fb')).toBe('fb');
            capturedLlmHooks.showInfoMessage('info msg');
            bindings.clearError();
            expect(mockStore.error).toBeNull();

            expect(bindings.selectAll.value).toBe(false);
            expect(bindings.indeterminate.value).toBe(false);
            bindings.selectAll.value = true;
            expect(bindings.selectedIds.value).toStrictEqual([1, 2]);
            expect(bindings.selectAll.value).toBe(true);
            bindings.selectedIds.value = [1];
            expect(bindings.indeterminate.value).toBe(true);
            bindings.selectAll.value = false;
            expect(bindings.selectedIds.value).toStrictEqual([]);

            bindings.statusFilter.value = 'accepted';
            expect(bindings.filteredSuggestions.value.map((s: any) => s.id)).toStrictEqual([3]);
            bindings.statusFilter.value = '';
            expect(bindings.filteredSuggestions.value).toHaveLength(3);

            await bindings.handleGenerate();
            mockGenerateSuggestions.mockResolvedValueOnce(null);
            await bindings.handleGenerate();

            await bindings.handleAccept(1);
            await bindings.handleReject(2);
            await bindings.handleBatchAccept();
            bindings.selectedIds.value = [1];
            await bindings.handleBatchAccept();
            expect(mockBatchAccept).toHaveBeenCalledWith([1]);

            bindings.setRuleMatchTypeFilter('counterparty');
            bindings.ruleFeatureFilter.value = 'Metro';
            bindings.ruleLearnedActionFilter.value = 'Expense';
            bindings.setRuleEnabledFilter('enabled');
            bindings.setRuleAppliedFilter('applied');
            expect(bindings.ruleFeatureFilterActive.value).toBe(true);
            expect(bindings.ruleLearnedActionFilterActive.value).toBe(true);
            expect(bindings.filteredRules.value).toHaveLength(1);
            bindings.clearRuleFeatureFilter();
            bindings.clearRuleLearnedActionFilter();

            await bindings.handleToggleRule(10, false);
            await bindings.handleDeleteRule(10);
            expect(bindings.statusColor('pending')).toBe('warning');
            expect(bindings.statusLabel('pending')).toBe('Pending');
            expect(bindings.translateMatchType('counterparty')).toBe('Counterparty');
            expect(bindings.llmStatusColor('accepted')).toBe('success');
            expect(bindings.llmStatusLabel('accepted')).toBe('Accepted');

            bindings.openEditRuleDialog({ id: 10, matchValue: '', learnedType: '' });
            mockUpdateRule.mockResolvedValueOnce({ data: { success: false, result: { message: 'denied' } } });
            await bindings.saveEditRule();
            expect(mockStore.error).toBe('denied');
            mockUpdateRule.mockRejectedValueOnce(new Error('network fail'));
            await bindings.saveEditRule();
            expect(mockStore.error).toBe('network fail');

            await bindings.refreshCurrentTab();
            props.initTab = 'rules';
            await actualVue.nextTick();
            mockStore.rulesLoading = true;
            expect(bindings.loading.value).toBe(true);
            await bindings.refreshCurrentTab();

            props.initTab = 'llm';
            await actualVue.nextTick();
            mockLlmLoading.value = true;
            expect(bindings.loading.value).toBe(true);
            await bindings.refreshCurrentTab();

            props.initTab = 'llm-config';
            await actualVue.nextTick();
            mockLlmConfigLoading.value = true;
            expect(bindings.loading.value).toBe(true);
            await bindings.refreshCurrentTab();

            bindings.activeTab.value = 'unknown-tab';
            expect(bindings.loading.value).toBe(false);
            expect(mockLoadLlmConfigs).toHaveBeenCalled();
            expect(mockLoadLlmCandidates).toHaveBeenCalled();
        } finally {
            scope.stop();
        }
    });

    function mountTab(initTab: string) {
        // The Jest SFC transformer only compiles inline templates.
        const template = fs.readFileSync(path.resolve(process.cwd(),
            'src/views/desktop/pairingcenter/components/learning-center/LearningCenterPanel.template.html'), 'utf8');
        const component = {
            ...LearningCenterPanel,
            setup: (props: object, context: object) => ({ ...(LearningCenterPanel as any).setup(props, context) }),
            // Vue's runtime compiler accepts JS, not the switch callback's TypeScript annotation.
            render: actualVue.compile(template.replace('(v: boolean | null)', '(v)')),
        };
        const stubs = [...new Set(Array.from(template.matchAll(/<(v-[\w-]+)/g), match => match[1]!))];
        return mountWithHostRenderer(component, { initTab }, stubs);
    }

    test.each(['suggestions', 'rules', 'llm'])('hides stale %s rows during loading', async tab => {
        const { root, app } = mountTab(tab);
        try {
            if (tab === 'suggestions') mockStore.suggestionsLoading = true;
            else if (tab === 'rules') mockStore.rulesLoading = true;
            else mockLlmLoading.value = true;
            await actualVue.nextTick();
            expect(hostText(root)).toContain('Loading');
            expect(hostText(root)).not.toMatch(/Metro|Cafe|coffee/);
        } finally {
            app.unmount();
        }
    });

    test('renders resolved learned category and account chips in rules table', async () => {
        const { root, app } = mountTab('rules');
        try {
            await actualVue.nextTick();
            const text = hostText(root);
            expect(text).toContain('交通/地铁');
            expect(text).toContain('交通卡');
            expect(text).toContain('储蓄卡');
        } finally {
            app.unmount();
        }
    });

    test('waits for model connections before offering the empty state', async () => {
        const saved = mockLlmSavedConfigs.value;
        const { root, app } = mountTab('llm-config');
        try {
            mockLlmSavedConfigs.value = [];
            mockLlmConfigLoading.value = true;
            await actualVue.nextTick();
            expect(hostText(root)).toContain('Loading');
            expect(hostText(root)).not.toContain('No model connection yet');
            mockLlmConfigLoading.value = false;
            await actualVue.nextTick();
            expect(hostText(root)).toContain('No model connection yet');
        } finally {
            app.unmount();
            mockLlmSavedConfigs.value = saved;
        }
    });

    test('keeps six rule headers through loading and resets all five filters from the empty row', async () => {
        const { root, state, app } = mountTab('rules');
        try {
            state.setRuleMatchTypeFilter('description');
            state.ruleFeatureFilter = 'missing';
            state.ruleLearnedActionFilter = 'Income';
            state.setRuleEnabledFilter('disabled');
            state.setRuleAppliedFilter('unapplied');
            mockStore.rulesLoading = true;
            await actualVue.nextTick();
            expect(hostNodes(root).filter(n => n.type === 'th')).toHaveLength(6);
            expect(hostText(root)).toContain('Loading');
            expect(hostText(root)).not.toMatch(/No results|No Rules/);
            mockStore.rulesLoading = false;
            await actualVue.nextTick();
            expect(hostNodes(root).filter(n => n.type === 'th')).toHaveLength(6);
            const cell = hostNodes(root).find(n => n.props['colspan'] === '6')!;
            expect(hostText(cell)).toContain('No results');
            expect(hostText(cell)).toContain('Clear All Filters');
            collectHostCallbacks(cell).find(c => c.name === 'onClick')!.callback();
            await actualVue.nextTick();
            expect([state.ruleMatchTypeFilter, state.ruleFeatureFilter, state.ruleLearnedActionFilter,
                state.ruleEnabledFilter, state.ruleAppliedFilter]).toEqual(['', '', '', 'all', 'all']);
            expect(hostText(root)).not.toContain('No results');
            expect(hostText(root)).toContain('Cafe');
        } finally {
            app.unmount();
        }
    });

    test('template and styles keep striped tables, redesigned LLM cards, left-aligned select, and zero v-alert', () => {
        const template = fs.readFileSync(
            path.resolve(process.cwd(), 'src/views/desktop/pairingcenter/components/learning-center/LearningCenterPanel.template.html'),
            'utf-8',
        );
        const styles = fs.readFileSync(
            path.resolve(process.cwd(), 'src/views/desktop/pairingcenter/components/learning-center/LearningCenterPanel.scss'),
            'utf-8',
        );
        expect(template).toContain('table-striped learning-suggestions-table');
        expect(template).toContain('learning-rules-table table-striped');
        expect(template).toContain('table-striped learning-llm-table');
        expect(template).toContain('llm-config-saved-card--active');
        expect(template).toContain('llm-config-saved-card__meta');
        expect(template).toContain('finance-notice finance-notice--error');
        expect(template).not.toContain('<v-alert');
        expect(styles).not.toContain('min-width: 136px');
        expect(styles).not.toContain('text-align: center');
    });
});
