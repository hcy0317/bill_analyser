import { describe, expect, jest, test, beforeEach } from '@jest/globals';
import { createPinia, setActivePinia } from 'pinia';
const mockPage = jest.fn<(...args: any[]) => Promise<any>>();
const mockTransfer = jest.fn<(...args: any[]) => Promise<any>>();
const mockLearning = jest.fn<(...args: any[]) => Promise<any>>();
const mockLlm = jest.fn<(...args: any[]) => Promise<any>>();
const mockLlmRecommend = jest.fn<(...args: any[]) => Promise<any>>();
const mockReclassify = jest.fn<(...args: any[]) => Promise<any>>();
const mockPreparePlan = jest.fn<(...args: any[]) => Promise<any>>();
const mockConfirm = jest.fn<(...args: any[]) => Promise<any>>();
const mockSelectionAction = jest.fn<(...args: any[]) => Promise<any>>();
const mockRowConflict = jest.fn<(error: unknown) => any>(() => null);
const mockToast = jest.fn();
const mockTt = jest.fn((key: string, _params?: unknown) => key);
const mockShowConfirm = jest.fn<(...args: any[]) => void>();
const mockAccountsStore = { updateAccountListInvalidState: jest.fn() };
const mockTransactionsStore = { updateTransactionListInvalidState: jest.fn() };
const mockOverviewStore = { updateTransactionOverviewInvalidState: jest.fn() };
const mockStatisticsStore = { updateTransactionStatisticsInvalidState: jest.fn() };
jest.mock('vue', () => ({ ...jest.requireActual<any>('vue'), onMounted: jest.fn(), onBeforeUnmount: jest.fn() }));
jest.mock('@/stores/account.ts', () => ({ useAccountsStore: () => mockAccountsStore }));
jest.mock('@/stores/transaction.ts', () => ({ useTransactionsStore: () => mockTransactionsStore }));
jest.mock('@/stores/overview.ts', () => ({ useOverviewStore: () => mockOverviewStore }));
jest.mock('@/stores/statistics.ts', () => ({ useStatisticsStore: () => mockStatisticsStore }));
jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: {
    getImportPreviewPage: mockPage, reviewImportTransferDecision: mockTransfer,
    acceptMatchingCandidate: mockLearning, llmPreviewRecommendAccept: mockLlm,
    llmPreviewRecommend: mockLlmRecommend,
    reclassifyImportPreview: mockReclassify,
    prepareImportConfirmPlan: mockPreparePlan,
    confirmImportPreview: mockConfirm,
    applyImportPreviewSelectionAction: mockSelectionAction,
    getImportPreviewRowVersionConflict: (error: unknown) => mockRowConflict(error)
} }));
jest.mock('@/locales/helpers.ts', () => ({ useI18n: () => ({ tt: mockTt, formatAmountToLocalizedNumeralsWithCurrency: String }) }));
jest.mock('@/lib/ui/mobile.ts', () => ({ hideLoading: jest.fn(), showLoading: jest.fn(), useI18nUIComponents: () => ({ showToast: mockToast, showAlert: jest.fn(), showConfirm: mockShowConfirm, routeBackOnError: jest.fn() }) }));
import ImportPreviewPage from '@/views/mobile/transactions/ImportPreviewPage.vue';

function vm(back = jest.fn()) {
    return (ImportPreviewPage as any).setup({ f7route: { query: { sessionId: 't05' } }, f7router: { back } }, { expose: jest.fn() });
}
function record(version = 1) {
    return { id: 1, row_version: version, preview_selected: true, preview_description: `v${version}` };
}
function page(rows: unknown[]) { return { data: { result: { preview: rows, total: rows.length, page: 1, page_size: 200 } } }; }
function deferred() { let resolve!: (v: any) => void; const promise = new Promise(resolveValue => { resolve = resolveValue; }); return { promise, resolve }; }
beforeEach(() => {
    setActivePinia(undefined);
    [mockPage, mockTransfer, mockLearning, mockLlm, mockLlmRecommend, mockToast, mockReclassify, mockPreparePlan, mockConfirm, mockSelectionAction, mockShowConfirm].forEach(mock => mock.mockReset());
    [mockAccountsStore.updateAccountListInvalidState, mockTransactionsStore.updateTransactionListInvalidState, mockOverviewStore.updateTransactionOverviewInvalidState, mockStatisticsStore.updateTransactionStatisticsInvalidState].forEach(mock => mock.mockReset());
    mockRowConflict.mockReset().mockReturnValue(null);
    mockTt.mockClear();
    mockPage.mockResolvedValue(page([]));
    mockShowConfirm.mockImplementation((_msg: unknown, onOk: () => void) => onOk());
    mockPreparePlan.mockResolvedValue({ data: { result: { session_version: 5, plan_token: 'a'.repeat(64), selected_count: 400, history_operations: [] } } });
    mockConfirm.mockResolvedValue({ data: { result: { imported_count: 400 } } });
});

describe('T05 mobile import continuity', () => {
    test.each([false, true])('production template wires pagination, filters and editor sheet events (editing=%s)', async editing => {
        const { createSSRApp, h } = jest.requireActual<any>('vue');
        const { renderToString } = jest.requireActual<any>('vue/server-renderer');
        const captured: Array<{ name: string; attrs: any; text: string }> = [];
        let b: any;
        const stub = (name: string) => ({ inheritAttrs: false, setup(_: unknown, { attrs, slots }: any) {
            return () => { const children = slots.default?.() || []; captured.push({ name, attrs, text: children.map((child: any) => typeof child.children === 'string' ? child.children : '').join('') });
                return h('div', [...children, ...(slots.footer?.() || [])]); };
        } });
        const Runtime = { ...ImportPreviewPage, setup(props: any, context: any) {
            b = (ImportPreviewPage as any).setup(props, context);
            b.rows.value = b.previewPages.normalizeRows([record()]); b.total.value = 401; b.currentPage.value = 2;
            b.detailRow.value = b.rows.value[0]; if (editing) b.editingRow.value = b.rows.value[0];
            return { ...b, ImportPreviewEditor: stub('editor') };
        } };
        const app = createSSRApp(Runtime, { f7route: { query: { sessionId: 't05' } }, f7router: { back: jest.fn() } });
        for (const name of ['f7-page', 'f7-navbar', 'f7-nav-left', 'f7-nav-right', 'f7-nav-title', 'f7-list', 'f7-list-item', 'f7-block', 'f7-button', 'f7-link', 'f7-toolbar', 'f7-sheet', 'f7-page-content', 'f7-block-title']) app.component(name, stub(name));
        app.config.warnHandler = () => undefined; await renderToString(app);
        const link = (text: string) => captured.find(item => item.name === 'f7-link' && item.text === text)!;
        captured.find(item => item.attrs['data-testid'] === 'mobile.import.preview.filter')!.attrs.onClick();
        expect(b.showFilterSheet.value).toBe(true);
        captured.find(item => item.attrs.class === 'import-preview-filter-sheet')!.attrs['onSheet:closed']();
        expect(b.showFilterSheet.value).toBe(false);
        await link('Previous').attrs.onClick(); expect(mockPage).toHaveBeenLastCalledWith({ sessionId: 't05', page: 1, pageSize: 200 });
        b.total.value = 401; await link('Next').attrs.onClick(); expect(mockPage).toHaveBeenLastCalledWith({ sessionId: 't05', page: 2, pageSize: 200 });
        captured.find(item => item.attrs.radio !== undefined && item.attrs.title === 'LLM Suggestion')!.attrs.onChange();
        expect(b.signalFilter.value).toBe('llm');
        if (editing) {
            const attrs = captured.find(item => item.name === 'editor')!.attrs;
            attrs.onClosed(); expect(b.editingRow.value).toBeNull();
        } else {
            b.detailRow.value = { id: 1, record: record(), busy: false, signal: {}, selected: true };
            captured.find(item => item.name === 'f7-button' && item.text === 'Edit')!.attrs.onClick();
            expect(b.editingRow.value.id).toBe(1);
            mockReclassify.mockResolvedValue({ data: { result: {} } });
            await Promise.resolve(); await Promise.resolve();
            await captured.find(item => item.name === 'f7-button' && item.text === 'Reclassify')!.attrs.onClick();
        }
        link('Close').attrs.onClick(); expect(b.detailRow.value).toBeNull();
        captured.find(item => item.attrs.class === 'import-preview-detail-sheet')!.attrs['onSheet:closed']();
        expect(b.editingRow.value).toBeNull();
    });
    test('editor callbacks rebase authority, release busy, close and reload after explicit save', async () => {
        const b = vm(); mockPage.mockResolvedValue(page([record()])); await b.reload();
        b.editingRow.value = b.rows.value[0]; b.setEditingBusy(true);
        expect(b.actionsBusy.value).toBe(true);
        b.editorRebase(record(2)); expect(b.rows.value[0].record.row_version).toBe(2);
        b.editorSaved(record(3)); await Promise.resolve();
        expect(b.editingRow.value).toBeNull(); expect(b.rows.value[0].busy).toBe(false);
        expect(b.rows.value[0].record.row_version).toBe(3);
        b.setEditingBusy(false); b.editorRebase(record(4));
        expect(b.rows.value[0].record.row_version).toBe(3);
    });
    test('reclassification sends only the target row and its current version', async () => {
        const b = vm(); mockPage.mockResolvedValue(page([record()])); await b.reload();
        mockReclassify.mockResolvedValue({ data: { result: { preview: [record(2)] } } });
        await b.reclassify(b.rows.value[0]);
        expect(mockReclassify).toHaveBeenCalledWith({ sessionId: 't05', previewUpdates: [{ id: 1, expected_row_version: 1 }] });
        expect(b.rows.value[0].record.row_version).toBe(2);
    });
    test('selected history counts follow the acknowledgement evidence across pages', async () => {
        const b = vm();
        const history = {
            ...record(),
            matching: { reconciliation: {
                planned_operation: 'update_history', operation_id: 'op-1',
                history_bill_id: 7, history_bill_version: 3, acknowledgement_token: 'ack-1'
            } }
        };
        mockPage.mockResolvedValueOnce({ data: { result: { preview: [history], total: 201 } } });
        await b.reload();
        const first = b.rows.value[0];
        expect(b.selectedHistoryRewriteCount.value).toBe(1);
        mockPage.mockResolvedValueOnce({ data: { result: { preview: [{ ...record(), id: 201 }], total: 201 } } });
        await b.changePage(2);
        expect(b.selectedHistoryRewriteCount.value).toBe(1);
        first.record.matching.reconciliation.acknowledgement_token = '';
        expect(b.selectedHistoryRewriteCount.value).toBe(0);
        first.record.matching.reconciliation.acknowledgement_token = 'ack-2';
        expect(b.selectedHistoryRewriteCount.value).toBe(1);
        first.selected = false;
        expect(b.selectedHistoryRewriteCount.value).toBe(0);
        expect(b.buildPreviewUpdates()).toEqual([{ id: 1, expected_row_version: 1, selected: false }]);
    });

    test('pagination keeps visited selection and uses bounded server pages', async () => {
        const bindings = vm();
        mockPage.mockResolvedValueOnce({ data: { result: { preview: [record()], total: 201, page: 1, page_size: 200 } } });
        await bindings.reload();
        bindings.rows.value[0].selected = false;
        mockPage.mockResolvedValueOnce({ data: { result: { preview: [{ ...record(), id: 201 }], total: 201, page: 2, page_size: 200 } } });
        await bindings.changePage(2);
        expect(mockPage).toHaveBeenLastCalledWith({ sessionId: 't05', page: 2, pageSize: 200 });
        expect(bindings.selectedRows.value.map((row: any) => row.id)).toEqual([201]);
        mockPage.mockResolvedValueOnce({ data: { result: { preview: [record()], total: 201, page: 1, page_size: 200 } } });
        await bindings.changePage(1);
        expect(bindings.rows.value[0].selected).toBe(false);
        expect(bindings.selectedRows.value.map((row: any) => row.id)).toEqual([201]);
    });
    test.each(['reviewLearning', 'reviewLlm'])('%s missing token is caught and releases busy without a request', async method => {
        const bindings = vm();
        const row = { id: 1, record: { id: 1 }, signal: {}, selected: true, busy: false };
        await expect(bindings[method](row, 'accept')).resolves.toBeUndefined();
        expect(row.busy).toBe(false);
        expect(mockLearning).not.toHaveBeenCalled();
        expect(mockLlm).not.toHaveBeenCalled();
        expect(mockToast).toHaveBeenCalled();
    });
    test('late refresh cannot resurrect an older snapshot', async () => {
        const bindings = vm(); const old = deferred(); const fresh = deferred();
        mockPage.mockReturnValueOnce(old.promise).mockReturnValueOnce(fresh.promise);
        const first = bindings.reload(); const second = bindings.reload();
        fresh.resolve(page([record(2)])); await second;
        old.resolve(page([record(1)])); await first;
        expect(bindings.rows.value[0].record.row_version).toBe(2);
    });
    test('refresh rebinds details and preserves unrelated local selection', async () => {
        const bindings = vm(); mockPage.mockResolvedValueOnce(page([record(1)])); await bindings.reload();
        const row = bindings.rows.value[0]; bindings.openRowSheet(row); row.selected = false;
        mockPage.mockResolvedValueOnce(page([record(2)])); await bindings.reload();
        expect(bindings.detailRow.value.record.row_version).toBe(2);
        expect(bindings.detailRow.value).toBe(bindings.rows.value[0]);
        expect(bindings.rows.value[0].selected).toBe(false);
    });
    test('a duplicate in-flight action is not sent twice', async () => {
        const bindings = vm(); const response = deferred();
        const row = { id: 1, record: record(), signal: {}, selected: true, busy: false };
        mockTransfer.mockReturnValue(response.promise);
        const first = bindings.reviewTransfer(row, 'accept');
        const second = bindings.reviewTransfer(row, 'accept');
        expect(mockTransfer).toHaveBeenCalledTimes(1);
        response.resolve({ data: { result: { previewItem: record(2) } } });
        await Promise.all([first, second]);
        expect(row.busy).toBe(false);
    });
    test('preserves unvisited pages on 401-row confirm, submits only dirty updates, and invalidates 4 stores before routing back', async () => {
        setActivePinia(createPinia());
        const callOrder: string[] = [];
        const back = jest.fn(() => { callOrder.push('back'); });
        mockAccountsStore.updateAccountListInvalidState.mockImplementation(() => { callOrder.push('accounts'); });
        const b = vm(back);
        mockPage.mockResolvedValueOnce({
            data: {
                result: {
                    preview: [record(1), { ...record(2), id: 2 }],
                    total: 401,
                    page: 1,
                    page_size: 200,
                    metadata: { selection_hash: 'hash-401', counts: { selected_total: 401 } }
                }
            }
        });
        await b.reload();
        expect(b.effectiveSelectedCount.value).toBe(401);

        b.toggleRowSelection(b.rows.value[0], { target: { checked: false } } as unknown as Event);
        b.toggleRowSelection(b.rows.value[1], { target: { checked: false } } as unknown as Event);
        expect(b.selectedRows.value).toHaveLength(0);
        expect(b.effectiveSelectedCount.value).toBe(399);
        expect(b.buildPreviewUpdates()).toEqual([
            { id: 1, expected_row_version: 1, selected: false },
            { id: 2, expected_row_version: 2, selected: false }
        ]);

        await b.confirmSelected();
        expect(mockPreparePlan).toHaveBeenCalledWith({
            sessionId: 't05',
            previewUpdates: [
                { id: 1, expected_row_version: 1, selected: false },
                { id: 2, expected_row_version: 2, selected: false }
            ],
            preserveUnpatchedSelection: true
        });
        expect(mockPreparePlan.mock.calls[0]![0]).not.toHaveProperty('selectedIds');
        expect(mockConfirm).toHaveBeenCalledWith(expect.objectContaining({
            sessionId: 't05',
            preserveUnpatchedSelection: true,
            expectedSessionVersion: 5
        }));
        expect(mockAccountsStore.updateAccountListInvalidState).toHaveBeenCalledWith(true);
        expect(mockTransactionsStore.updateTransactionListInvalidState).toHaveBeenCalledWith(true);
        expect(mockOverviewStore.updateTransactionOverviewInvalidState).toHaveBeenCalledWith(true);
        expect(mockStatisticsStore.updateTransactionStatisticsInvalidState).toHaveBeenCalledWith(true);
        expect(callOrder).toEqual(['accounts', 'back']);
    });
    test('flushes multi-page selectAll/selectNone through selection action API, guards concurrency, and handles errors', async () => {
        const b = vm();
        mockPage.mockResolvedValueOnce({
            data: {
                result: {
                    preview: [record(1)],
                    total: 401,
                    page: 1,
                    page_size: 200,
                    metadata: { selection_hash: 'hash-multi', counts: { selected_total: 401 } }
                }
            }
        });
        await b.reload();
        b.rows.value[0].selected = false;
        mockPage.mockResolvedValueOnce({
            data: {
                result: {
                    preview: [record(1)],
                    total: 401,
                    page: 1,
                    page_size: 200,
                    metadata: { selection_hash: 'hash-multi', counts: { selected_total: 401 } }
                }
            }
        });
        b.signalFilter.value = 'llm';
        await Promise.resolve();
        await Promise.resolve();
        const inflight = deferred();
        mockSelectionAction.mockReturnValueOnce(inflight.promise);
        mockPage.mockResolvedValueOnce({
            data: {
                result: {
                    preview: [{ ...record(2), preview_selected: false }],
                    total: 401,
                    page: 1,
                    page_size: 200,
                    metadata: { selection_hash: 'hash-after', counts: { selected_total: 0 } }
                }
            }
        });
        const first = b.selectNoneVisible();
        const concurrent = b.selectAllVisible();
        expect(mockSelectionAction).toHaveBeenCalledTimes(1);
        expect(mockSelectionAction).toHaveBeenCalledWith({
            sessionId: 't05',
            selectionAction: 'select_none',
            filters: { signal: 'llm' },
            expectedSelectionHash: 'hash-multi',
            previewUpdates: [{ id: 1, expected_row_version: 1, selected: false }]
        });
        inflight.resolve({ data: { result: {} } });
        await Promise.all([first, concurrent]);
        expect(b.effectiveSelectedCount.value).toBe(0);
        expect(b.selecting.value).toBe(false);

        mockPage.mockResolvedValueOnce({
            data: {
                result: {
                    preview: [{ ...record(2), preview_selected: false }],
                    total: 401,
                    page: 1,
                    page_size: 200,
                    metadata: { selection_hash: 'hash-after', counts: { selected_total: 0 } }
                }
            }
        });
        b.signalFilter.value = null;
        await Promise.resolve();
        await Promise.resolve();
        mockSelectionAction.mockRejectedValueOnce(new Error('selection failed'));
        await b.selectAllVisible();
        expect(mockToast).toHaveBeenLastCalledWith('selection failed');
        expect(b.selecting.value).toBe(false);

        mockSelectionAction.mockRejectedValueOnce({ code: 'ERR' });
        await b.selectNoneVisible();
        expect(mockToast).toHaveBeenLastCalledWith('Failed to update selection');
    });
    test('locks all mutations and navigation while pendingConfirmation retry is active while keeping retry clickable', async () => {
        const b = vm();
        mockPage.mockResolvedValueOnce({
            data: {
                result: {
                    preview: [record(1)],
                    total: 401,
                    page: 1,
                    page_size: 200,
                    metadata: { selection_hash: 'hash-lock', counts: { selected_total: 401 } }
                }
            }
        });
        await b.reload();
        b.showFilterSheet.value = true;
        b.detailRow.value = b.rows.value[0];
        b.editingRow.value = b.rows.value[0];
        mockConfirm.mockRejectedValueOnce(new Error('network timeout'));

        await b.confirmSelected();
        expect(b.pendingConfirmation.value).not.toBeNull();
        expect(b.confirmRetryLocked.value).toBe(true);
        expect(b.interactionsLocked.value).toBe(true);
        expect(b.showFilterSheet.value).toBe(false);
        expect(b.detailRow.value).toBeNull();
        expect(b.editingRow.value).toBeNull();
        expect(mockToast).toHaveBeenLastCalledWith('Import result unknown. Retry the same confirmation.');

        const pageCallsBefore = mockPage.mock.calls.length;
        b.toggleRowSelection(b.rows.value[0], { target: { checked: false } } as unknown as Event);
        expect(b.rows.value[0].selected).toBe(true);
        await b.selectAllVisible();
        await b.selectNoneVisible();
        expect(mockSelectionAction).not.toHaveBeenCalled();
        b.openFilterSheet();
        expect(b.showFilterSheet.value).toBe(false);
        b.selectSignalFilter('llm');
        expect(b.signalFilter.value).toBeNull();
        await b.changePage(2);
        const ptrDone = jest.fn();
        await b.reload(ptrDone);
        expect(ptrDone).toHaveBeenCalledTimes(1);
        expect(mockPage).toHaveBeenCalledTimes(pageCallsBefore);
        b.openRowSheet(b.rows.value[0]);
        expect(b.detailRow.value).toBeNull();
        await b.recommendSelected();
        expect(mockLlmRecommend).not.toHaveBeenCalled();
        await b.reviewTransfer(b.rows.value[0], 'accept');
        expect(mockTransfer).not.toHaveBeenCalled();

        const lockedCommand = b.pendingConfirmation.value;
        mockConfirm.mockResolvedValueOnce({ data: { result: { imported_count: 401 } } });
        await b.confirmSelected();
        expect(mockPreparePlan).toHaveBeenCalledTimes(1);
        expect(mockConfirm.mock.calls[1]![0]).toBe(lockedCommand);
        expect(b.pendingConfirmation.value).toBeNull();
        expect(b.confirmRetryLocked.value).toBe(false);
    });
    test('filtered summary keeps session-wide selected count over the unfiltered session total', async () => {
        const { createSSRApp, h } = jest.requireActual<any>('vue');
        const { renderToString } = jest.requireActual<any>('vue/server-renderer');
        let b: any;
        const Runtime = { ...ImportPreviewPage, async setup(props: any, context: any) {
            b = (ImportPreviewPage as any).setup(props, context);
            mockPage.mockResolvedValueOnce({ data: { result: { preview: [record(1)], total: 250, page: 1, page_size: 200,
                metadata: { counts: { selected_total: 250, total: 250 } } } } });
            await b.reload();
            mockPage.mockResolvedValueOnce({ data: { result: { preview: [record(1)], total: 10, page: 1, page_size: 200,
                metadata: { counts: { selected_total: 250, total: 10 } } } } });
            b.signalFilter.value = 'llm';
            await b.reload();
            return { ...b, ImportPreviewEditor: stub };
        } };
        const app = createSSRApp(Runtime, { f7route: { query: { sessionId: 't05' } }, f7router: { back: jest.fn() } });
        const stub = { inheritAttrs: false, setup(_: unknown, { slots }: any) { return () => h('div', [...(slots.default?.() || []), ...(slots.footer?.() || [])]); } };
        for (const name of ['f7-page', 'f7-navbar', 'f7-nav-left', 'f7-nav-right', 'f7-nav-title', 'f7-list', 'f7-list-item', 'f7-block', 'f7-button', 'f7-link', 'f7-toolbar', 'f7-sheet', 'f7-page-content', 'f7-block-title']) app.component(name, stub);
        app.config.warnHandler = () => undefined;
        await renderToString(app);
        expect(mockPage).toHaveBeenLastCalledWith({ sessionId: 't05', page: 1, pageSize: 200, signal: 'llm' });
        expect(b.total.value).toBe(10);
        expect(mockTt).toHaveBeenCalledWith('format.misc.selectedCount', { count: 250, totalCount: 250 });
        expect(mockTt).not.toHaveBeenCalledWith('format.misc.selectedCount', { count: 250, totalCount: 10 });
    });
    test('selection action conflicts reload to refresh selection_hash; other failures only toast', async () => {
        const b = vm();
        const multiPage = (hash: string) => ({ data: { result: { preview: [record(1)], total: 401, page: 1, page_size: 200,
            metadata: { selection_hash: hash, counts: { selected_total: 401 } } } } });
        mockPage.mockResolvedValueOnce(multiPage('hash-stale'));
        await b.reload();
        const cases = [
            { error: { response: { status: 409, data: { code: 'PREVIEW_SELECTION_CONFLICT' } } }, reloads: true },
            { error: { response: { status: 409 } }, reloads: true },
            { error: { response: { status: 400, data: { code: 'PREVIEW_SELECTION_CONFLICT' } } }, reloads: true },
            { error: { response: { status: 500, data: { code: 'INTERNAL' } } }, reloads: false },
            { error: null, reloads: false }
        ];
        for (const [index, item] of cases.entries()) {
            const callsBefore = mockPage.mock.calls.length;
            mockPage.mockResolvedValueOnce(multiPage(`hash-fresh-${index}`));
            mockSelectionAction.mockRejectedValueOnce(item.error);
            await b.selectAllVisible();
            await Promise.resolve(); await Promise.resolve(); await Promise.resolve();
            expect(mockToast).toHaveBeenLastCalledWith('Failed to update selection');
            expect(b.selecting.value).toBe(false);
            expect(mockPage.mock.calls.length).toBe(callsBefore + (item.reloads ? 1 : 0));
            if (item.reloads) expect(b.metadata.value.selection_hash).toBe(`hash-fresh-${index}`);
            else mockPage.mockReset().mockResolvedValue(page([]));
        }
    });
    test('auto-refreshes and shows specific hints for mobile 409 confirm conflicts', async () => {
        const b = vm();
        mockPage.mockResolvedValue(page([record(1)]));
        await b.reload();

        const cases = [
            {
                error: { response: { status: 409, data: { code: 'IMPORT_CONFIRM_REVIEW_CONFLICT', data: { reason: 'history_changed' } } } },
                expected: 'Matched history transaction changed, preview refreshed. Please review and confirm again.'
            },
            {
                error: { response: { status: 409, data: { code: 'IMPORT_CONFIRM_REVIEW_CONFLICT', data: { reason: 'preview_changed' } } } },
                expected: 'Import preview changed, preview refreshed. Please review and confirm again.'
            },
            {
                error: { response: { status: 409, data: { code: 'IMPORT_SESSION_VERSION_CONFLICT' } } },
                expected: 'Import session changed, preview refreshed. Please review and confirm again.'
            }
        ];
        for (const item of cases) {
            const callsBefore = mockPage.mock.calls.length;
            mockConfirm.mockRejectedValueOnce(item.error);
            await b.confirmSelected();
            expect(mockToast).toHaveBeenLastCalledWith(item.expected);
            expect(mockPage.mock.calls.length).toBeGreaterThan(callsBefore);
        }

        const callsBeforeRow = mockPage.mock.calls.length;
        const rowConflictError = { response: { status: 409, data: { code: 'PREVIEW_ROW_VERSION_CONFLICT' } } };
        mockRowConflict.mockReturnValueOnce({ previewItem: record(3) });
        mockConfirm.mockRejectedValueOnce(rowConflictError);
        await b.confirmSelected();
        expect(b.rows.value[0].record.row_version).toBe(3);
        expect(mockToast).toHaveBeenLastCalledWith('A preview row changed, preview refreshed. Please review and confirm again.');
        expect(mockPage.mock.calls.length).toBeGreaterThan(callsBeforeRow);
    });

    test('renders active signal filter chip, filtered empty recovery, and persistent pending-confirmation notice', async () => {
        const { createSSRApp, h } = jest.requireActual<any>('vue');
        const { renderToString } = jest.requireActual<any>('vue/server-renderer');
        let b: any;
        const stub = (name: string) => ({
            inheritAttrs: false,
            setup(_: unknown, { attrs, slots }: any) {
                return () => h('div', { 'data-stub': name, ...attrs }, [
                    ...(slots.default?.() || []),
                    ...(slots.after?.() || []),
                    ...(slots.footer?.() || []),
                ]);
            }
        });
        const Runtime = {
            ...ImportPreviewPage,
            setup(props: any, context: any) {
                if (!b) {
                    b = (ImportPreviewPage as any).setup(props, context);
                }
                return b;
            }
        };
        const app = createSSRApp({ render: () => h(Runtime, { f7route: { query: { sessionId: 't05' } }, f7router: { back: jest.fn() } }) });
        for (const name of ['F7Page', 'F7Navbar', 'F7NavLeft', 'F7NavTitle', 'F7NavRight', 'F7Link', 'F7List', 'F7ListItem', 'F7Block', 'F7BlockTitle', 'F7Button', 'F7Toolbar', 'F7Sheet', 'F7PageContent', 'ImportPreviewEditor']) {
            app.component(name, stub(name));
        }

        await renderToString(app);
        b.loading.value = false;
        b.rows.value = [];
        b.signalFilter.value = 'llm';
        expect(b.activeSignalFilterLabel.value).toBe('LLM Suggestion');
        const filteredEmptyHtml = await renderToString(app);
        expect(filteredEmptyHtml).toContain('mobile.import.preview.active-filter');
        expect(filteredEmptyHtml).toContain('LLM Suggestion');
        expect(filteredEmptyHtml).toContain('mobile.import.preview.filtered-empty');
        expect(filteredEmptyHtml).toContain('Clear All Filters');
        expect(filteredEmptyHtml).toContain('is-filter-active');

        b.pendingConfirmation.value = { sessionId: 't05', sessionVersion: 5, planToken: 'a'.repeat(64), idempotencyKey: 'k1', selectedPreviewIds: [1], previewUpdates: [], historyOperations: [] };
        const retryHtml = await renderToString(app);
        expect(retryHtml).toContain('mobile.import.preview.pending-confirm-notice');
        expect(retryHtml).toContain('Import result unknown. Retry the same confirmation.');

        b.pendingConfirmation.value = null;
        b.selectSignalFilter(null);
        expect(b.activeSignalFilterLabel.value).toBeNull();
    });
});
