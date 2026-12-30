import { afterEach, beforeEach, describe, expect, jest, test } from '@jest/globals';
interface EffectScope { run<T>(callback: () => T): T | undefined; stop(): void }
const { effectScope, nextTick } = jest.requireActual<{ effectScope: () => EffectScope; nextTick: () => Promise<void> }>('vue');
const mockPage = jest.fn<(...args: any[]) => Promise<any>>();
jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: { getImportPreviewPage: mockPage } }));
import { isRecordSelected, useMobilePreviewPages } from '@/views/mobile/transactions/import-preview/pages.ts';
import { previewStateSnapshot } from '../../../../helpers/importPreviewState.ts';
let scope: EffectScope;
function record(id = 1, version = 1) { return { id, row_version: version, preview_selected: true, preview_state: previewStateSnapshot(['llm']), matching: { llm: { reason: 'candidate', review_status: 'pending' } } as never }; }
function data(preview = [record()], metadata = {}) { return { data: { result: { preview, total: preview.length, page: 1, page_size: 200, metadata } } }; }
function setup(sessionId = 't05') {
    const options = { sessionId, showToast: jest.fn(), missingSession: jest.fn(), showLoading: jest.fn(), hideLoading: jest.fn(), formatAmountWithCurrency: String,
        hasHistoryRewrite: jest.fn((row: { id: number }) => row.id === 3 || row.id === 201) };
    return { options, p: scope.run(() => useMobilePreviewPages(options))! };
}
beforeEach(() => { scope = effectScope(); mockPage.mockReset().mockResolvedValue(data()); });
afterEach(() => scope.stop());
describe('mobile preview pagination and receipt authority', () => {
    test('a checkbox only recomputes its batch while preserving visited order and unvisited totals', async () => {
        const { p, options } = setup();
        const first = Array.from({ length: 200 }, (_, index) => record(index + 1));
        const metadata = { counts: { selected_total: 390, total: 401 } };
        mockPage.mockResolvedValueOnce({ data: { result: { preview: first, total: 401, metadata } } });
        await p.reload();
        const third = p.rows.value[2]!;
        third.selected = false;
        expect(p.effectiveSelectedCount.value).toBe(389);
        expect(p.selectedHistoryRewriteCount.value).toBe(0);
        mockPage.mockResolvedValueOnce({ data: { result: { preview: [record(201), record(202)], total: 401, metadata } } });
        await p.changePage(2);
        expect(p.selectedHistoryRewriteCount.value).toBe(1);
        expect(p.trackedSelectedCount.value).toBe(201);
        options.hasHistoryRewrite.mockClear();

        p.rows.value[0]!.selected = false;
        expect(p.effectiveSelectedCount.value).toBe(388);
        expect(p.selectedHistoryRewriteCount.value).toBe(0);
        expect(p.dirtySelectionRows.value.map(row => row.id)).toEqual([3, 201]);
        expect(p.selectedRows.value.slice(-2).map(row => row.id)).toEqual([200, 202]);
        expect(options.hasHistoryRewrite.mock.calls.map(([row]) => row.id)).toEqual([202]);

        third.selected = true;
        expect(p.selectedHistoryRewriteCount.value).toBe(1);
        expect(p.effectiveSelectedCount.value).toBe(389);
        p.metadata.value = {};
        expect(p.effectiveSelectedCount.value).toBe(201);
        p.clearSelectionCache();
        expect(p.selectedHistoryRewriteCount.value).toBe(1);
        expect(p.trackedSelectedCount.value).toBe(2);
    });

    test('batch receipts keep newer cached rows, update handles, and rebind details after replacement', async () => {
        const { p } = setup();
        mockPage.mockResolvedValueOnce({ data: { result: { preview: [record(1, 5), record(2)], total: 201 } } });
        await p.reload();
        const cached = p.rows.value[0]!;
        cached.selected = false;
        mockPage.mockResolvedValueOnce({ data: { result: { preview: [record(201), record(202)], total: 201 } } });
        await p.changePage(2);
        p.detailRow.value = p.rows.value[0]!;
        const current = p.rows.value[1]!;
        p.applyResult({
            removedPreviewIds: [2, 201],
            upsertedPreviewItems: [record(1, 4), record(202, 3), record(202, 2), record(201, 2), record(203)]
        });
        expect(p.trackedRows.value.map(row => row.id)).toEqual([1, 202, 201, 203]);
        expect(p.rows.value.map(row => row.id)).toEqual([202, 201, 203]);
        expect(p.detailRow.value).toBe(p.rows.value[1]);
        expect(p.detailRow.value?.record.row_version).toBe(2);
        expect(p.rows.value[0]).toBe(current);
        expect(current.record.row_version).toBe(3);
        expect(cached.record.row_version).toBe(5);
        expect(p.dirtySelectionRows.value).toEqual([cached]);
        expect(p.effectiveSelectedCount.value).toBe(3);
    });

    test('older row snapshots cannot supply current counts', async () => {
        const { p } = setup(); await p.reload();
        p.applyRecord(p.rows.value[0]!, record(1, 3));
        mockPage.mockResolvedValueOnce(data([record(1, 2)], { counts: { signals: { llm: 7 } } }));
        await p.reload();
        expect(p.rows.value[0]!.record.row_version).toBe(3);
        expect(p.signalCounts.value['llm']).toBeUndefined();
    });
    test('empty filtered pages retain selections but an empty session clears them', async () => {
        const { p } = setup(); await p.reload();
        mockPage.mockResolvedValue(data([])); p.signalFilter.value = 'llm';
        await nextTick(); await nextTick();
        expect(p.selectedRows.value).toHaveLength(1);
        p.signalFilter.value = null; await nextTick(); await nextTick();
        expect(p.selectedRows.value).toHaveLength(0);
    });
    test('six counts are read from metadata; a mutation invalidates counts instead of guessing zero', async () => {
        const { p } = setup();
        const signals = { parser: 0, platform_duplicate: 1, transfer: 2, history: 3, learning: 4, llm: 5 };
        mockPage.mockResolvedValueOnce(data([record()], { counts: { signals } })); await p.reload();
        expect(p.signalCounts.value).toEqual(signals);
        expect(p.applyRecord(p.rows.value[0]!, record(1, 2))).toBe(true);
        expect(p.signalCounts.value['llm']).toBeUndefined();
    });
    test('single-row mutations clear signal counts but keep session selected_total for unvisited pages', async () => {
        const { p } = setup();
        mockPage.mockResolvedValueOnce({
            data: { result: { preview: [record(1, 1), { ...record(2, 1), preview_selected: false }], total: 402, page: 1, page_size: 200,
                metadata: { selection_hash: 'h', counts: { selected_total: 401, total: 402, signals: { llm: 2 } } } } }
        });
        await p.reload();
        expect(p.effectiveSelectedCount.value).toBe(401);
        expect(p.applyRecord(p.rows.value[0]!, record(1, 2))).toBe(true);
        expect(p.signalCounts.value['llm']).toBeUndefined();
        expect(p.metadata.value).toEqual({ counts: { selected_total: 401, total: 402 } });
        expect(p.effectiveSelectedCount.value).toBe(401);
        expect(p.applyRecord(p.rows.value[1]!, { ...record(2, 2), preview_selected: true })).toBe(true);
        expect(p.effectiveSelectedCount.value).toBe(402);
        p.rows.value[0]!.selected = false;
        expect(p.applyRecord(p.rows.value[0]!, { ...record(1, 3), preview_selected: false }, true)).toBe(true);
        expect(p.metadata.value.counts?.selected_total).toBe(401);
        expect(p.effectiveSelectedCount.value).toBe(401);
        p.metadata.value = { counts: { selected_total: -1, total: 1.5 } };
        expect(p.applyRecord(p.rows.value[0]!, { ...record(1, 4), preview_selected: false })).toBe(true);
        expect(p.metadata.value).toEqual({});
    });
    test('session total stays unfiltered while a signal filter narrows the page total', async () => {
        const { p } = setup();
        mockPage.mockResolvedValueOnce({ data: { result: { preview: [record(1)], total: 250, page: 1, page_size: 200, metadata: { counts: { total: 250 } } } } });
        await p.reload();
        expect(p.sessionTotalCount.value).toBe(250);
        mockPage.mockResolvedValueOnce({ data: { result: { preview: [record(1)], total: 10, page: 1, page_size: 200, metadata: { counts: { total: 10 } } } } });
        p.signalFilter.value = 'llm'; await nextTick(); await nextTick();
        expect(p.total.value).toBe(10);
        expect(p.sessionTotalCount.value).toBe(250);
        const fresh = setup();
        expect(fresh.p.sessionTotalCount.value).toBe(0);
    });
    test('group replacement removes old cached identities and only adds authoritative rows', async () => {
        const { p } = setup(); mockPage.mockResolvedValueOnce(data([record(1), record(2)])); await p.reload();
        p.detailRow.value = p.rows.value[0]!; p.rows.value[1]!.selected = false;
        p.applyResult({ removedPreviewIds: [1], upsertedPreviewItems: [record(3, 2)] });
        expect(p.trackedRows.value.map(row => row.id)).toEqual([2, 3]);
        expect(p.selectedRows.value.map(row => row.id)).toEqual([3]);
        expect(p.detailRow.value).toBeNull();
        p.applyResult({ previewItem: record(3, 3) }); expect(p.rows.value.find(row => row.id === 3)?.record.row_version).toBe(3);
        p.applyResult({ removed: [3], preview: [record(4), record(0)] });
        expect(p.trackedRows.value.map(row => row.id)).toEqual([2, 4]);
        p.applyResult(); p.applyResult({});
    });
    test('stale handles update the current row; stale or invalid receipts never replace a newer version', async () => {
        const { p } = setup(); await p.reload(); const old = p.rows.value[0]!;
        mockPage.mockResolvedValueOnce(data([record(1, 2)])); await p.reload();
        p.rows.value[0]!.selected = false; expect(p.applyRecord(old, record(1, 3), true)).toBe(true);
        expect(p.rows.value[0]!.record.row_version).toBe(3); expect(p.rows.value[0]!.selected).toBe(false);
        for (const row of [record(99, 4), record(1, 0), record(1, 2)]) expect(p.applyRecord(old, row)).toBe(false);
        mockPage.mockResolvedValueOnce(data([record(1, 1)])); await p.reload();
        expect(p.rows.value[0]!.record.row_version).toBe(3);
    });
    test('filters query the server and invalid page navigation makes no request', async () => {
        const { p } = setup(); await p.reload(); p.signalFilter.value = 'llm'; await nextTick(); await nextTick();
        expect(mockPage).toHaveBeenLastCalledWith({ sessionId: 't05', page: 1, pageSize: 200, signal: 'llm' });
        expect(p.filteredRows.value).toHaveLength(1);
        const calls = mockPage.mock.calls.length;
        for (const page of [0, -1, 9, 1.5, NaN]) await p.changePage(page);
        expect(mockPage).toHaveBeenCalledTimes(calls);
    });
    test('missing session completes refresh; failed reads keep previous rows and local drafts', async () => {
        const missing = setup(''); const done = jest.fn(); await missing.p.reload(done);
        expect(missing.options.missingSession).toHaveBeenCalled(); expect(done).toHaveBeenCalled();
        const { p, options } = setup(); mockPage.mockRejectedValueOnce({}); await p.reload();
        expect(options.showToast).toHaveBeenCalledWith('Failed to load import preview');
        expect(p.loadingError.value).not.toBeNull(); await p.reload();
        p.rows.value[0]!.selected = false; mockPage.mockRejectedValueOnce(new Error('offline')); await p.reload();
        expect(p.rows.value[0]!.selected).toBe(false); expect(p.loading.value).toBe(false);
    });
    test('invalidating an in-flight read also releases its loader and ignores late failure', async () => {
        const { p, options } = setup(); let reject!: (error: unknown) => void;
        mockPage.mockReturnValueOnce(new Promise((_, rejectValue) => { reject = rejectValue; }));
        const pending = p.reload(); p.invalidateReads(); reject(new Error('late'));
        await pending; expect(p.loading.value).toBe(false); expect(options.showToast).not.toHaveBeenCalled();
    });
    test('tracks dirty selection deltas against metadata selected_total and clears cache after server bulk actions', async () => {
        expect(isRecordSelected({ preview_selected: false, selected: true })).toBe(false);
        expect(isRecordSelected({ preview_selected: true, selected: false })).toBe(true);
        expect(isRecordSelected({ selected: true })).toBe(true);
        expect(isRecordSelected({})).toBe(false);

        const { p } = setup();
        const r1 = { ...record(1, 1), preview_selected: true };
        const r2 = { ...record(2, 1), preview_selected: false };
        mockPage.mockResolvedValueOnce({
            data: { result: { preview: [r1, r2], total: 401, page: 1, page_size: 200, metadata: { counts: { selected_total: 400 } } } }
        });
        await p.reload();
        expect(p.dirtySelectionRows.value).toEqual([]);
        expect(p.effectiveSelectedCount.value).toBe(400);

        p.rows.value[0]!.selected = false;
        expect(p.dirtySelectionRows.value.map(row => row.id)).toEqual([1]);
        expect(p.effectiveSelectedCount.value).toBe(399);

        p.rows.value[1]!.selected = true;
        expect(p.dirtySelectionRows.value.map(row => row.id)).toEqual([1, 2]);
        expect(p.effectiveSelectedCount.value).toBe(400);

        p.rows.value[1]!.selected = false;
        mockPage.mockResolvedValueOnce({
            data: { result: { preview: [{ ...record(201, 1), preview_selected: true }], total: 401, page: 2, page_size: 200, metadata: { counts: { selected_total: 400 } } } }
        });
        await p.changePage(2);
        expect(p.dirtySelectionRows.value.map(row => row.id)).toEqual([1]);
        expect(p.effectiveSelectedCount.value).toBe(399);

        p.clearSelectionCache();
        expect(p.dirtySelectionRows.value).toEqual([]);
        expect(p.trackedRows.value.map(row => row.id)).toEqual([201]);

        p.metadata.value = { counts: { selected_total: 0 } };
        p.rows.value[0]!.selected = false;
        expect(p.effectiveSelectedCount.value).toBe(0);

        p.metadata.value = {};
        p.rows.value[0]!.selected = true;
        expect(p.effectiveSelectedCount.value).toBe(1);
    });
});
