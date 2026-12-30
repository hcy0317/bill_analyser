import { beforeEach, describe, expect, jest, test } from '@jest/globals';

import { DEFAULT_IMPORT_API_TIMEOUT } from '@/consts/api.ts';
import { readDesktopImportPreviewPage } from '@/lib/services/desktopImportPreviewPage.ts';
import type { ImportPreviewRecord } from '@/models/import_preview.ts';
import type { ImportTransaction } from '@/models/imported_transaction.ts';

const mockTemplateRefs = new Map<string, any>();
const mockTemplateEvents: Array<{ name: string; handler: (...args: any[]) => any }> = [];
const mockHandlingMethodItems: unknown[] = [];
const mockFetchImportStage = jest.fn<(...args: any[]) => Promise<any>>();
const mockOpenImportFileDialog = jest.fn<(...args: any[]) => Promise<void>>();
const mockGetDefaultImportDirectoryHandle = jest.fn<() => Promise<FileSystemDirectoryHandle | null>>();
const mockGetCurrentToken = jest.fn<() => string>();
const mockLogMilestone = jest.fn();
const mockLogger = {
    debug: jest.fn(),
    info: jest.fn(),
    warn: jest.fn(),
    error: jest.fn()
};
const mockServices = {
    getImportConfigs: jest.fn<(...args: any[]) => Promise<any>>(),
    saveImportConfig: jest.fn<(...args: any[]) => Promise<any>>(),
    deleteImportConfig: jest.fn<(...args: any[]) => Promise<any>>(),
    parseGenericIntoSession: jest.fn<(...args: any[]) => Promise<any>>(),
    previewImportFileFromTemp: jest.fn<(...args: any[]) => Promise<any>>(),
    matchImportConfig: jest.fn<(...args: any[]) => Promise<any>>(),
    suggestImportConfig: jest.fn<(...args: any[]) => Promise<any>>(),
    deleteImportSession: jest.fn<(params: { sessionId: string }) => Promise<void>>(),
    getImportSession: jest.fn<(...args: any[]) => Promise<any>>(),
    getRecoverableImportSessions: jest.fn<(...args: any[]) => Promise<any>>(),
    getImportRecoveryCreationPlan: jest.fn<(...args: any[]) => Promise<any>>(),
    getImportSessionVersionConflict: jest.fn<(...args: any[]) => any>(),
    prepareImportConfirmPlan: jest.fn<(...args: any[]) => Promise<any>>(),
    confirmImportPreview: jest.fn<(...args: any[]) => Promise<any>>()
};

const mockAccountStore = {
    allVisiblePlainAccounts: [{ id: 'wallet' }, { id: 'bank' }],
    loadAllAccounts: jest.fn<(...args: any[]) => Promise<void>>(),
    updateAccountListInvalidState: jest.fn()
};
const mockCategoryStore = {
    allTransactionCategories: { 4: [{ id: 'transfer' }] },
    allTransactionCategoriesMap: {
        food: { id: 'food', type: 3, parentId: 'expense' },
        transfer: { id: 'transfer', type: 4, parentId: '' }
    },
    loadAllCategories: jest.fn<(...args: any[]) => Promise<void>>()
};
const mockTagStore = { loadAllTags: jest.fn<(...args: any[]) => Promise<void>>() };
const mockTransactionStore = { updateTransactionListInvalidState: jest.fn() };
const mockOverviewStore = { updateTransactionOverviewInvalidState: jest.fn() };
const mockBudgetStore = { invalidateBudgetList: jest.fn() };
const mockStatisticsStore = { updateTransactionStatisticsInvalidState: jest.fn() };
const mockSettingsStore = { appSettings: { timeZone: 'Asia/Shanghai' } };
const mockUserStore = { currentUserCashTransferCategoryId: 'cash-transfer' };
const mockSourceSelection = {
    showHandlingMethodSelector: false,
    supportedImportFileExtensions: '.csv'
};

const mockBuildTransaction = jest.fn((item: any, index: number) => ({
    _previewId: Number(item.id ?? item.preview_id ?? index + 1),
    _rowVersion: item.row_version,
    categoryId: item.categoryId ?? 'food',
    sourceAccountId: String(item.preview_source_account_id ?? ''),
    matching: item.matching ?? {},
    selected: item.selected ?? true,
    type: item.type ?? 3,
    valid: item.valid ?? true
}));
const mockBuildPreviewUpdate = jest.fn((transaction: any, options: any) => ({
    id: transaction._previewId,
    selected: transaction.selected,
    amount_cents: -1234,
    category_path: options.categoryPath,
    clear_transfer_decision: options.clearTransferDecision
}));
const mockBuildHistoryOperation = jest.fn((previewId: number | null, reconciliation: any) => {
    if (previewId === null || !reconciliation.reconciliationDestructiveAckRequired) return null;
    return {
        preview_id: previewId,
        planned_operation: reconciliation.reconciliationPlannedOperation,
        history_bill_id: reconciliation.reconciliationHistoryBillId,
        history_bill_version: reconciliation.reconciliationHistoryBillVersion,
        operation_id: reconciliation.reconciliationOperationId,
        acknowledgement_token: reconciliation.reconciliationAcknowledgementToken
    };
});
const mockBuildHistoryAck = jest.fn((input: any) => input.operations.length > 0 ? ({
    preview_ids: input.selectedPreviewIds,
    operations: input.operations,
    selection_scope: input.selectionScope
}) : null);

let mockUseRealPreviewCoordinator = false;
const mockCoordinator = {
    abort: jest.fn(),
    begin: jest.fn<(key: string) => any>((key: string) => ({ key, controller: new AbortController() })),
    finish: jest.fn(),
    isCurrent: jest.fn(() => true)
};

jest.mock('vue', () => {
    const actual = jest.requireActual('vue') as Record<string, unknown>;
    return {
        ...actual,
        useTemplateRef: (name: string) => {
            const value = (actual['ref'] as (value: unknown) => any)(null);
            mockTemplateRefs.set(name, value);
            return value;
        }
    };
});

jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({
        tt: (key: string) => key,
        getCurrentLanguageTag: () => 'en-US',
        getCurrentNumeralSystemType: () => ({ formatNumber: (value: number) => `#${value}` }),
        formatNumberToLocalizedNumerals: (value: number) => String(value)
    })
}));
jest.mock('@/stores/account.ts', () => ({ useAccountsStore: () => mockAccountStore }));
jest.mock('@/stores/transactionCategory.ts', () => ({ useTransactionCategoriesStore: () => mockCategoryStore }));
jest.mock('@/stores/transactionTag.ts', () => ({ useTransactionTagsStore: () => mockTagStore }));
jest.mock('@/stores/transaction.ts', () => ({ useTransactionsStore: () => mockTransactionStore }));
jest.mock('@/stores/overview.ts', () => ({ useOverviewStore: () => mockOverviewStore }));
jest.mock('@/stores/budget.ts', () => ({ useBudgetStore: () => mockBudgetStore }));
jest.mock('@/stores/statistics.ts', () => ({ useStatisticsStore: () => mockStatisticsStore }));
jest.mock('@/stores/setting.ts', () => ({ useSettingsStore: () => mockSettingsStore }));
jest.mock('@/stores/user.ts', () => ({ useUserStore: () => mockUserStore }));
jest.mock('@/lib/userstate.ts', () => ({ getCurrentToken: () => mockGetCurrentToken() }));
jest.mock('@/lib/importFileDialog.ts', () => ({ openImportFileDialog: (...args: any[]) => mockOpenImportFileDialog(...args) }));
jest.mock('@/lib/importDirectoryPreference.ts', () => ({
    getDefaultImportDirectoryHandle: () => mockGetDefaultImportDirectoryHandle()
}));
jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: mockServices }));
jest.mock('@/lib/logger.ts', () => ({ __esModule: true, default: mockLogger }));

jest.mock('@/views/desktop/transactions/import/importDialogApi.ts', () => ({
    extractApiErrorMessage: (error: any, fallback: string) => error?.error || error?.message || fallback
}));
jest.mock('@/lib/services/importStageTransport.ts', () => ({
    ...jest.requireActual<typeof import('@/lib/services/importStageTransport.ts')>('@/lib/services/importStageTransport.ts'),
    fetchImportStage: (...args: any[]) => mockFetchImportStage(...args)
}));
jest.mock('@/lib/services/desktopImportPreviewPage.ts', () => {
    const actual = jest.requireActual<typeof import('@/lib/services/desktopImportPreviewPage.ts')>('@/lib/services/desktopImportPreviewPage.ts');
    return { ...actual, readDesktopImportPreviewPage: jest.fn(actual.readDesktopImportPreviewPage) };
});
jest.mock('@/views/desktop/transactions/import/importPreviewTransaction.ts', () => ({
    buildImportTransactionFromPreviewRecord: (...args: any[]) => mockBuildTransaction(args[0], args[1])
}));
jest.mock('@/views/desktop/transactions/import/importPreviewUpdates.ts', () => ({
    buildImportPreviewUpdateFromTransaction: (...args: any[]) => mockBuildPreviewUpdate(args[0], args[1]),
    getPreviewIdFromImportTransaction: (transaction: any) => Number.isFinite(transaction?._previewId)
        ? transaction._previewId
        : null,
    getPreviewUpdateId: (update: any) => Number.isFinite(update?.id) ? update.id : null
}));
jest.mock('@/views/desktop/transactions/import/importPreview.ts', () => ({
    resolveImportPreviewCategoryPath: (categoryId: string, categories: Record<string, any>) => categories[categoryId] || null
}));
jest.mock('@/views/desktop/transactions/import/checkDataMatching.ts', () => ({
    buildImportPreviewHistoryRewriteAcknowledgement: (...args: any[]) => mockBuildHistoryAck(args[0]),
    buildImportPreviewHistoryRewriteOperationAcknowledgement: (...args: any[]) => mockBuildHistoryOperation(args[0], args[1])
}));
jest.mock('@/views/desktop/transactions/import/decisionPreviewReplacement.ts', () => ({
    applyServerPagedReclassification: (serverPaged: boolean, reload: () => void) => {
        if (!serverPaged) return false;
        reload();
        return true;
    },
    applyNonServerPagedReplacement: (current: any[], removedIds: number[], replacements: any[], getId: (item: any) => number | null) => [
        ...current.filter(item => !removedIds.includes(getId(item) ?? -1)),
        ...replacements
    ]
}));
jest.mock('@/views/desktop/transactions/import/import-dialog/importConfigHelpers.ts', () => ({
    getImportConfigDisplayDescription: (config: any) => config?.descriptionSummary || config?.description || '',
    getMatchedImportConfigMessage: (config: any) => `matched:${config.name || 'template'}`,
    normalizeImportConfigMatchResult: (config: any) => config?.id ? config : null,
    resolveActiveImportSource: (file: File | undefined, queuedFile: { originalName?: string } | undefined) => {
        const fileName = queuedFile?.originalName || file?.name || 'import';
        return { fileName, fileFormat: /\.xlsx?$/i.test(fileName) ? 'excel' : 'csv' };
    },
    requiresPdfOpenPassword: (files: Array<{ name?: string }>) => files.some(file => /\.pdf$/i.test(file?.name || '')),
    resolveImportConfigFileFormat: (file: File | undefined) => /\.xlsx?$/i.test(file?.name || '') ? 'excel' : 'csv',
    resolveUnmatchedImportFiles: (jest.requireActual('@/views/desktop/transactions/import/import-dialog/importConfigHelpers.ts') as any).resolveUnmatchedImportFiles
}));
jest.mock('@/views/desktop/transactions/import/import-dialog/previewPageQuery.ts', () => ({
    appendPreviewPageFilters: (search: URLSearchParams, filters: Record<string, unknown> | undefined) => {
        if (filters?.['signal']) search.set('signal', String(filters['signal']));
    },
    buildCanonicalPreviewPageRequestKey: (...args: any[]) => JSON.stringify(args),
    normalizePreviewPageSortBy: (value: unknown) => typeof value === 'string' ? value.trim() : '',
    normalizePreviewPageSortDirection: (value: unknown) => value === 'desc' ? 'desc' : 'asc'
}));
jest.mock('@/views/desktop/transactions/import/import-dialog/previewPageRequestCoordinator.ts', () => ({
    PreviewPageRequestCoordinator: function () {
        if (!mockUseRealPreviewCoordinator) return mockCoordinator;
        const actual = jest.requireActual<typeof import('@/views/desktop/transactions/import/import-dialog/previewPageRequestCoordinator.ts')>(
            '@/views/desktop/transactions/import/import-dialog/previewPageRequestCoordinator.ts'
        );
        return new actual.PreviewPageRequestCoordinator();
    }
}));
jest.mock('@/views/desktop/transactions/import/import-dialog/importFlowProfiler.ts', () => ({
    createImportFlowMilestoneLogger: () => mockLogMilestone
}));
jest.mock('@/views/desktop/transactions/import/import-dialog/useImportFlowProgress.ts', () => {
    const { computed } = jest.requireActual('vue') as any;
    return {
        useImportFlowProgress: () => ({
            currentFlowProgressDetail: computed(() => ''),
            currentFlowProgressIndex: computed(() => 0),
            currentFlowProgressItem: computed(() => null),
            currentFlowProgressValue: computed(() => 0),
            importFlowProgressItems: computed(() => [])
        })
    };
});
jest.mock('@/views/desktop/transactions/import/import-dialog/useImportCheckDataFilterMenu.ts', () => ({
    useImportCheckDataFilterMenu: () => ({ isActiveCheckDataFilterGroup: () => false })
}));
jest.mock('@/views/desktop/transactions/import/import-dialog/useImportSourceSelection.ts', () => {
    const { computed } = jest.requireActual('vue') as any;
    return {
        useImportSourceSelection: () => ({
            showHandlingMethodSelector: computed(() => mockSourceSelection.showHandlingMethodSelector),
            supportedImportFileExtensions: (jest.requireActual('@/views/desktop/transactions/import/import-dialog/useImportSourceSelection.ts') as any).useImportSourceSelection({}).supportedImportFileExtensions
        })
    };
});

for (const componentPath of [
    '@/components/desktop/ConfirmDialog.vue',
    '@/components/desktop/SnackBar.vue',
    '@/views/desktop/transactions/import/tabs/ImportTransactionDefineColumnTab.vue',
    '@/views/desktop/transactions/import/tabs/ImportTransactionExecuteCustomScriptTab.vue',
    '@/views/desktop/transactions/import/tabs/ImportTransactionCheckDataTab.vue',
    '@/views/desktop/transactions/import/import-dialog/ImportFlowProgress.vue',
    '@/views/desktop/transactions/import/import-dialog/ImportCheckDataFilterButton.vue',
    '@/views/desktop/transactions/import/import-dialog/ImportPreviewSourceBindingDialog.vue'
]) {
    jest.mock(componentPath, () => {
        const { defineComponent, h } = jest.requireActual('vue') as any;
        return {
            __esModule: true,
            default: defineComponent({
                name: 'ImportDialogCoverageStub',
                inheritAttrs: false,
                setup: (_props: unknown, { attrs, slots }: any) => {
                    for (const [name, handler] of Object.entries(attrs)) {
                        if (name.startsWith('on') && typeof handler === 'function') {
                            mockTemplateEvents.push({ name, handler: handler as (...args: any[]) => any });
                        }
                    }
                    return () => h('div', attrs, Object.values(slots).flatMap(slot => (
                        typeof slot === 'function' ? (slot as () => unknown[])() : []
                    )));
                }
            })
        };
    });
}

const ImportDialog = jest.requireActual<{ default: any }>('@/views/desktop/transactions/import/ImportDialog.vue').default;

function createResponse({ ok = true, result = {}, status = ok ? 200 : 500, text = 'failed', contentType = 'text/plain' }: {
    ok?: boolean;
    result?: any;
    status?: number;
    text?: string;
    contentType?: string;
} = {}): any {
    const read = jest.fn(() => ok ? result : text);
    return {
        status,
        headers: { 'content-type': contentType },
        get data() { return read(); },
        read
    };
}

function deferredPreviewResult<T>() {
    let resolve!: (value: T) => void;
    let reject!: (error: Error) => void;
    const promise = new Promise<T>((resolvePromise, rejectPromise) => {
        resolve = resolvePromise;
        reject = rejectPromise;
    });
    return { promise, resolve, reject };
}

function createCoordinatedPreview(): { bindings: any; snackbar: any } {
    mockUseRealPreviewCoordinator = true;
    const bindings = createBindings();
    const snackbar = createSnackbar();
    setTemplateRef('snackbar', snackbar);
    bindings.serverSessionId.value = 'session-preview-race';
    return { bindings, snackbar };
}

function successfulPreviewResponse(id: number) {
    return createResponse({ result: { success: true, data: { preview: [{ id }], total: 1 } } });
}

function suspendedPreviewServiceError() {
    const reading = deferredPreviewResult<void>();
    const body = deferredPreviewResult<void>();
    const response = createResponse({ ok: false, status: 503, contentType: 'application/json', text: JSON.stringify({ error: '旧会话错误不应显示' }) });
    const actual = jest.requireActual<typeof import('@/lib/services/desktopImportPreviewPage.ts')>('@/lib/services/desktopImportPreviewPage.ts');
    jest.mocked(readDesktopImportPreviewPage).mockImplementationOnce(async received => {
        reading.resolve(undefined);
        await body.promise;
        return actual.readDesktopImportPreviewPage(received);
    });
    return { response, reading, body };
}

function createConfig(overrides: Record<string, unknown> = {}): any {
    return {
        id: 7,
        name: 'CSV template',
        fileFormat: 'csv',
        description: 'description',
        descriptionSummary: 'summary',
        fieldMappings: { columnMapping: { amount: 1 }, includeHeader: true },
        dateFormat: '',
        encoding: 'utf-8',
        delimiter: ',',
        skipRows: 0,
        hasHeader: true,
        customRules: {},
        sampleHeaders: ['date', 'amount'],
        isDefault: false,
        defaultRecommendation: true,
        ...overrides
    };
}

function createBindings(): any {
    mockTemplateRefs.clear();
    const exposed: Record<string, unknown> = {};
    const bindings = ImportDialog.setup({ persistent: false }, {
        expose: (value: Record<string, unknown>) => Object.assign(exposed, value)
    });
    expect(exposed).toHaveProperty('open');
    return bindings;
}

function prepareServerSourceBindingPreview(bindings: any): void {
    bindings.showState.value = true;
    bindings.currentStep.value = 'checkData';
    bindings.serverSessionId.value = 'source-session';
    bindings.serverPagedPreviewMode.value = true;
    bindings.loading.value = false;
    setTemplateRef('importTransactionCheckDataTab', {});
}

function setTemplateRef(name: string, value: unknown): void {
    const target = mockTemplateRefs.get(name);
    if (!target) throw new Error(`missing template ref: ${name}`);
    target.value = value;
}

function createSnackbar(): any {
    return { showError: jest.fn(), showMessage: jest.fn() };
}

async function flushAsync(): Promise<void> {
    await Promise.resolve();
    await new Promise(resolve => setImmediate(resolve));
}

async function renderDialog(mutator: (bindings: any) => void): Promise<string> {
    const { createSSRApp, defineComponent, h } = jest.requireMock('vue') as any;
    const { renderToString } = jest.requireActual('vue/server-renderer') as any;
    let bindings: any;
    const RuntimeImportDialog = {
        ...ImportDialog,
        setup(props: any, context: any) {
            bindings = ImportDialog.setup(props, context);
            mutator(bindings);
            return bindings;
        }
    };
    const app = createSSRApp(RuntimeImportDialog, { persistent: true });
    const UiStub = defineComponent({
        inheritAttrs: false,
        setup: (_props: unknown, { attrs, slots }: any) => {
            for (const [name, handler] of Object.entries(attrs)) {
                if (name.startsWith('on') && typeof handler === 'function') {
                    mockTemplateEvents.push({ name, handler: handler as (...args: any[]) => any });
                }
            }
            if (attrs.label === 'Handling Method' && Array.isArray(attrs.items)) {
                mockHandlingMethodItems.push(...attrs.items);
            }
            return () => h(
                'div',
                attrs,
                Object.values(slots).flatMap(slot => typeof slot === 'function' ? (slot as () => unknown[])() : [])
            );
        }
    });
    for (const name of [
        'v-dialog', 'v-card', 'v-btn', 'v-icon', 'v-menu', 'v-list', 'v-list-item', 'v-divider',
        'v-window', 'v-window-item', 'v-row', 'v-col', 'v-select', 'v-text-field', 'v-textarea',
        'v-progress-circular', 'v-card-title', 'v-card-text', 'v-checkbox', 'v-card-actions'
    ]) app.component(name, UiStub);
    app.config.warnHandler = () => undefined;
    const html = await renderToString(app);
    expect(bindings).toBeDefined();
    return html;
}

beforeEach(() => {
    jest.clearAllMocks();
    mockTemplateEvents.length = 0;
    mockHandlingMethodItems.length = 0;
    mockUseRealPreviewCoordinator = false;
    mockGetCurrentToken.mockReturnValue('token-1');
    mockAccountStore.loadAllAccounts.mockResolvedValue();
    mockCategoryStore.loadAllCategories.mockResolvedValue();
    mockTagStore.loadAllTags.mockResolvedValue();
    mockServices.getImportConfigs.mockResolvedValue({ data: { result: [] } });
    mockServices.saveImportConfig.mockResolvedValue({ data: { success: true, result: { id: 11 } } });
    mockServices.deleteImportConfig.mockResolvedValue({ data: { success: true } });
    mockServices.parseGenericIntoSession.mockResolvedValue({ data: { success: true, result: { parsed_count: 1 } } });
    mockServices.previewImportFileFromTemp.mockResolvedValue({
        data: { result: { sampleData: [['date', 'amount'], ['2026-07-10', '-12.34']], delimiter: ',' } }
    });
    mockServices.matchImportConfig.mockResolvedValue({ data: { success: false } });
    mockServices.suggestImportConfig.mockResolvedValue({ data: { result: {} } });
    mockServices.deleteImportSession.mockReset().mockResolvedValue(undefined);
    mockServices.getImportSession.mockResolvedValue({
        data: { result: { session_id: 'default-session', session_version: 1 } }
    });
    mockServices.getRecoverableImportSessions.mockResolvedValue({ data: { result: [] } });
    mockServices.getImportRecoveryCreationPlan.mockResolvedValue({ data: { success: true, result: { sessions: [], evict_session_ids: [] } } });
    mockGetDefaultImportDirectoryHandle.mockResolvedValue(null);
    mockServices.getImportSessionVersionConflict.mockReturnValue(null);
    mockServices.confirmImportPreview.mockResolvedValue({
        data: { result: { imported_count: 0 } }
    });
    mockCoordinator.begin.mockImplementation((key: string) => ({ key, controller: new AbortController() }));
    mockCoordinator.isCurrent.mockReturnValue(true);
    Object.assign(mockSourceSelection, {
        showHandlingMethodSelector: false,
        supportedImportFileExtensions: '.csv'
    });
    (globalThis as any).fetch = jest.fn();
});

describe('ImportDialog production-loaded behavior coverage', () => {
    test('renders PDF in the hidden input from the real source capability list', async () => {
        const html = await renderDialog(bindings => { bindings.showState.value = true; });
        expect(html).toContain('accept=".csv,.xls,.xlsx,.txt,.pdf,.html,.eml"');
    });

    test('loads the production SFC setup and exposes the lifecycle actions', () => {
        const bindings = createBindings();

        expect(bindings).toEqual(expect.objectContaining({
            open: expect.any(Function),
            parseData: expect.any(Function),
            executeStage2Dedup: expect.any(Function),
            submit: expect.any(Function),
            close: expect.any(Function)
        }));
        expect(bindings.fileName.value).toBe('');
        expect(bindings.getDisplayCount(12)).toBe('#12');
        expect(bindings.isActiveCheckDataFilterGroup('All')).toBe(false);
        expect(createResponse({ result: { success: true } }).status).toBe(200);
        expect(createConfig()).toMatchObject({ id: 7, delimiter: ',' });
        setTemplateRef('snackbar', createSnackbar());
        expect(mockTemplateRefs.get('snackbar').value).toEqual(expect.objectContaining({
            showError: expect.any(Function)
        }));
    });

    test('offers source binding only in an idle, clean server preview', async () => {
        const bindings = createBindings();
        prepareServerSourceBindingPreview(bindings);

        for (const [key, blockedValue] of [
            ['showState', false],
            ['currentStep', 'defineColumn'],
            ['serverSessionId', ''],
            ['serverPagedPreviewMode', false],
            ['loading', true],
            ['submitting', true],
            ['pendingConfirmation', { sessionId: 'source-session' }]
        ] as const) {
            const previousValue = bindings[key].value;
            bindings[key].value = blockedValue;
            bindings.openSourceBindingDialog();
            expect(bindings.showSourceBindingDialog.value).toBe(false);
            bindings[key].value = previousValue;
        }
        for (const blockedTab of [{ isEditing: true }, { sourceBindingBusy: true }, { hasPendingSourceBindingDrafts: true }]) {
            setTemplateRef('importTransactionCheckDataTab', blockedTab);
            bindings.openSourceBindingDialog();
            expect(bindings.showSourceBindingDialog.value).toBe(false);
        }
        setTemplateRef('importTransactionCheckDataTab', {});
        bindings.openSourceBindingDialog();
        expect(bindings.showSourceBindingDialog.value).toBe(true);

        const button = 'data-testid="desktop.import.action.source-binding"';
        expect(await renderDialog(prepareServerSourceBindingPreview)).toContain(button);
        expect(await renderDialog(current => {
            prepareServerSourceBindingPreview(current);
            current.serverPagedPreviewMode.value = false;
        })).not.toContain(button);
    });

    test('delegates only a current source binding reply to the preview tab without fetching the page', async () => {
        const reconcileSourceBinding = jest.fn<(
            row: ImportPreviewRecord, expectedRowVersion: number, authoritativeTransaction: ImportTransaction
        ) => boolean>(() => true);
        await renderDialog(bindings => {
            prepareServerSourceBindingPreview(bindings);
            setTemplateRef('importTransactionCheckDataTab', { reconcileSourceBinding });
            bindings.openSourceBindingDialog();
        });
        const onBound = mockTemplateEvents.find(event => event.name === 'onBound')!.handler;
        const row = { id: 41, row_version: 6, preview_source_account_id: 83 };
        const result = { sessionId: 'source-session', id: 41, expectedRowVersion: 5, row };

        onBound({ ...result, sessionId: 'previous-session' });
        onBound({ ...result, id: 42 });
        onBound({ ...result, row: { ...row, row_version: 5 } });
        expect(reconcileSourceBinding).not.toHaveBeenCalled();
        expect(mockBuildTransaction).not.toHaveBeenCalled();

        onBound({ ...result, row: { ...row, preview_source_account_id: 0 } });
        expect(reconcileSourceBinding).not.toHaveBeenCalled();
        expect(mockCoordinator.abort).not.toHaveBeenCalled();

        onBound(result);
        expect(mockBuildTransaction).toHaveBeenCalledTimes(2);
        expect(reconcileSourceBinding).toHaveBeenCalledTimes(1);
        expect(reconcileSourceBinding).toHaveBeenCalledWith(row, 5, expect.objectContaining({
            _previewId: 41, _rowVersion: 6, sourceAccountId: '83'
        }));
        expect(mockCoordinator.abort).toHaveBeenCalledTimes(1);
        expect(mockFetchImportStage).not.toHaveBeenCalled();
    });

    test('requires a deliberate, clean preview refresh when the bound row could not be adopted', () => {
        const bindings = createBindings();
        prepareServerSourceBindingPreview(bindings);
        const tab = {
            reconcileSourceBinding: jest.fn(() => false),
            refreshSourceBindingPreviewPage: jest.fn()
        };
        setTemplateRef('importTransactionCheckDataTab', tab);
        bindings.openSourceBindingDialog();
        bindings.onSourceAccountBound({
            sessionId: 'source-session', id: 41, expectedRowVersion: 5,
            row: { id: 41, row_version: 6, preview_source_account_id: 83 }
        });
        expect(bindings.sourceBindingNeedsPreviewRefresh.value).toBe(true);
        expect(tab.refreshSourceBindingPreviewPage).not.toHaveBeenCalled();

        bindings.refreshSourceBindingPreview();
        expect(tab.refreshSourceBindingPreviewPage).not.toHaveBeenCalled();
        bindings.showSourceBindingDialog.value = false;
        setTemplateRef('importTransactionCheckDataTab', { ...tab, hasPendingSourceBindingDrafts: true });
        bindings.refreshSourceBindingPreview();
        expect(tab.refreshSourceBindingPreviewPage).not.toHaveBeenCalled();

        setTemplateRef('importTransactionCheckDataTab', tab);
        bindings.refreshSourceBindingPreview();
        expect(tab.refreshSourceBindingPreviewPage).toHaveBeenCalledTimes(1);
        expect(mockFetchImportStage).not.toHaveBeenCalled();
    });

    test('renders every dialog step and auxiliary template branch through the production render function', async () => {
        const warnSpy = jest.spyOn(console, 'warn').mockImplementation(() => undefined);
        Object.assign(mockSourceSelection, {
            showHandlingMethodSelector: true
        });
        const uploadHtml = await renderDialog(bindings => {
            bindings.loading.value = false;
            bindings.importFiles.value = [new File(['a'], 'a.csv')];
        });
        expect(uploadHtml).toContain('desktop.import.dialog');
        expect(uploadHtml).toContain('desktop.import.file-name');
        expect(uploadHtml).toMatch(/<input[^>]*data-testid="desktop\.import\.file-input"[^>]*type="file"[^>]*multiple[^>]*accept="\.csv,\.xls,\.xlsx,\.txt,\.pdf,\.html,\.eml"/);
        expect(uploadHtml).toContain('Data File');
        expect(uploadHtml).toContain('a.csv');
        expect(uploadHtml).toContain('Handling Method');
        expect(mockHandlingMethodItems).toEqual([
            expect.objectContaining({ displayName: 'Auto detect' }),
            expect.objectContaining({ displayName: 'Column Mapping' })
        ]);
        expect(uploadHtml.match(/<div[^>]*data-testid="desktop\.import\.action\.next"[^>]*>/)?.[0]).not.toContain('disabled');
        expect(uploadHtml).not.toContain('desktop.import.pdf-password');

        // 选中 PDF 时才出现打开口令输入框，密码只随本次上传表单提交。
        const pdfHtml = await renderDialog(bindings => {
            bindings.loading.value = false;
            bindings.importFiles.value = [new File(['%PDF-1.5'], 'statement.pdf')];
            bindings.pdfPassword.value = 'secret';
        });
        expect(pdfHtml).toContain('desktop.import.pdf-password');
        expect(pdfHtml).toContain('PDF Password');

        for (const state of ['no-file', 'loading', 'submitting']) {
            const html = await renderDialog(bindings => {
                bindings.loading.value = state === 'loading';
                bindings.submitting.value = state === 'submitting';
                if (state !== 'no-file') bindings.importFiles.value = [new File(['a'], 'a.csv')];
            });
            expect(html).toContain('desktop.import.file-name');
            expect(html.match(/<div[^>]*data-testid="desktop\.import\.action\.next"[^>]*>/)?.[0]).toContain('disabled');
        }

        const config = createConfig();
        const defineHtml = await renderDialog(bindings => {
            bindings.loading.value = false;
            bindings.currentStep.value = 'defineColumn';
            bindings.parsedFileData.value = [['amount']];
            bindings.importFiles.value = [new File(['a'], 'a.csv')];
            bindings.importTransactionDefineColumnTab.value = {
                menus: [{ prependIcon: 'menu', title: 'Mapping menu', disabled: false, onClick: jest.fn() }]
            };
            bindings.showSaveImportConfigDialog.value = true;
            bindings.saveImportConfigName.value = 'Template';
            bindings.saveImportConfigRecommended.value = true;
            bindings.showManageImportConfigDialog.value = true;
            bindings.importConfigList.value = [config];
            bindings.matchedImportConfig.value = config;
            bindings.showEditImportConfigDialog.value = true;
            bindings.editImportConfigName.value = 'Edited';
            bindings.editImportConfigRecommended.value = true;
        });
        expect(defineHtml).toContain('Mapping menu');
        expect(defineHtml).toContain('Saved Templates');

        const scriptHtml = await renderDialog(bindings => {
            bindings.loading.value = false;
            bindings.currentStep.value = 'executeCustomScript';
            bindings.importFiles.value = [new File(['a'], 'a.csv')];
            bindings.importTransactionExecuteCustomScriptTab.value = {
                menus: [{ prependIcon: 'script', title: 'Script menu', disabled: false, onClick: jest.fn() }]
            };
        });
        expect(scriptHtml).toContain('Script menu');

        const checkHtml = await renderDialog(bindings => {
            bindings.loading.value = false;
            bindings.currentStep.value = 'checkData';
            bindings.importTransactionCheckDataTab.value = {
                canImport: true,
                filterMenus: [{ title: 'Signals', summary: 'Learning' }],
                isEditing: false,
                toolMenus: [
                    { title: 'Review', subTitle: 'Selected', prependIcon: 'tool', appendIcon: 'next', disabled: false },
                    { title: 'After divider', divider: true, disabled: true }
                ]
            };
        });
        expect(checkHtml).toContain('Review');
        expect(checkHtml).toContain('Import');

        const resultHtml = await renderDialog(bindings => {
            bindings.loading.value = false;
            bindings.currentStep.value = 'finalResult';
            bindings.importedCount.value = 2;
        });
        expect(resultHtml).toContain('Data Import Completed');
        expect(resultHtml).toContain('Close');

        for (const event of mockTemplateEvents) {
            try {
                let result: any;
                if (event.name.startsWith('onUpdate:')) {
                    result = event.handler(false);
                } else if (event.name === 'onReclassified') {
                    result = event.handler([]);
                } else if (event.name === 'onRequestPage') {
                    result = event.handler(1, 10, {});
                } else {
                    result = event.handler({ target: { files: [] } });
                }
                if (result && typeof result.then === 'function') {
                    await result.catch(() => undefined);
                }
            } catch {
                // The handler itself is the coverage target; stateful actions are verified in dedicated tests.
            }
        }
        await flushAsync();
        warnSpy.mockRestore();
    });

    test('opens, resets, closes, and reports essential-store failures', async () => {
        const bindings = createBindings();
        const defineTab = { reset: jest.fn() };
        const scriptTab = { reset: jest.fn() };
        const checkTab = { reset: jest.fn() };
        setTemplateRef('importTransactionDefineColumnTab', defineTab);
        setTemplateRef('importTransactionExecuteCustomScriptTab', scriptTab);
        setTemplateRef('importTransactionCheckDataTab', checkTab);

        bindings.serverSessionId.value = 'old-session';
        const opened = bindings.open();
        await flushAsync();
        expect(bindings.showState.value).toBe(true);
        expect(bindings.loading.value).toBe(false);
        expect(mockAccountStore.loadAllAccounts).toHaveBeenCalledWith({ force: false });
        expect(defineTab.reset).toHaveBeenCalled();
        expect(scriptTab.reset).toHaveBeenCalled();
        expect(checkTab.reset).toHaveBeenCalled();
        expect(mockCoordinator.abort).toHaveBeenCalled();
        bindings.close(true);
        await expect(opened).resolves.toBeUndefined();
        expect(bindings.showState.value).toBe(false);

        const failureBindings = createBindings();
        const loadError = Object.assign(new Error('load failed'), { processed: false });
        mockAccountStore.loadAllAccounts.mockRejectedValueOnce(loadError);
        const failedOpen = failureBindings.open();
        await expect(failedOpen).rejects.toThrow('load failed');
        expect(failureBindings.showState.value).toBe(false);
        expect(mockLogger.error).toHaveBeenCalledWith(
            'failed to load essential data for importing transaction',
            loadError
        );
    });

    test('keeps every reopen busy until the recoverable-session gate completes', async () => {
        const bindings = createBindings();
        const firstOpen = bindings.open();
        await flushAsync();
        expect(bindings.loading.value).toBe(false);
        await bindings.close(true);
        await expect(firstOpen).resolves.toBeUndefined();

        let resolveRecovery!: (value: any) => void;
        mockServices.getRecoverableImportSessions.mockReturnValueOnce(new Promise(resolve => {
            resolveRecovery = resolve;
        }));
        const secondOpen = bindings.open();
        await Promise.resolve();
        expect(bindings.loading.value).toBe(true);
        expect(bindings.showState.value).toBe(true);

        resolveRecovery({ data: { result: [] } });
        await flushAsync();
        expect(bindings.loading.value).toBe(false);
        await bindings.close(true);
        await expect(secondOpen).resolves.toBeUndefined();
    });

    test('selects import files through both input paths and computes display names', async () => {
        const bindings = createBindings();
        const snackbar = createSnackbar();
        setTemplateRef('snackbar', snackbar);

        bindings.submitting.value = true;
        await bindings.showOpenFileDialog();
        expect(mockOpenImportFileDialog).not.toHaveBeenCalled();
        bindings.submitting.value = false;
        await bindings.showOpenFileDialog();
        expect(mockOpenImportFileDialog).toHaveBeenCalledWith(expect.objectContaining({
            accept: '.csv,.xls,.xlsx,.txt,.pdf,.html,.eml',
            defaultDirectoryHandle: null,
            onFilesSelected: expect.any(Function)
        }));
        const pickerError = new DOMException('permission denied', 'SecurityError');
        mockOpenImportFileDialog.mockRejectedValueOnce(pickerError);
        await bindings.showOpenFileDialog();
        expect(snackbar.showError).toHaveBeenCalledWith(expect.stringContaining('permission denied'));
        expect(mockLogger.warn).toHaveBeenCalledWith(
            '[三阶段导入] 打开文件选择器失败:',
            pickerError
        );

        bindings.setImportFile(undefined as unknown as Event);
        bindings.setImportFile({ target: null } as unknown as Event);
        bindings.setImportFile({ target: { files: [] } } as unknown as Event);
        const first = new File(['one'], 'first.csv');
        const second = new File(['two'], 'second.csv');
        const input = { files: [first], value: 'selected' };
        bindings.setImportFile({ target: input } as unknown as Event);
        expect(input.value).toBe('');
        expect(bindings.fileName.value).toBe('first.csv');
        expect(bindings.importFile.value).toBe(first);
        expect(bindings.importFiles.value).toEqual([first]);

        expect(mockOpenImportFileDialog.mock.calls).toHaveLength(2);
        const { onFilesSelected } = mockOpenImportFileDialog.mock.calls[0]![0];
        onFilesSelected([first, second]);
        expect(bindings.importFile.value).toBe(first);
        expect(bindings.importFiles.value).toEqual([first, second]);
        expect(bindings.fileName.value).toBe('2 files selected');
        expect(bindings.processDSVMethod.value).toBe(0);
        expect(mockLogMilestone).toHaveBeenCalledWith('files_selected_at', {
            file_count: 2,
            total_size_bytes: 6
        });
        expect(bindings.activeImportSource.value.fileFormat).toBe('csv');
    });

    test('offers the newest unfinished preview and resumes it when confirmed', async () => {
        const bindings = createBindings();
        const confirmation = { open: jest.fn<(...args: any[]) => Promise<boolean>>(async () => true) };
        setTemplateRef('confirmDialog', confirmation);
        mockServices.getRecoverableImportSessions.mockResolvedValueOnce({
            data: {
                result: [{
                    session_id: 'recover-session',
                    session_version: 4,
                    status: 'preview',
                    created_at: '2026-08-26T01:00:00Z',
                    parsed_count: 12,
                    preview_count: 9,
                    file_paths: []
                }]
            }
        });

        const pending = bindings.open();
        await flushAsync();

        expect(confirmation.open).toHaveBeenCalledWith(
            'Unfinished import session found',
            'Resume the previous import preview?',
            expect.objectContaining({ details: ['2026-08-26T01:00:00Z · #9'] })
        );
        expect(bindings.serverSessionId.value).toBe('recover-session');
        expect(bindings.currentStep.value).toBe('checkData');
        expect(bindings.serverPagedPreviewMode.value).toBe(true);
        expect(bindings.previewTotalCount.value).toBe(9);

        await bindings.close(false);
        expect(mockServices.deleteImportSession).toHaveBeenCalledWith({ sessionId: 'recover-session' });
        await expect(pending).rejects.toBeUndefined();
    });

    test('preserves retained unfinished previews when recovery is declined', async () => {
        const bindings = createBindings();
        setTemplateRef('confirmDialog', {
            open: jest.fn<(...args: any[]) => Promise<boolean>>(async () => false)
        });
        mockServices.getRecoverableImportSessions.mockResolvedValueOnce({
            data: {
                result: [
                    { session_id: 'latest-session', preview_count: 3, created_at: 'latest' },
                    { session_id: 'previous-session', preview_count: 2, created_at: 'previous' }
                ]
            }
        });

        const pending = bindings.open();
        await flushAsync();

        expect(mockServices.deleteImportSession).not.toHaveBeenCalled();
        expect(bindings.currentStep.value).toBe('uploadFile');
        await bindings.close(true);
        await expect(pending).resolves.toBeUndefined();
    });

    test('keeps directory preference failure nonfatal but blocks import when recovery lookup fails', async () => {
        const bindings = createBindings();
        const directoryError = new Error('directory unavailable');
        mockGetDefaultImportDirectoryHandle.mockRejectedValueOnce(directoryError);

        const pending = bindings.open();
        await flushAsync();

        expect(bindings.showState.value).toBe(true);
        expect(bindings.currentStep.value).toBe('uploadFile');
        expect(mockLogger.warn).toHaveBeenCalledWith(
            '[三阶段导入] 读取默认导入位置失败:',
            directoryError
        );
        await bindings.close(true);
        await expect(pending).resolves.toBeUndefined();

        const recoveryBindings = createBindings();
        const snackbar = createSnackbar();
        const recoveryError = new Error('recovery unavailable');
        setTemplateRef('snackbar', snackbar);
        mockServices.getRecoverableImportSessions.mockRejectedValueOnce(recoveryError);
        const failedOpen = recoveryBindings.open();
        await expect(failedOpen).rejects.toBe(recoveryError);
        expect(mockLogger.warn).toHaveBeenCalledWith(
            '[三阶段导入] 检查残留会话失败:',
            recoveryError
        );
        expect(snackbar.showError).toHaveBeenCalledWith('recovery unavailable');
        expect(recoveryBindings.showState.value).toBe(false);
    });

    test('declining recovery never calls even an unavailable cleanup endpoint', async () => {
        const bindings = createBindings();
        const snackbar = createSnackbar();
        setTemplateRef('snackbar', snackbar);
        setTemplateRef('confirmDialog', {
            open: jest.fn<(...args: any[]) => Promise<boolean>>(async () => false)
        });
        mockServices.getRecoverableImportSessions.mockResolvedValueOnce({
            data: {
                result: [
                    { session_id: 'cleanup-ok', preview_count: 2, created_at: 'latest' },
                    { session_id: 'cleanup-failed', preview_count: 1, created_at: 'previous' }
                ]
            }
        });
        mockServices.deleteImportSession.mockRejectedValue(new Error('cleanup unavailable'));

        const failedOpen = bindings.open();
        await flushAsync();
        expect(mockServices.deleteImportSession).not.toHaveBeenCalled();
        expect(snackbar.showError).not.toHaveBeenCalled();
        expect(bindings.showState.value).toBe(true);
        await bindings.close(true);
        await expect(failedOpen).resolves.toBeUndefined();
    });

    test('loads, applies, edits, saves, and removes mapping templates across success and failure paths', async () => {
        const bindings = createBindings();
        const snackbar = createSnackbar();
        const mapping = {
            columnMapping: { amount: 1 },
            transactionTypeMapping: { Expense: 3 },
            includeHeader: true,
            timeFormat: 'YYYY-MM-DD',
            timezoneFormat: '',
            amountDecimalSeparator: '.',
            amountDigitGroupingSymbol: ','
        };
        const defineTab = {
            applyFieldMappings: jest.fn(),
            generateResult: jest.fn<(...args: any[]) => any>(() => mapping),
            reset: jest.fn()
        };
        const confirmDialog = { open: jest.fn(async () => true) };
        setTemplateRef('snackbar', snackbar);
        setTemplateRef('confirmDialog', confirmDialog);
        setTemplateRef('importTransactionDefineColumnTab', defineTab);
        bindings.importFiles.value = [new File(['a'], 'input.csv')];
        bindings.parsedFileData.value = [['date', 'amount'], ['2026-07-10', '-12.34']];

        const config = createConfig();
        mockServices.getImportConfigs.mockResolvedValueOnce({ data: { result: [{}, config] } });
        await bindings.openManageImportConfigDialog();
        expect(bindings.importConfigList.value).toEqual([config]);
        expect(bindings.showManageImportConfigDialog.value).toBe(true);
        bindings.applyImportConfig(config);
        expect(defineTab.applyFieldMappings).toHaveBeenCalledWith(config.fieldMappings);
        expect(bindings.parsedFileDelimiter.value).toBe(',');

        bindings.openEditImportConfigDialog(config);
        expect(bindings.editImportConfigName.value).toBe('CSV template');
        expect(bindings.editImportConfigRecommended.value).toBe(true);
        bindings.editImportConfigName.value = ' Edited ';
        bindings.editImportConfigDescription.value = ' Changed ';
        bindings.matchedImportConfig.value = config;
        mockServices.getImportConfigs.mockResolvedValue({ data: { result: [config] } });
        await bindings.saveEditedImportConfig();
        expect(mockServices.saveImportConfig).toHaveBeenCalledWith(expect.objectContaining({
            id: 7,
            name: 'Edited',
            description: 'Changed',
            hasHeader: true
        }));
        expect(bindings.matchedImportConfig.value.name).toBe('Edited');
        expect(snackbar.showMessage).toHaveBeenCalledWith('模板已更新');

        bindings.editingImportConfig.value = null;
        await bindings.saveEditedImportConfig();
        bindings.editingImportConfig.value = config;
        bindings.editImportConfigName.value = '   ';
        await bindings.saveEditedImportConfig();
        bindings.editImportConfigName.value = 'Broken';
        mockServices.saveImportConfig.mockResolvedValueOnce({ data: { success: false } });
        await bindings.saveEditedImportConfig();
        mockServices.saveImportConfig.mockRejectedValueOnce(new Error('save unavailable'));
        await bindings.saveEditedImportConfig();
        expect(snackbar.showError).toHaveBeenCalledWith('Unable to update saved template');

        bindings.matchedImportConfig.value = config;
        confirmDialog.open.mockResolvedValueOnce(false);
        bindings.removeImportConfig(config);
        await flushAsync();
        expect(mockServices.deleteImportConfig).not.toHaveBeenCalled();
        expect(bindings.matchedImportConfig.value).toEqual(config);
        bindings.removeImportConfig(config);
        await flushAsync();
        expect(mockServices.deleteImportConfig).toHaveBeenCalledWith({ id: 7 });
        expect(bindings.matchedImportConfig.value).toBeNull();
        mockServices.deleteImportConfig.mockResolvedValueOnce({ data: { success: false } });
        bindings.removeImportConfig(config);
        await flushAsync();
        mockServices.deleteImportConfig.mockRejectedValueOnce(new Error('delete unavailable'));
        bindings.removeImportConfig(config);
        await flushAsync();
        expect(snackbar.showError).toHaveBeenCalledWith('Unable to delete saved template');

        mockServices.getImportConfigs.mockRejectedValueOnce(new Error('list unavailable'));
        await bindings.openManageImportConfigDialog();
        expect(snackbar.showError).toHaveBeenCalledWith('Unable to load saved templates');

        mockServices.getImportConfigs.mockResolvedValueOnce({ data: { result: [] } });
        bindings.openSaveImportConfigDialog();
        await flushAsync();
        expect(bindings.showSaveImportConfigDialog.value).toBe(true);
        expect(bindings.saveImportConfigRecommended.value).toBe(true);
        bindings.saveImportConfigName.value = ' New template ';
        bindings.saveImportConfigDescription.value = ' Saved description ';
        bindings.parsedFileEncoding.value = 'gb18030';
        await bindings.saveCurrentImportConfig();
        expect(mockServices.saveImportConfig).toHaveBeenLastCalledWith(expect.objectContaining({
            name: 'New template',
            fileFormat: 'csv',
            sampleHeaders: ['date', 'amount'],
            dateFormat: 'YYYY-MM-DD',
            encoding: 'gb18030',
            skipRows: 0,
            customRules: {}
        }));
        expect(bindings.matchedImportConfig.value).toMatchObject({ id: 11, name: 'New template' });

        defineTab.generateResult.mockReturnValueOnce(null);
        await bindings.saveCurrentImportConfig();
        bindings.parsedFileData.value = [];
        await bindings.saveCurrentImportConfig();
        bindings.parsedFileData.value = [['amount']];
        mockServices.saveImportConfig.mockRejectedValueOnce(new Error('save unavailable'));
        await bindings.saveCurrentImportConfig();
        expect(snackbar.showError).toHaveBeenCalledWith('Unable to save data mapping file');

        bindings.parsedFileData.value = undefined;
        bindings.openSaveImportConfigDialog();
        mockServices.getImportConfigs.mockRejectedValueOnce(new Error('list unavailable'));
        bindings.parsedFileData.value = [['amount']];
        bindings.openSaveImportConfigDialog();
        await flushAsync();
        expect(snackbar.showError).toHaveBeenCalledWith('Unable to load saved templates');
    });

    test('prepares unmatched files and advances column mapping files into deduplication', async () => {
        const bindings = createBindings();
        const snackbar = createSnackbar();
        setTemplateRef('snackbar', snackbar);

        await bindings.executeColumnMappingImport();
        expect(snackbar.showError).toHaveBeenCalledWith('Column mapping tab not ready');

        const mapping = {
            columnMapping: { amount: 1 },
            transactionTypeMapping: { Expense: 3 },
            includeHeader: true,
            timeFormat: 'YYYY-MM-DD',
            timezoneFormat: 'offset',
            amountDecimalSeparator: '.',
            amountDigitGroupingSymbol: ','
        };
        const defineTab = {
            applyFieldMappings: jest.fn(),
            generateResult: jest.fn<(...args: any[]) => any>(),
            reset: jest.fn()
        };
        setTemplateRef('importTransactionDefineColumnTab', defineTab);
        await bindings.executeColumnMappingImport();
        defineTab.generateResult.mockReturnValue(mapping);
        await bindings.executeColumnMappingImport();
        expect(snackbar.showError).toHaveBeenCalledWith('No unmatched file to process');

        bindings.serverSessionId.value = 'session-map';
        bindings.unmatchedFilesQueue.value = [
            { originalName: 'first.csv', tempPath: 'first.tmp' },
            { originalName: 'second.csv', tempPath: 'second.tmp' }
        ];
        bindings.parsedFileEncoding.value = 'gb18030';
        bindings.parsedFileDelimiter.value = ';';
        mockServices.matchImportConfig.mockResolvedValueOnce({
            data: { success: true, result: createConfig({ name: 'Matched' }) }
        });
        await bindings.executeColumnMappingImport();
        expect(mockServices.parseGenericIntoSession).toHaveBeenCalledWith(expect.objectContaining({
            sessionId: 'session-map',
            tempPath: 'first.tmp',
            columnMapping: { amount: 1 },
            transactionTypeMapping: { Expense: 3 },
            hasHeaderLine: true,
            fileEncoding: 'gb18030',
            delimiter: ';'
        }));
        expect(bindings.currentUnmatchedIndex.value).toBe(1);
        expect(bindings.currentStep.value).toBe('defineColumn');
        expect(defineTab.applyFieldMappings).toHaveBeenCalled();
        expect(mockServices.previewImportFileFromTemp).toHaveBeenLastCalledWith({
            sessionId: 'session-map',
            tempPath: 'second.tmp',
            fileEncoding: 'auto',
            delimiter: undefined
        });

        mockFetchImportStage.mockResolvedValueOnce(createResponse({
            result: { success: true, data: { after_dedup: 2, dedup_stats: { exact: 1 } } }
        }));
        await bindings.executeColumnMappingImport();
        expect(mockFetchImportStage).toHaveBeenLastCalledWith(
            'bills/import/v2/dedup',
            { method: 'POST', data: { session_id: 'session-map', include_preview: false } },
            '阶段2去重',
            DEFAULT_IMPORT_API_TIMEOUT
        );
        expect(bindings.currentStep.value).toBe('checkData');
        expect(bindings.previewTotalCount.value).toBe(2);
        expect(bindings.serverPagedPreviewMode.value).toBe(true);
        expect(bindings.importProcess.value).toBe(100);

        mockServices.parseGenericIntoSession.mockResolvedValueOnce({ data: { success: false, error: 'bad mapping' } });
        await expect(bindings.executeColumnMappingImport()).rejects.toThrow('bad mapping');
    });

    test('covers preview matching, automatic suggestions, empty files, and matching service failures', async () => {
        const bindings = createBindings();
        const snackbar = createSnackbar();
        const defineTab = { applyFieldMappings: jest.fn(), reset: jest.fn() };
        setTemplateRef('snackbar', snackbar);
        setTemplateRef('importTransactionDefineColumnTab', defineTab);
        bindings.serverSessionId.value = 'session-preview-mapping';
        bindings.unmatchedFilesQueue.value = [{ originalName: 'empty.xlsx', tempPath: 'empty.tmp' }];

        mockServices.previewImportFileFromTemp.mockResolvedValueOnce({ data: { result: { sampleData: [] } } });
        await bindings.prepareColumnMappingForUnmatchedFile(bindings.unmatchedFilesQueue.value[0]);
        expect(snackbar.showError).toHaveBeenCalledWith('文件 empty.xlsx 没有可导入的数据');

        mockServices.previewImportFileFromTemp.mockResolvedValueOnce({ data: { result: { sampleData: [[]] } } });
        await bindings.prepareColumnMappingForUnmatchedFile(bindings.unmatchedFilesQueue.value[0]);
        expect(bindings.parsedFileData.value).toEqual([[]]);

        const matched = createConfig({ name: 'Auto matched', delimiter: ';', encoding: 'gb18030' });
        mockServices.previewImportFileFromTemp.mockResolvedValueOnce({
            data: { result: { sampleData: [['date', 'amount'], ['2026-07-10', '-12.34']], delimiter: ',', encoding: 'gb18030' } }
        });
        mockServices.matchImportConfig.mockResolvedValueOnce({ data: { success: true, result: matched } });
        await bindings.prepareColumnMappingForUnmatchedFile(bindings.unmatchedFilesQueue.value[0]);
        expect(bindings.matchedImportConfig.value).toEqual(matched);
        expect(mockServices.matchImportConfig).toHaveBeenLastCalledWith({
            fileFormat: 'excel',
            headers: ['date', 'amount']
        });
        expect(bindings.parsedFileDelimiter.value).toBe(';');
        expect(bindings.parsedFileEncoding.value).toBe('gb18030');
        expect(snackbar.showMessage).toHaveBeenCalledWith('matched:Auto matched');

        mockServices.previewImportFileFromTemp.mockResolvedValueOnce({
            data: { result: { sampleData: [['date', 'amount'], ['2026-07-10', '-12.34']], delimiter: ',' } }
        });
        mockServices.matchImportConfig.mockRejectedValueOnce(new Error('match unavailable'));
        mockServices.suggestImportConfig.mockResolvedValueOnce({
            data: { result: { columnMapping: { amount: 1 }, includeHeader: true } }
        });
        await bindings.prepareColumnMappingForUnmatchedFile(bindings.unmatchedFilesQueue.value[0]);
        expect(snackbar.showMessage).toHaveBeenCalledWith('已自动建议列映射');

        mockServices.previewImportFileFromTemp.mockResolvedValueOnce({
            data: { result: { sampleData: [['date'], ['2026-07-10']] } }
        });
        mockServices.matchImportConfig.mockResolvedValueOnce({ data: { success: false } });
        mockServices.suggestImportConfig.mockRejectedValueOnce(new Error('suggest unavailable'));
        await bindings.prepareColumnMappingForUnmatchedFile(bindings.unmatchedFilesQueue.value[0]);
        expect(mockLogger.warn).toHaveBeenCalledWith('failed to suggest import config', expect.any(Error));
    });

    test('executes parser then dedup in order and routes unmatched files to manual mapping', async () => {
        const bindings = createBindings();
        bindings.showState.value = true;
        const snackbar = createSnackbar();
        const defineTab = { applyFieldMappings: jest.fn(), reset: jest.fn(), generateResult: jest.fn() };
        setTemplateRef('snackbar', snackbar);
        setTemplateRef('importTransactionDefineColumnTab', defineTab);

        await bindings.parseData();
        expect(snackbar.showError).toHaveBeenCalledWith('Please select at least one file');

        bindings.importFiles.value = [new File(['amount\n-12.34'], 'matched.csv')];
        mockFetchImportStage
            .mockResolvedValueOnce(createResponse({
                result: { success: true, data: { session_id: 'session-direct', parsed_count: 1, unmatched_files: [] } }
            }))
            .mockResolvedValueOnce(createResponse({
                result: { success: true, data: { preview_count: 1, dedup_stats: {} } }
            }));
        await bindings.parseData();
        expect(mockFetchImportStage.mock.calls.slice(-2).map(call => call[0])).toEqual([
            'bills/import/v2/parse',
            'bills/import/v2/dedup'
        ]);
        expect(bindings.serverSessionId.value).toBe('session-direct');
        expect(bindings.currentStep.value).toBe('checkData');
        const parseOptions = mockFetchImportStage.mock.calls.at(-2)?.[1];
        expect(parseOptions.headers).toBeUndefined();
        expect(parseOptions.data.get('parser_type')).toBe('auto');

        const unmatchedBindings = createBindings();
        unmatchedBindings.showState.value = true;
        setTemplateRef('snackbar', snackbar);
        setTemplateRef('importTransactionDefineColumnTab', defineTab);
        unmatchedBindings.importFiles.value = [new File(['amount\n-12.34'], 'generic.csv')];
        mockFetchImportStage.mockResolvedValueOnce(createResponse({
            result: {
                success: true,
                data: {
                    session_id: 'session-generic',
                    parsed_count: 0,
                    unmatched_files: [{ original_name: 'generic.csv', temp_path: 'generic.tmp' }]
                }
            }
        }));
        mockServices.matchImportConfig.mockResolvedValueOnce({ data: { success: false } });
        await unmatchedBindings.parseData();
        expect(unmatchedBindings.unmatchedFilesQueue.value).toEqual([
            { originalName: 'generic.csv', tempPath: 'generic.tmp', reason: undefined }
        ]);
        expect(mockServices.previewImportFileFromTemp).toHaveBeenLastCalledWith({
            sessionId: 'session-generic',
            tempPath: 'generic.tmp',
            fileEncoding: 'auto',
            delimiter: undefined
        });
        expect(unmatchedBindings.currentStep.value).toBe('defineColumn');

        unmatchedBindings.currentStep.value = 'defineColumn';
        defineTab.generateResult.mockReturnValueOnce(null);
        await unmatchedBindings.parseData();
        expect(unmatchedBindings.submitting.value).toBe(false);
        defineTab.generateResult.mockImplementationOnce(() => { throw new Error('mapping crashed'); });
        await unmatchedBindings.parseData();
        expect(snackbar.showError).toHaveBeenCalledWith('Unable to parse import file');
    });

    test('fails the whole batch clearly when an unmatched file is an unsupported legacy spreadsheet', async () => {
        const bindings = createBindings();
        bindings.showState.value = true;
        const snackbar = createSnackbar();
        setTemplateRef('snackbar', snackbar);
        bindings.importFiles.value = [new File(['legacy'], 'legacy.xls')];
        mockFetchImportStage.mockResolvedValueOnce(createResponse({
            result: {
                success: true,
                data: {
                    session_id: 'session-unsupported-xls',
                    parsed_count: 3,
                    unmatched_files: [{
                        original_name: 'legacy.xls',
                        temp_path: 'legacy.tmp',
                        reason: 'Presentation text is not the API discriminator',
                        error_code: 'unsupported_legacy_xls'
                    }]
                }
            }
        }));

        await bindings.parseData();

        expect(snackbar.showError).toHaveBeenCalledWith(
            '不支持旧版二进制 XLS：legacy.xls。请先转换为 XLSX 或 CSV 后重新导入。'
        );
        expect(bindings.currentStep.value).toBe('uploadFile');
        expect(bindings.unmatchedFilesQueue.value).toEqual([]);
        expect(bindings.serverSessionId.value).toBe('');
        expect(mockServices.deleteImportSession).toHaveBeenCalledWith({ sessionId: 'session-unsupported-xls' });
        expect(mockServices.previewImportFileFromTemp).not.toHaveBeenCalled();
    });

    test.each(['invalid_pdf', 'pdf_too_large', 'pdf_password_required', 'no_match', undefined])(
        'stops mixed PDF failures (%s) without losing editable retry input', async errorCode => {
            const bindings = createBindings();
            bindings.showState.value = true;
            const snackbar = createSnackbar();
            setTemplateRef('snackbar', snackbar);
            const files = [new File(['pdf'], 'statement.PDF'), new File(['csv'], 'normal.csv')];
            bindings.importFiles.value = files;
            bindings.pdfPassword.value = ' fixture-pass ';
            mockFetchImportStage.mockResolvedValueOnce(createResponse({ result: {
                success: true, data: {
                    session_id: 'session-pdf', parsed_count: 3,
                    unmatched_files: [{ original_name: 'statement.PDF', temp_path: 'pdf.tmp', errorCode }]
                }
            } }));

            await bindings.parseData();

            expect(snackbar.showError).toHaveBeenCalledWith(expect.stringContaining('statement.PDF'));
            expect(bindings.currentStep.value).toBe('uploadFile');
            expect(bindings.unmatchedFilesQueue.value).toEqual([]);
            expect(bindings.serverSessionId.value).toBe('');
            expect(bindings.importFiles.value).toEqual(files);
            expect(bindings.pdfPassword.value).toBe(' fixture-pass ');
            expect(mockFetchImportStage).toHaveBeenCalledTimes(1);
            expect(mockServices.previewImportFileFromTemp).not.toHaveBeenCalled();
            expect(mockServices.confirmImportPreview).not.toHaveBeenCalled();
            expect(mockServices.deleteImportSession).toHaveBeenCalledTimes(1);
            expect(mockServices.deleteImportSession).toHaveBeenCalledWith({ sessionId: 'session-pdf' });
            void bindings.open();
            expect(bindings.pdfPassword.value).toBe('');
            expect(bindings.importFiles.value).toEqual([]);
        }
    );

    test('shows the repayment-only reason without starting Stage 2 or exposing the response JSON', async () => {
        const bindings = createBindings();
        bindings.showState.value = true;
        const snackbar = createSnackbar();
        setTemplateRef('snackbar', snackbar);
        const file = new File(['synthetic'], 'statement.pdf');
        bindings.importFiles.value = [file];
        bindings.pdfPassword.value = ' fixture-pass ';
        const reason = '账单仅包含信用卡还款，没有可导入的交易。';
        const rejected = createResponse({
            ok: false,
            status: 422,
            contentType: 'application/json',
            text: JSON.stringify({ success: false, error: reason, code: 'statement_no_importable_transactions' })
        });
        mockFetchImportStage.mockResolvedValueOnce(rejected);

        await bindings.parseData();

        expect(snackbar.showError).toHaveBeenCalledTimes(1);
        expect(snackbar.showError).toHaveBeenCalledWith(`导入失败: Error: 阶段1失败: ${reason}`);
        expect(mockFetchImportStage.mock.calls.map(call => call[0])).toEqual(['bills/import/v2/parse']);
        expect(rejected.read).toHaveBeenCalledTimes(1);
        expect(bindings.currentStep.value).toBe('uploadFile');
        expect(bindings.serverSessionId.value).toBe('');
        expect(bindings.importFiles.value).toEqual([file]);
        expect(bindings.pdfPassword.value).toBe(' fixture-pass ');
        expect(mockServices.previewImportFileFromTemp).not.toHaveBeenCalled();
        expect(mockServices.deleteImportSession).not.toHaveBeenCalled();
        expect(globalThis.fetch).not.toHaveBeenCalled();
    });

    test('reports parser and dedup HTTP/business failures and cleans created sessions', async () => {
        const bindings = createBindings();
        bindings.showState.value = true;
        const snackbar = createSnackbar();
        setTemplateRef('snackbar', snackbar);
        bindings.importFiles.value = [new File(['a'], 'failure.csv')];

        mockFetchImportStage.mockResolvedValueOnce(createResponse({ ok: false, text: 'parse rejected' }));
        await bindings.parseData();
        expect(snackbar.showError).toHaveBeenCalledWith(expect.stringContaining('阶段1失败: parse rejected'));

        mockFetchImportStage.mockResolvedValueOnce(createResponse({ result: { success: false, error: 'no session' } }));
        await bindings.parseData();
        expect(snackbar.showError).toHaveBeenCalledWith(expect.stringContaining('no session'));

        mockFetchImportStage
            .mockResolvedValueOnce(createResponse({
                result: { success: true, data: { session_id: 'session-dedup-fail', unmatched_files: [] } }
            }))
            .mockResolvedValueOnce(createResponse({ ok: false, text: 'dedup rejected' }));
        await bindings.parseData();
        await flushAsync();
        expect(snackbar.showError).toHaveBeenCalledWith(expect.stringContaining('阶段2失败: dedup rejected'));
        expect(mockServices.deleteImportSession).toHaveBeenCalledWith({ sessionId: 'session-dedup-fail' });

        mockFetchImportStage
            .mockResolvedValueOnce(createResponse({
                result: { success: true, data: { session_id: 'session-cleanup-fail', unmatched_files: [] } }
            }))
            .mockResolvedValueOnce(createResponse({ ok: false, text: 'dedup failed again' }));
        mockServices.deleteImportSession.mockRejectedValueOnce(new Error('cleanup failed after parse'));
        await bindings.parseData();
        expect(bindings.serverSessionId.value).toBe('session-cleanup-fail');
        expect(mockLogger.warn).toHaveBeenCalledWith(
            '[三阶段导入] 失败后清理会话失败:',
            expect.any(Error)
        );

        bindings.serverSessionId.value = 'session-business-fail';
        mockFetchImportStage.mockResolvedValueOnce(createResponse({
            result: { success: false, error: 'dedup business failed', data: {} }
        }));
        await expect(bindings.executeStage2Dedup()).rejects.toThrow('dedup business failed');
    });

    test('loads server-paged preview data with sorting, filters, stale-response guards, and request errors', async () => {
        const bindings = createBindings();
        const snackbar = createSnackbar();
        setTemplateRef('snackbar', snackbar);

        await bindings.fetchPreviewPage();
        expect(mockFetchImportStage).not.toHaveBeenCalled();
        bindings.serverSessionId.value = 'session-preview';
        const previewRecord = { id: 31, selected: true, amountCents: -1234 };
        mockFetchImportStage.mockResolvedValueOnce(createResponse({
            result: {
                success: true,
                data: { preview: [previewRecord], total: '4', metadata: { selected_count: 2 } }
            }
        }));
        await bindings.fetchPreviewPage(0, 0, {
            sortBy: ' amount ',
            sortDirection: 'desc',
            filters: { signal: 'learning' }
        });
        expect(mockFetchImportStage).toHaveBeenLastCalledWith(
            'bills/import/v2/preview/session-preview',
            { method: 'GET', params: expect.any(URLSearchParams), signal: expect.any(Object) },
            '预览分页加载'
        );
        expect(mockFetchImportStage.mock.calls.at(-1)?.[1].params.toString()).toBe('page=1&page_size=10&sort_by=amount&sort_direction=desc&signal=learning');
        expect(bindings.importTransactions.value).toEqual([expect.objectContaining({ _previewId: 31 })]);
        expect(bindings.previewTotalCount.value).toBe(4);
        expect(bindings.previewMetadata.value).toEqual({ selected_count: 2 });
        expect(mockLogMilestone).toHaveBeenCalledWith('first_operable_preview_at', expect.objectContaining({
            row_count: 1,
            total: 4
        }));

        mockCoordinator.begin.mockReturnValueOnce(null);
        await bindings.fetchPreviewPage(2, 10);

        mockFetchImportStage.mockResolvedValueOnce(createResponse({ result: { success: true, data: { preview: [] } } }));
        mockCoordinator.isCurrent.mockReturnValueOnce(false);
        await bindings.fetchPreviewPage(2, 10);

        mockFetchImportStage.mockResolvedValueOnce(createResponse({ result: { success: true, data: { preview: [] } } }));
        mockCoordinator.isCurrent.mockReturnValueOnce(true).mockReturnValueOnce(false);
        await bindings.fetchPreviewPage(2, 10);

        mockFetchImportStage.mockResolvedValueOnce(createResponse({ ok: false, text: 'preview rejected' }));
        await expect(bindings.fetchPreviewPage(2, 10)).rejects.toThrow('preview rejected');
        mockFetchImportStage.mockRejectedValueOnce({ code: 'ERR_CANCELED' });
        await expect(bindings.fetchPreviewPage(2, 10)).resolves.toBeUndefined();
        mockFetchImportStage.mockResolvedValueOnce(createResponse({ result: { success: false, error: 'preview business failed' } }));
        await expect(bindings.fetchPreviewPage(2, 10)).rejects.toThrow('preview business failed');
        mockFetchImportStage.mockRejectedValueOnce({ name: 'AbortError' });
        await expect(bindings.fetchPreviewPage(2, 10)).resolves.toBeUndefined();
        mockFetchImportStage.mockRejectedValueOnce(new Error('preview unavailable'));
        await expect(bindings.fetchPreviewPage(2, 10)).rejects.toThrow('preview unavailable');
        expect(mockCoordinator.finish).toHaveBeenCalled();

        bindings.pendingInitialCheckDataPageRequest.value = {
            page: 1,
            pageSize: 10,
            sortBy: '',
            sortDirection: 'asc'
        };
        bindings.previewPageSortBy.value = '';
        bindings.previewPageSortDirection.value = 'asc';
        mockFetchImportStage.mockResolvedValueOnce(createResponse({ result: { success: true, data: { preview: [] } } }));
        await bindings.onCheckDataPageRequested();
        expect(bindings.pendingInitialCheckDataPageRequest.value).toBeNull();
        mockFetchImportStage.mockRejectedValueOnce({ name: 'AbortError' });
        await bindings.onCheckDataPageRequested(3, 20, { sortBy: 'date', sortDirection: 'desc' });
        mockFetchImportStage.mockRejectedValueOnce(new Error('page unavailable'));
        await bindings.onCheckDataPageRequested(3, 20, { filters: { signal: 'llm' } });
        expect(snackbar.showError).toHaveBeenCalledWith(expect.stringContaining('page unavailable'));
        bindings.abortPendingPreviewPageRequest();
        expect(mockCoordinator.abort).toHaveBeenCalled();
    });

    test('preview race: obsolete HTTP errors are discarded before reading their data', async () => {
        const { bindings, snackbar } = createCoordinatedPreview();
        const oldHeaders = deferredPreviewResult<ReturnType<typeof createResponse>>();
        const oldResponse = createResponse({ ok: false, status: 503 });
        mockFetchImportStage.mockReturnValueOnce(oldHeaders.promise).mockResolvedValueOnce(successfulPreviewResponse(87));

        const oldRequest = bindings.onCheckDataPageRequested(2, 10);
        await bindings.onCheckDataPageRequested(3, 10);
        expect(mockFetchImportStage.mock.calls[0]?.[1].signal.aborted).toBe(true);

        oldHeaders.resolve(oldResponse);
        await oldRequest;

        expect(oldResponse.read).not.toHaveBeenCalled();
        expect(snackbar.showError).not.toHaveBeenCalled();
        expect(bindings.importTransactions.value).toEqual([expect.objectContaining({ _previewId: 87 })]);
    });

    test('preview race: an old 503 body cannot report after replacement or clear the newer handle', async () => {
        const { bindings, snackbar } = createCoordinatedPreview();
        const old = suspendedPreviewServiceError();
        const newerHeaders = deferredPreviewResult<ReturnType<typeof createResponse>>();
        mockFetchImportStage.mockResolvedValueOnce(old.response).mockReturnValueOnce(newerHeaders.promise);

        const oldRequest = bindings.onCheckDataPageRequested(2, 10);
        await old.reading.promise; // The request is current when envelope interpretation starts.
        expect(mockFetchImportStage.mock.calls[0]?.[1].signal.aborted).toBe(false);
        const newRequest = bindings.onCheckDataPageRequested(3, 10);
        expect(mockFetchImportStage.mock.calls[0]?.[1].signal.aborted).toBe(true);
        expect(mockFetchImportStage.mock.calls[1]?.[1].signal.aborted).toBe(false);

        // The reader completes despite cancellation.
        old.body.resolve(undefined);
        await oldRequest;
        expect(snackbar.showError).not.toHaveBeenCalled();
        expect(mockLogger.error).not.toHaveBeenCalled();
        expect(old.response.read).toHaveBeenCalledTimes(1);

        // This only publishes if the older finally did not remove the newer handle.
        newerHeaders.resolve(successfulPreviewResponse(88));
        await newRequest;
        expect(bindings.importTransactions.value).toEqual([expect.objectContaining({ _previewId: 88 })]);
    });

    test('preview race: changing session alone suppresses an old error but not a current 503', async () => {
        const { bindings, snackbar } = createCoordinatedPreview();
        const old = suspendedPreviewServiceError();
        mockFetchImportStage.mockResolvedValueOnce(old.response);
        const oldRequest = bindings.onCheckDataPageRequested(2, 10);
        await old.reading.promise;
        bindings.serverSessionId.value = 'different-preview-session';
        expect(mockFetchImportStage).toHaveBeenCalledTimes(1); // No replacement handle was started.
        expect(mockFetchImportStage.mock.calls[0]?.[1].signal.aborted).toBe(false);

        old.body.resolve(undefined);
        await oldRequest;
        expect(snackbar.showError).not.toHaveBeenCalled();
        expect(mockLogger.error).not.toHaveBeenCalled();
        expect(bindings.serverSessionId.value).toBe('different-preview-session');

        const current = createResponse({
            ok: false,
            status: 503,
            contentType: 'application/json',
            text: JSON.stringify({ error: '当前会话预览暂不可用', code: 'synthetic_preview_unavailable' })
        });
        mockFetchImportStage.mockResolvedValueOnce(current);
        await bindings.onCheckDataPageRequested(3, 10);
        expect(mockFetchImportStage.mock.calls[1]?.[0]).toContain('/preview/different-preview-session');
        expect(snackbar.showError).toHaveBeenCalledTimes(1);
        expect(snackbar.showError).toHaveBeenCalledWith('导入失败: Error: 获取预览分页失败: 当前会话预览暂不可用');
        expect(mockLogger.error).toHaveBeenCalledTimes(1);
        expect(current.read).toHaveBeenCalledTimes(1);
    });

    test.each(['transport', 'read'] as const)('preview race: an obsolete %s non-abort rejection cannot report', async boundary => {
        const { bindings, snackbar } = createCoordinatedPreview();
        const rejected = deferredPreviewResult<never>();
        const decoding = deferredPreviewResult<void>();
        if (boundary === 'read') {
            const response = createResponse();
            jest.mocked(readDesktopImportPreviewPage).mockImplementationOnce(() => {
                decoding.resolve(undefined);
                return rejected.promise;
            });
            mockFetchImportStage.mockResolvedValueOnce(response);
        } else {
            mockFetchImportStage.mockReturnValueOnce(rejected.promise);
        }
        const oldRequest = bindings.onCheckDataPageRequested(2, 10);
        if (boundary === 'read') await decoding.promise;
        expect(mockFetchImportStage).toHaveBeenCalledTimes(1);

        mockFetchImportStage.mockResolvedValueOnce(successfulPreviewResponse(89));
        const newRequest = bindings.onCheckDataPageRequested(3, 10);
        rejected.reject(new Error(`旧分页 ${boundary} 出错`));
        await oldRequest;
        await newRequest;
        expect(snackbar.showError).not.toHaveBeenCalled();
        expect(mockLogger.error).not.toHaveBeenCalled();
        expect(bindings.importTransactions.value).toEqual([expect.objectContaining({ _previewId: 89 })]);
    });

    test('reclassifies visible previews by replacement and refreshes server-paged previews', async () => {
        const bindings = createBindings();
        const checkTab = {
            getCurrentPreviewPage: jest.fn(() => 2),
            getCurrentPreviewPageSize: jest.fn(() => 25),
            getCurrentServerPagedRequestOptions: jest.fn(() => ({ sortBy: 'date', sortDirection: 'desc' }))
        };
        setTemplateRef('importTransactionCheckDataTab', checkTab);

        bindings.onReclassified([]);
        bindings.importTransactions.value = [
            mockBuildTransaction({ id: 1 }, 0),
            mockBuildTransaction({ id: 2 }, 1)
        ];
        bindings.onReclassified([{ id: 3 }], [1]);
        expect(bindings.importTransactions.value.map((item: any) => item._previewId)).toEqual([2, 3]);
        bindings.onReclassified([{ id: 4 }]);
        expect(bindings.importTransactions.value.map((item: any) => item._previewId)).toEqual([4]);

        bindings.serverSessionId.value = 'session-reclassify';
        bindings.serverPagedPreviewMode.value = true;
        mockFetchImportStage.mockResolvedValueOnce(createResponse({
            result: { success: true, data: { preview: [{ id: 5 }], total: 1 } }
        }));
        bindings.onReclassified([{ id: 99 }]);
        // 权威分页刷新完成前保持预览锁定，避免本地编辑与刷新替换竞争。
        expect(bindings.reclassifyRefreshPending.value).toBe(true);
        await flushAsync();
        expect(checkTab.getCurrentPreviewPage).toHaveBeenCalled();
        expect(bindings.importTransactions.value).toEqual([expect.objectContaining({ _previewId: 5 })]);
        expect(bindings.reclassifyRefreshPending.value).toBe(false);
    });

    test('rejects confirmation without an upload session', async () => {
        const bindings = createBindings();
        const snackbar = createSnackbar();
        const confirmDialog = { open: jest.fn<(...args: any[]) => Promise<boolean>>(async () => true) };
        setTemplateRef('snackbar', snackbar);
        setTemplateRef('confirmDialog', confirmDialog);
        setTemplateRef('importTransactionCheckDataTab', { isEditing: false });
        bindings.currentStep.value = 'checkData';
        expect(bindings.serverSessionId.value).toBe('');
        bindings.importTransactions.value = [];

        await bindings.submit();
        expect(snackbar.showError).toHaveBeenCalledWith('Import session is missing. Please select the file again.');
        expect(bindings.importTransactions.value).toEqual([]);
        snackbar.showError.mockClear();

        const selected = mockBuildTransaction({ id: 2, valid: true, selected: true }, 0);
        const ignored = mockBuildTransaction({ id: 3, valid: true, selected: false }, 1);
        bindings.importTransactions.value = [selected, ignored];
        const drafts = bindings.importTransactions.value;
        await bindings.submit();

        expect(snackbar.showError).toHaveBeenCalledWith('Import session is missing. Please select the file again.');
        expect(confirmDialog.open).not.toHaveBeenCalled();
        expect(mockServices.prepareImportConfirmPlan).not.toHaveBeenCalled();
        expect(mockServices.confirmImportPreview).not.toHaveBeenCalled();
        expect(globalThis.fetch).not.toHaveBeenCalled();
        expect(bindings.currentStep.value).toBe('checkData');
        expect(bindings.importedCount.value).toBeNull();
        expect(bindings.submitting.value).toBe(false);
        expect(bindings.serverSessionId.value).toBe('');
        expect(bindings.importTransactions.value).toBe(drafts);
        expect(bindings.importTransactions.value).toEqual([selected, ignored]);
        expect(mockAccountStore.updateAccountListInvalidState).not.toHaveBeenCalled();
        expect(mockTransactionStore.updateTransactionListInvalidState).not.toHaveBeenCalled();
        expect(mockOverviewStore.updateTransactionOverviewInvalidState).not.toHaveBeenCalled();
        expect(mockBudgetStore.invalidateBudgetList).not.toHaveBeenCalled();
        expect(mockStatisticsStore.updateTransactionStatisticsInvalidState).not.toHaveBeenCalled();
    });

    test('blocks new confirmation while selection interaction is busy', async () => {
        const bindings = createBindings();
        const dialog = { open: jest.fn<(...args: any[]) => Promise<boolean>>(async () => false) };
        const checkTab = {
            isEditing: false,
            selectionInteractionBusy: true,
            getSelectedPreviewUpdates: jest.fn(() => [])
        };
        setTemplateRef('confirmDialog', dialog);
        setTemplateRef('importTransactionCheckDataTab', checkTab);
        bindings.serverSessionId.value = 'session-selection-busy';
        bindings.serverPagedPreviewMode.value = true;
        mockServices.prepareImportConfirmPlan.mockResolvedValueOnce({
            data: { result: { session_version: 1, plan_token: 'a'.repeat(64), selected_count: 1, history_operations: [] } }
        });

        await bindings.submit();

        expect(checkTab.getSelectedPreviewUpdates).not.toHaveBeenCalled();
        expect(mockServices.getImportSession).not.toHaveBeenCalled();
        expect(mockServices.prepareImportConfirmPlan).not.toHaveBeenCalled();
        expect(mockServices.confirmImportPreview).not.toHaveBeenCalled();
        expect(dialog.open).not.toHaveBeenCalled();
        expect(bindings.submitting.value).toBe(false);

        checkTab.selectionInteractionBusy = false;
        await bindings.submit();

        expect(mockServices.prepareImportConfirmPlan).toHaveBeenCalledTimes(1);
        expect(dialog.open).toHaveBeenCalledTimes(1);
        expect(mockServices.confirmImportPreview).not.toHaveBeenCalled();
    });

    test('reviews the whole server selection and retries the exact submitted command', async () => {
        const bindings = createBindings();
        const snackbar = createSnackbar();
        const dialog = { open: jest.fn<(...args: any[]) => Promise<boolean>>() };
        const updates = [{ id: 4, selected: false, expected_row_version: 6 }];
        setTemplateRef('snackbar', snackbar);
        setTemplateRef('confirmDialog', dialog);
        setTemplateRef('importTransactionCheckDataTab', { isEditing: false, getSelectedPreviewUpdates: () => updates });
        bindings.serverSessionId.value = 'session-confirm';
        bindings.serverPagedPreviewMode.value = true;
        const operation = { preview_id: 201, history_bill_id: 9, history_bill_version: 4,
            planned_operation: 'update_history', operation_id: 'tail-rewrite', acknowledgement_token: 'proof' };
        const plan = { session_version: 13, plan_token: 'a'.repeat(64), selected_count: 201, history_operations: [operation] };
        mockServices.prepareImportConfirmPlan.mockResolvedValue({ data: { result: plan } });
        dialog.open.mockResolvedValueOnce(false);
        await bindings.submit();
        expect(mockServices.confirmImportPreview).not.toHaveBeenCalled();
        expect(dialog.open).toHaveBeenCalledWith('format.misc.confirmImportTransactions', expect.objectContaining({
            warning: 'History Rewrite', details: ['update_history #9 v4']
        }));
        dialog.open.mockResolvedValue(true);
        mockServices.confirmImportPreview.mockRejectedValueOnce(new Error('dropped response'));
        await bindings.submit();
        const command = mockServices.confirmImportPreview.mock.calls[0]![0];
        expect(command).toMatchObject({
            confirmPlanToken: plan.plan_token, expectedSessionVersion: 13, preserveUnpatchedSelection: true,
            previewUpdates: updates, historyRewriteAcknowledgement: { operations: [operation] }
        });
        expect(snackbar.showError).toHaveBeenCalledWith('Import result unknown. Retry the same confirmation.');
        await bindings.close(false);
        expect(bindings.serverSessionId.value).toBe('session-confirm');
        expect(mockServices.deleteImportSession).not.toHaveBeenCalled();
        expect(globalThis.fetch).not.toHaveBeenCalled();
        updates[0]!.selected = true;
        setTemplateRef('importTransactionCheckDataTab', { isEditing: false, selectionInteractionBusy: true, getSelectedPreviewUpdates: () => updates });
        mockServices.confirmImportPreview.mockResolvedValueOnce({ data: { result: { imported_count: 201 } } });
        await bindings.submit();
        expect(mockServices.confirmImportPreview.mock.calls[1]![0]).toBe(command);
        expect(command.previewUpdates[0].selected).toBe(false);
        expect(mockServices.prepareImportConfirmPlan).toHaveBeenCalledTimes(2);
        expect(mockServices.getImportSession).not.toHaveBeenCalled();
        expect(bindings.currentStep.value).toBe('finalResult');
        expect(bindings.serverSessionId.value).toBe('');
        expect(mockAccountStore.updateAccountListInvalidState).toHaveBeenCalledWith(true);
        expect(mockTransactionStore.updateTransactionListInvalidState).toHaveBeenCalledWith(true);
        expect(mockOverviewStore.updateTransactionOverviewInvalidState).toHaveBeenCalledWith(true);
        expect(mockBudgetStore.invalidateBudgetList).toHaveBeenCalledTimes(1);
        expect(mockStatisticsStore.updateTransactionStatisticsInvalidState).toHaveBeenCalledWith(true);
    });

    test('confirms a visible v2 preview with category validation and cents-based preview updates', async () => {
        const bindings = createBindings();
        const snackbar = createSnackbar();
        const confirmDialog = { open: jest.fn<(...args: any[]) => Promise<boolean>>(async () => true) };
        setTemplateRef('snackbar', snackbar);
        setTemplateRef('confirmDialog', confirmDialog);
        setTemplateRef('importTransactionCheckDataTab', {
            isEditing: false,
            getSelectedVisibleHistoryRewriteOperationCount: () => 0
        });
        const matchingCategory = mockBuildTransaction({ id: 71, selected: true, type: 3 }, 0);
        matchingCategory.categoryId = 'food';
        (matchingCategory as any)._shouldClearTransferDecision = true;
        const mismatchedCategory = mockBuildTransaction({ id: 72, selected: true, type: 3 }, 1);
        mismatchedCategory.categoryId = 'transfer';
        bindings.importTransactions.value = [matchingCategory, mismatchedCategory];
        bindings.serverSessionId.value = 'session-visible-confirm';
        bindings.serverPagedPreviewMode.value = false;
        mockGetCurrentToken.mockReturnValue('');
        mockServices.prepareImportConfirmPlan.mockResolvedValueOnce({
            data: { result: { session_version: 17, plan_token: 'f'.repeat(64), selected_count: 2, history_operations: [] } }
        });
        mockServices.confirmImportPreview.mockResolvedValueOnce({ data: { result: {} } });

        await bindings.submit();
        await flushAsync();
        const confirmCall = mockServices.confirmImportPreview.mock.calls.at(-1)?.[0];
        expect(confirmCall.preserveUnpatchedSelection).toBe(false);
        expect(confirmCall.expectedSessionVersion).toBe(17);
        expect(confirmCall.previewUpdates).toEqual([
            expect.objectContaining({ id: 71, amount_cents: -1234, category_path: mockCategoryStore.allTransactionCategoriesMap.food }),
            expect.objectContaining({ id: 72, amount_cents: -1234, category_path: null })
        ]);
        expect(confirmCall.previewUpdates[0].clear_transfer_decision).toBe(true);
        expect(bindings.importedCount.value).toBe(2);
    });

    test('blocks desktop confirmation when the current session version is invalid', async () => {
        const bindings = createBindings();
        const snackbar = createSnackbar();
        const confirmDialog = { open: jest.fn<(...args: any[]) => Promise<boolean>>(async () => true) };
        setTemplateRef('snackbar', snackbar);
        setTemplateRef('confirmDialog', confirmDialog);
        setTemplateRef('importTransactionCheckDataTab', {
            isEditing: false,
            getSelectedVisibleHistoryRewriteOperationCount: () => 0
        });
        bindings.importTransactions.value = [mockBuildTransaction({ id: 73, selected: true, type: 3 }, 0)];
        bindings.serverSessionId.value = 'session-invalid-version';
        bindings.serverPagedPreviewMode.value = false;
        mockServices.prepareImportConfirmPlan.mockResolvedValueOnce({
            data: { result: { session_version: 0, plan_token: 'f'.repeat(64), selected_count: 1, history_operations: [] } }
        });

        await bindings.submit();
        await flushAsync();

        expect(mockServices.confirmImportPreview).not.toHaveBeenCalled();
        expect(snackbar.showError).toHaveBeenCalledWith(expect.stringContaining('Invalid import confirmation plan'));
        expect(bindings.submitting.value).toBe(false);
    });

    test('keeps the desktop preview open when confirmation detects a session version conflict', async () => {
        const bindings = createBindings();
        const snackbar = createSnackbar();
        const confirmDialog = { open: jest.fn<(...args: any[]) => Promise<boolean>>(async () => true) };
        const conflictError = { response: { status: 409 } };
        setTemplateRef('snackbar', snackbar);
        setTemplateRef('confirmDialog', confirmDialog);
        setTemplateRef('importTransactionCheckDataTab', {
            isEditing: false,
            getSelectedVisibleHistoryRewriteOperationCount: () => 0
        });
        bindings.importTransactions.value = [mockBuildTransaction({ id: 74, selected: true, type: 3 }, 0)];
        bindings.serverSessionId.value = 'session-conflict';
        bindings.serverPagedPreviewMode.value = false;
        mockServices.prepareImportConfirmPlan.mockResolvedValueOnce({
            data: { result: { session_version: 18, plan_token: 'f'.repeat(64), selected_count: 1, history_operations: [] } }
        });
        mockServices.confirmImportPreview.mockRejectedValueOnce(conflictError);
        mockServices.getImportSessionVersionConflict.mockReturnValueOnce({
            expected_session_version: 18,
            actual_session_version: 19,
            session: { session_id: 'session-conflict', session_version: 19 }
        });

        await bindings.submit();
        await flushAsync();

        expect(mockServices.confirmImportPreview).toHaveBeenCalledTimes(1);
        expect(snackbar.showError).toHaveBeenCalledWith('导入会话已变化，请刷新预览后重试');
        expect(bindings.currentStep.value).not.toBe('finalResult');
        expect(bindings.serverSessionId.value).toBe('session-conflict');
        expect(bindings.submitting.value).toBe(false);
    });

    test('covers optional API fields and fallback values without changing the import contract', async () => {
        const bindings = createBindings();
        const snackbar = createSnackbar();
        const confirmDialog = { open: jest.fn<(...args: any[]) => Promise<boolean>>(async () => true) };
        const mapping = {
            columnMapping: { amount: 0 },
            includeHeader: false,
            timeFormat: '',
            timezoneFormat: '',
            amountDecimalSeparator: '.',
            amountDigitGroupingSymbol: ''
        };
        const defineTab = {
            applyFieldMappings: jest.fn(),
            generateResult: jest.fn<(...args: any[]) => any>(() => mapping),
            reset: jest.fn()
        };
        setTemplateRef('snackbar', snackbar);
        setTemplateRef('confirmDialog', confirmDialog);
        setTemplateRef('importTransactionDefineColumnTab', defineTab);
        expect(bindings.importFile.value).toBeUndefined();

        mockServices.getImportConfigs.mockResolvedValueOnce({ data: { result: {} } });
        await bindings.loadImportConfigList();
        expect(bindings.importConfigList.value).toEqual([]);
        bindings.parsedFileDelimiter.value = '|';
        bindings.applyImportConfig(createConfig({ delimiter: '' }));
        expect(bindings.parsedFileDelimiter.value).toBe('|');

        const minimalConfig = createConfig({
            id: 88,
            name: '',
            fileFormat: '',
            encoding: '',
            delimiter: undefined,
            hasHeader: undefined,
            customRules: undefined,
            sampleHeaders: undefined,
            description: '',
            descriptionSummary: '',
            defaultRecommendation: false
        });
        bindings.openEditImportConfigDialog(minimalConfig);
        expect(bindings.editImportConfigName.value).toBe('');
        bindings.editImportConfigName.value = 'Minimal';
        bindings.editingImportConfig.value = minimalConfig;
        bindings.matchedImportConfig.value = createConfig({ id: 99 });
        bindings.importFiles.value = [new File(['a'], 'fallback.csv')];
        mockServices.saveImportConfig.mockResolvedValueOnce({ data: { success: true } });
        mockServices.getImportConfigs.mockResolvedValueOnce({ data: { result: [] } });
        await bindings.saveEditedImportConfig();
        expect(mockServices.saveImportConfig).toHaveBeenLastCalledWith(expect.objectContaining({
            fileFormat: 'csv',
            encoding: 'utf-8',
            hasHeader: true,
            customRules: {},
            sampleHeaders: []
        }));
        expect(bindings.matchedImportConfig.value.id).toBe(99);

        bindings.removeImportConfig(minimalConfig);
        await flushAsync();
        expect(bindings.matchedImportConfig.value.id).toBe(99);

        bindings.parsedFileData.value = [['amount']];
        bindings.importFiles.value = [];
        bindings.matchedImportConfig.value = null;
        mockServices.getImportConfigs.mockResolvedValueOnce({ data: { result: [createConfig({ isDefault: true })] } });
        bindings.openSaveImportConfigDialog();
        await flushAsync();
        expect(bindings.saveImportConfigName.value).toBe('import 模板');
        expect(bindings.saveImportConfigRecommended.value).toBe(false);

        bindings.parsedFileData.value = [undefined] as any;
        bindings.saveImportConfigName.value = 'Fallback';
        mockServices.saveImportConfig.mockResolvedValueOnce({ data: { success: true, result: {} } });
        mockServices.getImportConfigs.mockResolvedValueOnce({ data: { result: [] } });
        await bindings.saveCurrentImportConfig();
        expect(bindings.matchedImportConfig.value).toMatchObject({ id: 0, sampleHeaders: [] });

        bindings.serverSessionId.value = 'session-preview-fallback';
        bindings.unmatchedFilesQueue.value = [{ originalName: 'missing.csv', tempPath: 'missing.tmp' }];
        mockServices.previewImportFileFromTemp.mockResolvedValueOnce({ data: { result: {} } });
        await bindings.prepareColumnMappingForUnmatchedFile(bindings.unmatchedFilesQueue.value[0]);
        mockServices.previewImportFileFromTemp.mockResolvedValueOnce({ data: { result: { sampleData: [undefined] } } });
        await bindings.prepareColumnMappingForUnmatchedFile(bindings.unmatchedFilesQueue.value[0]);
        mockServices.previewImportFileFromTemp.mockResolvedValueOnce({
            data: { result: { sampleData: [['amount'], ['-12.34']], delimiter: ',' } }
        });
        mockServices.matchImportConfig.mockResolvedValueOnce({
            data: { success: true, result: createConfig({ delimiter: undefined }) }
        });
        await bindings.prepareColumnMappingForUnmatchedFile(bindings.unmatchedFilesQueue.value[0]);

        mockGetCurrentToken.mockReturnValue('');
        bindings.serverSessionId.value = 'session-fallback';
        mockFetchImportStage.mockResolvedValueOnce(createResponse({
            result: { success: true, data: { preview: {}, total: undefined, metadata: undefined } }
        }));
        await bindings.fetchPreviewPage(1, 10);
        expect(bindings.importTransactions.value).toEqual([]);
        mockFetchImportStage.mockResolvedValueOnce(createResponse({
            result: { success: true, data: { after_dedup: 0, preview_count: 0, preview: [], dedup_stats: undefined } }
        }));
        await bindings.executeStage2Dedup();

    });

    test('cleans only a current session, preserves failed cleanup state, and rejects cancellation', async () => {
        const bindings = createBindings();
        await bindings.cleanupServerSession();
        expect(mockServices.deleteImportSession).not.toHaveBeenCalled();

        bindings.serverSessionId.value = 'session-clean';
        bindings.previewMetadata.value = { selection_hash: 'before' };
        await bindings.cleanupServerSession();
        expect(mockServices.deleteImportSession).toHaveBeenCalledWith({ sessionId: 'session-clean' });
        expect(bindings.serverSessionId.value).toBe('');
        expect(bindings.previewMetadata.value).toBeNull();

        bindings.serverSessionId.value = 'session-clean-error';
        mockServices.deleteImportSession.mockRejectedValueOnce(new Error('cleanup unavailable'));
        await expect(bindings.cleanupServerSession()).rejects.toThrow('cleanup unavailable');
        expect(bindings.serverSessionId.value).toBe('session-clean-error');

        const cancelBindings = createBindings();
        const snackbar = createSnackbar();
        setTemplateRef('snackbar', snackbar);
        mockAccountStore.loadAllAccounts.mockResolvedValue();
        const pending = cancelBindings.open();
        await flushAsync();
        const rejected = expect(pending).rejects.toBeUndefined();
        cancelBindings.serverSessionId.value = 'session-cancel';
        mockServices.deleteImportSession.mockRejectedValueOnce(new Error('temporary cleanup failure'));
        await cancelBindings.close(false);
        expect(cancelBindings.showState.value).toBe(true);
        expect(cancelBindings.serverSessionId.value).toBe('session-cancel');
        expect(snackbar.showError).toHaveBeenCalledWith('temporary cleanup failure');

        await cancelBindings.close(false);
        await rejected;
        await flushAsync();
        expect(cancelBindings.showState.value).toBe(false);
    });

    test('shows specific desktop 409 conflict hints and reloads current server-paged preview page', async () => {
        const cases = [
            {
                error: { response: { status: 409, data: { code: 'IMPORT_CONFIRM_REVIEW_CONFLICT', data: { reason: 'history_changed' } } } },
                expected: '匹配的历史账单已变化，预览已刷新，请重新核对后确认'
            },
            {
                error: { response: { status: 409, data: { code: 'IMPORT_CONFIRM_REVIEW_CONFLICT', data: { reason: 'preview_changed' } } } },
                expected: '导入预览已变化，预览已刷新，请重新核对后确认'
            },
            {
                error: { response: { status: 409, data: { code: 'IMPORT_SESSION_VERSION_CONFLICT' } } },
                expected: '导入会话已变化，预览已刷新，请重新核对后确认'
            },
            {
                error: { response: { status: 409, data: { code: 'PREVIEW_ROW_VERSION_CONFLICT' } } },
                expected: '预览行版本已变化，预览已刷新，请重新核对后确认'
            }
        ];

        for (const item of cases) {
            const bindings = createBindings();
            const snackbar = createSnackbar();
            const confirmDialog = { open: jest.fn<(...args: any[]) => Promise<boolean>>(async () => true) };
            const checkTab = {
                isEditing: false,
                selectionInteractionBusy: false,
                getSelectedPreviewUpdates: () => [{ id: 81, expected_row_version: 2, selected: true }],
                getCurrentPreviewPage: jest.fn(() => 2),
                getCurrentPreviewPageSize: jest.fn(() => 25),
                getCurrentServerPagedRequestOptions: jest.fn(() => ({ sortBy: 'date', sortDirection: 'desc', filters: { signal: 'history' } }))
            };
            setTemplateRef('snackbar', snackbar);
            setTemplateRef('confirmDialog', confirmDialog);
            setTemplateRef('importTransactionCheckDataTab', checkTab);
            bindings.serverSessionId.value = 'session-409-reload';
            bindings.serverPagedPreviewMode.value = true;
            mockServices.prepareImportConfirmPlan.mockResolvedValueOnce({
                data: { result: { session_version: 20, plan_token: 'e'.repeat(64), selected_count: 1, history_operations: [] } }
            });
            mockServices.confirmImportPreview.mockRejectedValueOnce(item.error);
            mockFetchImportStage.mockResolvedValueOnce(createResponse({
                result: { success: true, data: { preview: [{ id: 81, row_version: 3 }], total: 50, metadata: {} } }
            }));

            await bindings.submit();
            await flushAsync();

            expect(snackbar.showError).toHaveBeenCalledWith(item.expected);
            expect(checkTab.getCurrentPreviewPage).toHaveBeenCalled();
            expect(checkTab.getCurrentPreviewPageSize).toHaveBeenCalled();
            expect(checkTab.getCurrentServerPagedRequestOptions).toHaveBeenCalled();
            expect(mockFetchImportStage).toHaveBeenCalledWith(
                expect.stringContaining('bills/import/v2/preview/'),
                expect.objectContaining({ params: expect.any(URLSearchParams) }),
                '预览分页加载'
            );
            expect(mockFetchImportStage.mock.calls.at(-1)?.[1].params.get('page')).toBe('2');
            expect(bindings.pendingConfirmation.value).toBeNull();
        }
    });
});
