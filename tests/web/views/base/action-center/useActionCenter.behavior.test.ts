import { beforeEach, describe, expect, jest, test } from '@jest/globals';
import { createPinia, setActivePinia } from 'pinia';

import { TemplateType } from '@/core/template.ts';
const mockInvalidateTemplates = jest.fn();
jest.mock('@/stores/transactionTemplate.ts', () => ({
    useTransactionTemplatesStore: () => ({ updateTransactionTemplateListInvalidState: mockInvalidateTemplates })
}));
const actualVue = jest.requireActual('vue') as any;
const mockUserStore = actualVue.reactive({
    currentUserBasicInfo: null as { username?: string; id?: string } | null
});
jest.mock('@/stores/user.ts', () => ({
    useUserStore: () => mockUserStore
}));
const getAnomalies = jest.fn<(...args: any[]) => Promise<any>>();
const getRecurringSuggestions = jest.fn<(...args: any[]) => Promise<any>>();
const getRecoverableImportSessions = jest.fn<() => Promise<any>>();
const detectRecurringPatterns = jest.fn<() => Promise<any>>();
const acceptRecurringSuggestion = jest.fn<(...args: any[]) => Promise<any>>();
const rejectRecurringSuggestion = jest.fn<(...args: any[]) => Promise<any>>();
const getPendingWriteOperations = jest.fn<() => Promise<any>>();
const getWriteOperationStatus = jest.fn<(...args: any[]) => Promise<any>>();
const reviewWriteOperation = jest.fn<(...args: any[]) => Promise<any>>();

jest.mock('@/lib/services.ts', () => ({
    __esModule: true,
    default: {
        getAnomalies,
        getRecurringSuggestions,
        getRecoverableImportSessions,
        detectRecurringPatterns,
        acceptRecurringSuggestion,
        rejectRecurringSuggestion,
        getPendingWriteOperations,
        getWriteOperationStatus,
        reviewWriteOperation
    }
}));

import { useActionCenterBadgeStore } from '@/stores/actionCenterBadge.ts';
import { useActionCenter } from '@/views/base/action-center/useActionCenter.ts';
import services from '@/lib/services.ts';

function response(result: unknown, success = true): any {
    return { data: { success, result } };
}

function recurring(id: number, status = 'pending'): any {
    return {
        id,
        status,
        name: `Suggestion ${id}`,
        counterparty: `Counterparty ${id}`,
        amountCents: 1_000,
        confidenceScore: 0.8
    };
}

beforeEach(() => {
    setActivePinia(createPinia());
    jest.resetAllMocks();
    mockUserStore.currentUserBasicInfo = null;
    getRecoverableImportSessions.mockResolvedValue(response([]));
    getAnomalies.mockResolvedValue(response({
        items: [{ key: 'large_transaction:1', type: 'large_transaction' }],
        totalCount: 1,
        analyzedBills: 10,
        analyzedMonths: 6,
        startDate: '2026-03-01',
        endDate: '2026-08-12'
    }));
    getRecurringSuggestions.mockImplementation(async ({ status }: { status?: string } = {}) => {
        if (status === 'pending') {
            return response({ items: [recurring(1)], total: 1 });
        }
        if (status === 'accepted') {
            return response({ items: [recurring(2, 'accepted')], total: 1 });
        }
        return response({ items: [], total: 0 });
    });
    detectRecurringPatterns.mockResolvedValue(response({ detected: 2, created: 1, updated: 1, skipped: 0 }));
    acceptRecurringSuggestion.mockResolvedValue(response({ suggestionId: 1, recurringId: 9, status: 'accepted' }));
    rejectRecurringSuggestion.mockResolvedValue(response({ suggestionId: 1, status: 'rejected' }));
    getPendingWriteOperations.mockResolvedValue(response([]));
    getWriteOperationStatus.mockResolvedValue(response({ operationKey: 'none', state: 'not-found', reviewed: false, receipt: null }));
    reviewWriteOperation.mockResolvedValue(response(true));
});

describe('action center shared controller', () => {
    test('one failed source does not discard other source results and refresh removes resolved imports', async () => {
        const state = useActionCenter();
        getAnomalies.mockRejectedValueOnce(new Error('anomalies unavailable'));
        getRecoverableImportSessions.mockResolvedValueOnce(response([
            { session_id: 'draft', status: 'preview', session_version: 1, preview_count: 5, created_at: '2026-10-04' }
        ]));
        expect(await state.load()).toBe(false);
        expect(state.recurringSuggestions.value.map(item => item.id)).toEqual([1]);
        expect(state.importActions.value.map(item => item.key)).toEqual(['import:draft']);
        expect(state.anomalyError.value).toBe('anomalies unavailable');
        expect(state.pendingError.value).toBeNull();
        expect(state.importError.value).toBeNull();
        await state.load();
        expect(state.importActions.value).toEqual([]);
    });

    test('source conflict is read back instead of leaving a stale actionable suggestion', async () => {
        const state = useActionCenter();
        await state.load();
        acceptRecurringSuggestion.mockRejectedValueOnce({ response: { status: 404 }, message: 'already processed' });
        getRecurringSuggestions.mockResolvedValueOnce(response({ items: [], total: 0 }));
        expect(await state.acceptRecurring(1)).toBe(false);
        expect(state.recurringSuggestions.value).toEqual([]);
        expect(state.recurringHistory.value).toEqual([]);
    });
    test('import source errors preserve the last known source projection and cannot imply all clear', async () => {
        const state = useActionCenter();
        getRecoverableImportSessions.mockResolvedValueOnce(response([
            { session_id: 'draft', status: 'preview', session_version: 1, preview_count: 5 }
        ]));
        await state.load();
        getRecoverableImportSessions.mockRejectedValueOnce(new Error('imports unavailable'));
        expect(await state.load()).toBe(false);
        expect(state.importActions.value).toHaveLength(1);
        expect(state.importError.value).toBe('imports unavailable');
        expect(state.hasSourceErrors.value).toBe(true);
        getRecoverableImportSessions.mockResolvedValueOnce(response(null, false));
        expect(await state.load()).toBe(false);
        expect(state.importError.value).toBe('Failed to load action center');
        await state.load();
        expect(state.importActions.value).toEqual([]);
        expect(state.hasSourceErrors.value).toBe(false);
    });
    function deferred() {
        let resolve!: (value: any) => void;
        let reject!: (error: Error) => void;
        const promise = new Promise<any>((yes, no) => { resolve = yes; reject = no; });
        return { promise, resolve, reject };
    }

    test('history failure and slow history do not delay or erase pending work', async () => {
        const history = deferred();
        const view = actualVue.ref('history');
        getRecurringSuggestions.mockImplementation(async ({ status }) => status === 'pending'
            ? response({ items: [recurring(1)], total: 10_000 }) : history.promise);
        const state = useActionCenter(view);
        expect(await state.load()).toBe(true);
        expect(state.historyLoading.value).toBe(true);
        expect(state.summary.value.recurringCount).toBe(10_000);
        expect(getRecurringSuggestions).toHaveBeenCalledTimes(3);
        history.reject(new Error('history unavailable'));
        await new Promise(resolve => setImmediate(resolve));
        expect(state.historyError.value).toBe('history unavailable');
        expect(state.error.value).toBeNull();
        expect(state.recurringSuggestions.value).toHaveLength(1);
        expect(state.historyLoaded.value).toBe(false);
        getRecurringSuggestions.mockResolvedValue(response({ items: [], total: 0 }));
        expect(await state.loadHistory()).toBe(true);
        expect(state.historyTotal.value).toBe(0);
        expect(await state.loadHistory()).toBe(false);
    });

    test('history has independent offsets, deduplication, bounded calls and empty-page termination', async () => {
        getRecurringSuggestions.mockImplementation(async ({ status, offset }) => response({
            items: status === 'accepted' ? (offset === 0 ? [recurring(1, status), recurring(1, status)] : [])
                : [recurring(2, status)],
            total: status === 'accepted' ? 10000 : 1
        }));
        const state = useActionCenter();
        await state.loadHistory();
        expect(state.recurringHistory.value.map(item => item.id)).toEqual([2, 1]);
        expect(state.historyHasMore.value).toBe(true);
        await state.loadHistory();
        expect(getRecurringSuggestions).toHaveBeenCalledTimes(3);
        expect(getRecurringSuggestions).toHaveBeenLastCalledWith({ status: 'accepted', offset: 2, limit: 50 });
        expect(state.historyHasMore.value).toBe(false);
    });

    test('quick tab switches and repeated history clicks reuse the in-flight request', async () => {
        const pending = deferred();
        getRecurringSuggestions.mockReturnValue(pending.promise);
        const view = actualVue.ref('pending');
        const scope = actualVue.effectScope();
        const state = scope.run(() => useActionCenter(view))!;
        view.value = 'history';
        await actualVue.nextTick();
        expect(await state.loadHistory()).toBe(false);
        view.value = 'pending';
        await actualVue.nextTick();
        view.value = 'history';
        await actualVue.nextTick();
        expect(getRecurringSuggestions).toHaveBeenCalledTimes(2);
        pending.resolve(response({ items: [], total: 0 }));
        await new Promise(resolve => setImmediate(resolve));
        expect(state.historyLoaded.value).toBe(true);
        scope.stop();
    });

    test('new refresh ignores old success and failure for pending and history', async () => {
        const oldPending = deferred();
        const oldHistory = deferred();
        const state = useActionCenter();
        getRecurringSuggestions.mockReturnValueOnce(oldPending.promise);
        const oldLoad = state.load();
        getRecurringSuggestions.mockReturnValueOnce(oldHistory.promise);
        const oldHistoryLoad = state.loadHistory();
        state.months.value = 12;
        expect(await state.load()).toBe(true);
        oldPending.resolve(response({ items: [recurring(99)], total: 1 }));
        oldHistory.reject(new Error('stale failure'));
        expect(await oldLoad).toBe(false);
        expect(await oldHistoryLoad).toBe(false);
        expect(state.recurringSuggestions.value.map(item => item.id)).toEqual([1]);
        expect(state.historyError.value).toBeNull();
        expect(state.loading.value).toBe(false);
    });

    test('pending pagination retries without advancing and source readback resets offset after review', async () => {
        getRecurringSuggestions.mockResolvedValueOnce(response({ items: [recurring(1), recurring(2)], total: 3 }));
        const state = useActionCenter();
        await state.load();
        getRecurringSuggestions.mockRejectedValueOnce(new Error('page failed'));
        expect(await state.loadMorePending()).toBe(false);
        expect(state.error.value).toBe('page failed');
        getRecurringSuggestions.mockResolvedValueOnce(response({ items: [recurring(2)], total: 2 }));
        await state.acceptRecurring(1);
        getRecurringSuggestions.mockResolvedValueOnce(response({ items: [recurring(2), recurring(3)], total: 2 }));
        await state.loadMorePending();
        expect(getRecurringSuggestions).toHaveBeenLastCalledWith({ status: 'pending', offset: 1, limit: 50 });
        expect(state.recurringSuggestions.value.map(item => item.id)).toEqual([2, 3]);
        expect(await state.loadMorePending()).toBe(false);
    });

    test('pending pagination and mutation reject duplicate or conflicting clicks', async () => {
        const next = deferred();
        const state = useActionCenter();
        getRecurringSuggestions.mockResolvedValueOnce(response({ items: [recurring(1)], total: 3 }));
        await state.load();
        getRecurringSuggestions.mockReturnValueOnce(next.promise);
        const page = state.loadMorePending();
        expect(await state.loadMorePending()).toBe(false);
        expect(await state.acceptRecurring(1)).toBe(false);
        next.resolve(response({ items: [], total: 3 }));
        await page;
        const mutation = deferred();
        acceptRecurringSuggestion.mockReturnValueOnce(mutation.promise);
        const accepted = state.acceptRecurring(1);
        expect(await state.rejectRecurring(1)).toBe(false);
        expect(await state.detectRecurring()).toBe(false);
        mutation.resolve(response({ status: 'accepted' }));
        expect(await accepted).toBe(true);
        expect(acceptRecurringSuggestion).toHaveBeenCalledTimes(1);
    });

    test.each([true, false])('late discovery and review after disposal: success=%s', async success => {
        const detection = deferred();
        const review = deferred();
        const scope = actualVue.effectScope();
        const first = scope.run(() => useActionCenter())!;
        const second = scope.run(() => useActionCenter())!;
        detectRecurringPatterns.mockReturnValueOnce(detection.promise);
        acceptRecurringSuggestion.mockReturnValueOnce(review.promise);
        const detecting = first.detectRecurring();
        const accepting = second.acceptRecurring(1);
        scope.stop();
        if (success) {
            detection.resolve(response({ created: 1 }));
            review.resolve(response({ status: 'accepted' }));
        } else {
            detection.reject(new Error('late failure'));
            review.reject(new Error('late failure'));
        }
        expect(await detecting).toBe(false);
        expect(await accepting).toBe(false);
        expect(mockInvalidateTemplates).toHaveBeenCalledTimes(success ? 1 : 0);
        expect(first.error.value).toBeNull();
        expect(second.error.value).toBeNull();
        expect(getRecurringSuggestions).not.toHaveBeenCalled();
    });

    test('disposal prevents late responses and all further requests', async () => {
        const pending = deferred();
        getRecurringSuggestions.mockReturnValue(pending.promise);
        const scope = actualVue.effectScope();
        const state = scope.run(() => useActionCenter())!;
        const first = state.load();
        const history = state.loadHistory();
        scope.stop();
        pending.resolve(response({ items: [recurring(99)], total: 1 }));
        expect(await first).toBe(false);
        expect(await history).toBe(false);
        expect(state.recurringSuggestions.value).toEqual([]);
        expect(await state.load()).toBe(false);
        expect(await state.loadMorePending()).toBe(false);
        expect(await state.loadHistory()).toBe(false);
        expect(await state.detectRecurring()).toBe(false);
        expect(await state.acceptRecurring(1)).toBe(false);
    });

    test('a filter refresh requested during review runs after the source write completes', async () => {
        const mutation = deferred();
        const state = useActionCenter();
        await state.load();
        acceptRecurringSuggestion.mockReturnValueOnce(mutation.promise);
        const accepted = state.acceptRecurring(1);
        state.months.value = 12;
        expect(await state.load()).toBe(false);
        mutation.resolve(response({ status: 'accepted' }));
        await accepted;
        await new Promise(resolve => setImmediate(resolve));
        expect(getAnomalies).toHaveBeenLastCalledWith({ months: 12 });
    });

    test('invalid envelopes preserve state and release busy flags', async () => {
        const state = useActionCenter();
        getRecurringSuggestions.mockResolvedValueOnce(response(null, false));
        expect(await state.load()).toBe(false);
        detectRecurringPatterns.mockResolvedValueOnce(response(null, false));
        expect(await state.detectRecurring()).toBe(false);
        acceptRecurringSuggestion.mockResolvedValueOnce(response(null, false));
        expect(await state.acceptRecurring(1)).toBe(false);
        expect(mockInvalidateTemplates).not.toHaveBeenCalled();
        expect(state.mutatingSuggestionId.value).toBeNull();
        getAnomalies.mockResolvedValueOnce(response(null));
        getRecurringSuggestions.mockResolvedValueOnce(response(null));
        expect(await state.load()).toBe(true);
        expect(state.recurringSuggestions.value).toEqual([]);
    });
    test('loads anomaly and pending recurring work together and updates the summary', async () => {
        const state = useActionCenter();

        expect(await state.load()).toBe(true);
        expect(getAnomalies).toHaveBeenCalledWith({ months: 6 });
        expect(getRecurringSuggestions).toHaveBeenCalledWith({ status: 'pending', limit: 50, offset: 0 });
        expect(getRecurringSuggestions).toHaveBeenCalledTimes(1);
        expect(state.recurringSuggestions.value.map(item => item.id)).toEqual([1]);
        expect(state.recurringHistory.value).toEqual([]);
        expect(state.historyLoaded.value).toBe(false);
        await state.loadHistory();
        expect(state.recurringHistory.value.map(item => item.id)).toEqual([2]);
        expect(state.summary.value).toEqual({
            total: 2,
            anomalyCount: 1,
            recurringCount: 1,
            importCount: 0,
            writeRecoveryCount: 0,
            hasWork: true
        });
        expect(state.loading.value).toBe(false);
    });

    test('paginates each status independently and excludes unknown states from history', async () => {
        const firstPendingPage = Array.from({ length: 50 }, (_, index) => recurring(index + 1));
        getRecurringSuggestions.mockImplementation(async ({ status, offset }: {
            status?: string;
            offset?: number;
        } = {}) => {
            if (status === 'pending') {
                return response({
                    items: offset === 0 ? firstPendingPage : [recurring(51)],
                    total: 51
                });
            }
            if (status === 'accepted') {
                return response({
                    items: [recurring(700, 'accepted'), recurring(701, 'archived')],
                    total: 2
                });
            }
            return response({ items: [recurring(800, 'rejected')], total: 1 });
        });

        const state = useActionCenter();
        expect(await state.load()).toBe(true);

        expect(state.recurringSuggestions.value).toHaveLength(50);
        expect(state.summary.value.recurringCount).toBe(51);
        await state.loadMorePending();
        await state.loadHistory();
        expect(getRecurringSuggestions).toHaveBeenCalledWith({ status: 'pending', limit: 50, offset: 50 });
        expect(state.recurringSuggestions.value).toHaveLength(51);
        expect(state.recurringHistory.value.map(item => item.id)).toEqual([800, 700]);
        expect(state.recurringHistory.value.map(item => item.status)).toEqual(['rejected', 'accepted']);
    });

    test('reports transport and unsuccessful-envelope failures without leaving busy state', async () => {
        const state = useActionCenter();
        getAnomalies.mockRejectedValueOnce(new Error('network down'));
        expect(await state.load()).toBe(false);
        expect(state.anomalyError.value).toBe('network down');
        expect(state.loading.value).toBe(false);

        getAnomalies.mockResolvedValueOnce(response(null, false));
        expect(await state.load()).toBe(false);
        expect(state.anomalyError.value).toBe('Failed to load action center');
    });

    test('discovers recurring patterns and refreshes both work queues', async () => {
        const state = useActionCenter();

        expect(await state.detectRecurring()).toBe(true);
        expect(detectRecurringPatterns).toHaveBeenCalledTimes(1);
        expect(getAnomalies).toHaveBeenCalledTimes(1);
        expect(state.detectResult.value).toEqual({ detected: 2, created: 1, updated: 1, skipped: 0 });
        expect(state.detecting.value).toBe(false);

        detectRecurringPatterns.mockRejectedValueOnce(new Error('detect unavailable'));
        expect(await state.detectRecurring()).toBe(false);
        expect(state.error.value).toBe('detect unavailable');
    });

    test('accepts or rejects through the source and never invents local terminal history', async () => {
        const state = useActionCenter();
        state.recurringSuggestions.value = [recurring(1), recurring(2)];
        state.recurringHistory.value = [];

        getRecurringSuggestions.mockResolvedValueOnce(response({ items: [recurring(2)], total: 1 }));
        expect(await state.acceptRecurring(1)).toBe(true);
        expect(acceptRecurringSuggestion).toHaveBeenCalledWith({ suggestionId: 1 });
        expect(mockInvalidateTemplates).toHaveBeenCalledWith(TemplateType.Schedule.type, true);
        expect(state.recurringSuggestions.value.map(item => item.id)).toEqual([2]);
        expect(state.recurringHistory.value).toEqual([]);

        rejectRecurringSuggestion.mockRejectedValueOnce(new Error('mutation failed'));
        expect(await state.rejectRecurring(2)).toBe(false);
        expect(state.recurringSuggestions.value.map(item => item.id)).toEqual([2]);
        expect(state.error.value).toBe('mutation failed');
        expect(state.mutatingSuggestionId.value).toBeNull();
        expect(mockInvalidateTemplates).toHaveBeenCalledTimes(1);

        rejectRecurringSuggestion.mockResolvedValueOnce(response({ status: 'rejected' }));
        getRecurringSuggestions.mockResolvedValueOnce(response({ items: [], total: 0 }));
        expect(await state.rejectRecurring(2)).toBe(true);
        expect(state.recurringSuggestions.value).toEqual([]);
        expect(state.recurringHistory.value).toEqual([]);
        await actualVue.nextTick();
        expect(state.summary.value.hasWork).toBe(false);
    });

    test('reconciles server pending write receipts, confirms reviewed entries, and isolates source errors', async () => {
        const listeners = new Map<string, Set<() => void>>();
        Object.defineProperty(globalThis, 'window', {
            configurable: true,
            value: {
                addEventListener: (type: string, fn: () => void) => {
                    if (!listeners.has(type)) listeners.set(type, new Set());
                    listeners.get(type)!.add(fn);
                },
                removeEventListener: (type: string, fn: () => void) => {
                    listeners.get(type)?.delete(fn);
                },
                dispatchEvent: (event: Event) => {
                    listeners.get(event.type)?.forEach(fn => fn());
                    return true;
                }
            }
        });
        getPendingWriteOperations.mockResolvedValueOnce(response(['server-pending-op-0001']));
        getWriteOperationStatus.mockResolvedValueOnce(response({
            operationKey: 'server-pending-op-0001',
            state: 'pending',
            reviewed: false,
            receipt: { method: 'POST', path: '/api/bills', statusCode: null }
        }));
        const scope = actualVue.effectScope();
        const state = scope.run(() => useActionCenter())!;
        expect(await state.load()).toBe(true);
        expect(state.writeRecoveryItems.value).toHaveLength(1);
        expect(state.summary.value.writeRecoveryCount).toBe(1);
        expect(await state.confirmWriteRecovery('missing-key')).toBe(false);

        // Fail-closed when review endpoint errors.
        reviewWriteOperation.mockRejectedValueOnce(new Error('review service down'));
        expect(await state.confirmWriteRecovery('server-pending-op-0001')).toBe(false);
        expect(state.writeRecoveryItems.value).toHaveLength(1);
        expect(state.error.value).toBe('review service down');

        // Successful review removes item and clears error.
        reviewWriteOperation.mockResolvedValueOnce(response(true));
        expect(await state.confirmWriteRecovery('server-pending-op-0001')).toBe(true);
        expect(state.writeRecoveryItems.value).toEqual([]);
        expect(reviewWriteOperation).toHaveBeenCalledWith('server-pending-op-0001');

        // Recovery event triggers background refresh; failed pending API sets isolated writeRecoveryError.
        getPendingWriteOperations.mockRejectedValueOnce(new Error('write ops down'));
        window.dispatchEvent(new Event('bill-write-recovery'));
        await new Promise(resolve => setImmediate(resolve));
        expect(state.writeRecoveryError.value).toBe('write ops down');
        expect(state.hasSourceErrors.value).toBe(true);

        scope.stop();
        expect(listeners.get('bill-write-recovery')?.size ?? 0).toBe(0);
        expect(listeners.get('storage')?.size ?? 0).toBe(0);
        expect(await state.confirmWriteRecovery('server-pending-op-0001')).toBe(false);
    });

    test('invalidates pre-review write-recovery GET, preserves unrelated errors, and coalesces storage events', async () => {
        const listeners = new Map<string, Set<(event?: any) => void>>();
        Object.defineProperty(globalThis, 'window', {
            configurable: true,
            value: {
                addEventListener: (type: string, fn: (event?: any) => void) => {
                    if (!listeners.has(type)) listeners.set(type, new Set());
                    listeners.get(type)!.add(fn);
                },
                removeEventListener: (type: string, fn: (event?: any) => void) => {
                    listeners.get(type)?.delete(fn);
                },
                dispatchEvent: (event: any) => {
                    listeners.get(event.type)?.forEach(fn => fn(event));
                    return true;
                }
            }
        });
        getPendingWriteOperations.mockResolvedValueOnce(response(['op-race-confirm-0001']));
        getWriteOperationStatus.mockResolvedValueOnce(response({
            operationKey: 'op-race-confirm-0001',
            state: 'pending',
            reviewed: false,
            receipt: { method: 'POST', path: '/api/bills', statusCode: null }
        }));
        const scope = actualVue.effectScope();
        const state = scope.run(() => useActionCenter())!;
        await state.load();
        expect(state.writeRecoveryItems.value.map((item: { key: string }) => item.key)).toEqual(['op-race-confirm-0001']);

        // Start an overlapping GET before confirmation; simulate an unrelated writeRecoveryError.
        const staleGet = deferred();
        getPendingWriteOperations.mockReturnValueOnce(staleGet.promise);
        listeners.get('storage')?.forEach(fn => fn({ key: 'unrelated_key' }));
        expect(getPendingWriteOperations).toHaveBeenCalledTimes(1);
        listeners.get('storage')?.forEach(fn => fn({ key: 'ebk_unconfirmed_writes:user:alice' }));
        expect(getPendingWriteOperations).toHaveBeenCalledTimes(2);
        state.writeRecoveryError.value = 'prior pending list failure';

        // Confirm while the stale GET is still in-flight; also queue a trailing storage event during confirm.
        const confirmGate = deferred();
        reviewWriteOperation.mockReturnValueOnce(confirmGate.promise);
        const confirming = state.confirmWriteRecovery('op-race-confirm-0001');
        listeners.get('storage')?.forEach(fn => fn({ key: null }));
        // Keep the trailing refresh deferred so we prove unrelated writeRecoveryError stays set until refresh succeeds.
        const trailingGet = deferred();
        getPendingWriteOperations.mockReturnValueOnce(trailingGet.promise);
        confirmGate.resolve(response(true));
        expect(await confirming).toBe(true);
        expect(state.writeRecoveryError.value).toBe('prior pending list failure');
        // Resolving the stale pre-review GET cannot resurrect the confirmed item or wipe the error.
        staleGet.resolve(response(['op-race-confirm-0001']));
        await new Promise(resolve => setImmediate(resolve));
        expect(state.writeRecoveryItems.value).toEqual([]);
        expect(state.writeRecoveryError.value).toBe('prior pending list failure');
        expect(getPendingWriteOperations).toHaveBeenCalledTimes(3);
        // Completing the current trailing refresh cleanly clears writeRecoveryError.
        trailingGet.resolve(response([]));
        await new Promise(resolve => setImmediate(resolve));
        expect(state.writeRecoveryError.value).toBeNull();
        scope.stop();
    });

    test('persists per-user dismissed anomalies, isolates users, syncs global badge, and restores cleanly', async () => {
        const storageMap = new Map<string, string>();
        const listeners = new Map<string, Set<(event?: any) => void>>();
        Object.defineProperty(globalThis, 'localStorage', {
            configurable: true,
            value: {
                getItem: (key: string) => storageMap.get(key) ?? null,
                setItem: (key: string, value: string) => { storageMap.set(key, value); },
                removeItem: (key: string) => { storageMap.delete(key); }
            }
        });
        Object.defineProperty(globalThis, 'window', {
            configurable: true,
            value: {
                addEventListener: (type: string, fn: (event?: any) => void) => {
                    if (!listeners.has(type)) listeners.set(type, new Set());
                    listeners.get(type)!.add(fn);
                },
                removeEventListener: (type: string, fn: (event?: any) => void) => {
                    listeners.get(type)?.delete(fn);
                },
                dispatchEvent: (event: any) => {
                    listeners.get(event.type)?.forEach(fn => fn(event));
                    return true;
                }
            }
        });
        mockUserStore.currentUserBasicInfo = { username: 'alice', id: '1' };
        getAnomalies.mockResolvedValue(response({
            items: [
                { key: 'large_transaction:1', type: 'large_transaction', severity: 'warning', billIds: [1], amountCents: 1000, occurredOn: '2026-08-01', category: 'Food', counterparty: '', description: '', message: '' },
                { key: 'duplicate_charge:2:3', type: 'duplicate_charge', severity: 'error', billIds: [2, 3], amountCents: 500, occurredOn: '2026-08-02', category: 'Food', counterparty: '', description: '', message: '' }
            ],
            totalCount: 2,
            analyzedBills: 10,
            analyzedMonths: 6,
            startDate: '2026-03-01',
            endDate: '2026-08-12'
        }));

        const badgeStore = useActionCenterBadgeStore();
        const scope = actualVue.effectScope();
        const state = scope.run(() => useActionCenter())!;
        await state.load();

        expect(state.visibleAnomalies.value).toHaveLength(2);
        expect(state.dismissedAnomalyCount.value).toBe(0);
        expect(state.summary.value.anomalyCount).toBe(2);
        // 2 anomalies + 1 recurring = 3
        expect(badgeStore.totalPendingCount).toBe(3);

        // Blank key is ignored
        state.dismissAnomaly('   ');
        expect(state.visibleAnomalies.value).toHaveLength(2);

        // Dismissing immediately decrements section count and global badge and persists under alice's key
        state.dismissAnomaly('large_transaction:1');
        expect(state.visibleAnomalies.value.map((item: { key: string }) => item.key)).toEqual(['duplicate_charge:2:3']);
        expect(state.dismissedAnomalyCount.value).toBe(1);
        expect(state.summary.value.anomalyCount).toBe(1);
        expect(badgeStore.totalPendingCount).toBe(2);
        expect(storageMap.get('ebk_dismissed_anomalies:user:alice')).toBe(JSON.stringify(['large_transaction:1']));

        // Cross-tab storage event updates dismissed keys and badge count
        storageMap.set('ebk_dismissed_anomalies:user:alice', JSON.stringify(['large_transaction:1', 'duplicate_charge:2:3']));
        listeners.get('storage')?.forEach(fn => fn({ key: 'ebk_dismissed_anomalies:user:alice' }));
        expect(state.visibleAnomalies.value).toHaveLength(0);
        expect(state.dismissedAnomalyCount.value).toBe(2);
        expect(badgeStore.totalPendingCount).toBe(1);

        // Switching user to bob must NOT inherit alice's dismissed anomalies
        mockUserStore.currentUserBasicInfo = { username: 'bob', id: '2' };
        await actualVue.nextTick();
        expect(state.visibleAnomalies.value).toHaveLength(0);
        expect(state.sourcesLoaded.value).toBe(false);
        await state.load();
        expect(state.visibleAnomalies.value).toHaveLength(2);
        expect(state.dismissedAnomalyCount.value).toBe(0);
        expect(storageMap.has('ebk_dismissed_anomalies:user:bob')).toBe(false);

        // Switching back to alice restores alice's dismissed state, and restoreDismissedAnomalies clears it
        mockUserStore.currentUserBasicInfo = { username: 'alice', id: '1' };
        await actualVue.nextTick();
        expect(state.visibleAnomalies.value).toHaveLength(0);
        await state.load();
        expect(state.dismissedAnomalyCount.value).toBe(2);
        state.restoreDismissedAnomalies();
        expect(state.visibleAnomalies.value).toHaveLength(2);
        expect(state.dismissedAnomalyCount.value).toBe(0);
        expect(state.summary.value.anomalyCount).toBe(2);
        expect(badgeStore.totalPendingCount).toBe(3);
        expect(storageMap.has('ebk_dismissed_anomalies:user:alice')).toBe(false);

        scope.stop();
        // Disposed dismiss/restore and storage events are no-ops
        state.dismissAnomaly('large_transaction:1');
        state.restoreDismissedAnomalies();
        expect(storageMap.has('ebk_dismissed_anomalies:user:alice')).toBe(false);
    });

    test('switching user A -> B immediately clears all user-A page state and invalidates in-flight user-A loads', async () => {
        const storageMap = new Map<string, string>();
        Object.defineProperty(globalThis, 'localStorage', {
            configurable: true,
            value: {
                getItem: (key: string) => storageMap.get(key) ?? null,
                setItem: (key: string, value: string) => { storageMap.set(key, value); },
                removeItem: (key: string) => { storageMap.delete(key); }
            }
        });
        mockUserStore.currentUserBasicInfo = { username: 'alice', id: '1' };
        getRecoverableImportSessions.mockResolvedValueOnce(response([
            { session_id: 'alice-imp', status: 'preview', session_version: 1, preview_count: 3, created_at: '2026-10-04' }
        ]));
        getPendingWriteOperations.mockResolvedValueOnce(response(['alice-write-op-0001']));
        getWriteOperationStatus.mockResolvedValueOnce(response({
            operationKey: 'alice-write-op-0001',
            state: 'pending',
            reviewed: false,
            receipt: { method: 'POST', path: '/api/bills', statusCode: null }
        }));

        const badgeStore = useActionCenterBadgeStore();
        const scope = actualVue.effectScope();
        const state = scope.run(() => useActionCenter())!;
        expect(await state.load()).toBe(true);
        await state.loadHistory();
        expect(state.visibleAnomalies.value).toHaveLength(1);
        expect(state.recurringSuggestions.value).toHaveLength(1);
        expect(state.recurringHistory.value).toHaveLength(1);
        expect(state.importActions.value).toHaveLength(1);
        expect(state.writeRecoveryItems.value).toHaveLength(1);
        expect(badgeStore.totalPendingCount).toBe(4);

        // Start an in-flight user-A reload, then switch to user B before it settles
        const aliceAnomalies = deferred();
        const alicePending = deferred();
        const aliceImports = deferred();
        const aliceWrites = deferred();
        getAnomalies.mockReturnValueOnce(aliceAnomalies.promise);
        getRecurringSuggestions.mockReturnValueOnce(alicePending.promise);
        getRecoverableImportSessions.mockReturnValueOnce(aliceImports.promise);
        getPendingWriteOperations.mockReturnValueOnce(aliceWrites.promise);

        const aliceLoad = state.load();
        expect(state.loading.value).toBe(true);

        badgeStore.resetActionCenterBadge();
        mockUserStore.currentUserBasicInfo = { username: 'bob', id: '2' };

        // Immediately cleared synchronously on user switch
        expect(state.loading.value).toBe(false);
        expect(state.sourcesLoaded.value).toBe(false);
        expect(state.visibleAnomalies.value).toEqual([]);
        expect(state.recurringSuggestions.value).toEqual([]);
        expect(state.recurringHistory.value).toEqual([]);
        expect(state.importActions.value).toEqual([]);
        expect(state.writeRecoveryItems.value).toEqual([]);
        expect(state.summary.value.total).toBe(0);

        // Late user-A responses settle and MUST be ignored completely
        aliceAnomalies.resolve(response({ items: [{ key: 'large_transaction:99', type: 'large_transaction' }], totalCount: 1 }));
        alicePending.resolve(response({ items: [recurring(99)], total: 1 }));
        aliceImports.resolve(response([{ session_id: 'alice-late', status: 'preview', session_version: 1, preview_count: 1, created_at: '2026-10-04' }]));
        aliceWrites.resolve(response(['alice-late-op-0001']));
        expect(await aliceLoad).toBe(false);

        expect(state.visibleAnomalies.value).toEqual([]);
        expect(state.recurringSuggestions.value).toEqual([]);
        expect(state.importActions.value).toEqual([]);
        expect(state.writeRecoveryItems.value).toEqual([]);
        expect(badgeStore.totalPendingCount).toBe(0);

        // Also verify in-flight confirmWriteRecovery, loadMorePending, loadHistory, and detectRecurring reject cross-user leakage
        mockUserStore.currentUserBasicInfo = { username: 'alice', id: '1' };
        getPendingWriteOperations.mockResolvedValueOnce(response(['alice-confirm-op-0001']));
        getWriteOperationStatus.mockResolvedValueOnce(response({
            operationKey: 'alice-confirm-op-0001',
            state: 'pending',
            reviewed: false,
            receipt: { method: 'POST', path: '/api/bills', statusCode: null }
        }));
        await state.load();
        const confirmGate = deferred();
        reviewWriteOperation.mockReturnValueOnce(confirmGate.promise);
        const confirming = state.confirmWriteRecovery('alice-confirm-op-0001');
        badgeStore.resetActionCenterBadge();
        mockUserStore.currentUserBasicInfo = { username: 'bob', id: '2' };
        confirmGate.resolve(response(true));
        expect(await confirming).toBe(false);
        expect(badgeStore.totalPendingCount).toBe(0);

        // Confirm write recovery failure after user switch does not leak error to user B
        mockUserStore.currentUserBasicInfo = { username: 'alice', id: '1' };
        getPendingWriteOperations.mockResolvedValueOnce(response(['alice-confirm-op-0002']));
        getWriteOperationStatus.mockResolvedValueOnce(response({
            operationKey: 'alice-confirm-op-0002',
            state: 'pending',
            reviewed: false,
            receipt: { method: 'POST', path: '/api/bills', statusCode: null }
        }));
        await state.load();
        const confirmFailGate = deferred();
        reviewWriteOperation.mockReturnValueOnce(confirmFailGate.promise);
        const confirmingFail = state.confirmWriteRecovery('alice-confirm-op-0002');
        mockUserStore.currentUserBasicInfo = { username: 'bob', id: '2' };
        confirmFailGate.reject(new Error('alice confirm failed'));
        expect(await confirmingFail).toBe(false);
        expect(state.error.value).toBeNull();

        // In-flight loadMorePending is invalidated on user switch A -> B (both resolve and reject)
        mockUserStore.currentUserBasicInfo = { username: 'alice', id: '1' };
        const page1 = Array.from({ length: 50 }, (_, index) => recurring(index + 1));
        getRecurringSuggestions.mockResolvedValueOnce(response({ items: page1, total: 55 }));
        await state.load();
        const moreGate = deferred();
        getRecurringSuggestions.mockReturnValueOnce(moreGate.promise);
        const loadingMore = state.loadMorePending();
        mockUserStore.currentUserBasicInfo = { username: 'bob', id: '2' };
        moreGate.resolve(response({ items: [recurring(51)], total: 55 }));
        expect(await loadingMore).toBe(false);
        expect(state.recurringSuggestions.value).toEqual([]);

        mockUserStore.currentUserBasicInfo = { username: 'alice', id: '1' };
        getRecurringSuggestions.mockResolvedValueOnce(response({ items: page1, total: 55 }));
        await state.load();
        const moreFailGate = deferred();
        getRecurringSuggestions.mockReturnValueOnce(moreFailGate.promise);
        const loadingMoreFail = state.loadMorePending();
        mockUserStore.currentUserBasicInfo = { username: 'bob', id: '2' };
        moreFailGate.reject(new Error('alice page2 failed'));
        expect(await loadingMoreFail).toBe(false);
        expect(state.error.value).toBeNull();

        // Update recurring reloads history when recurringView is on history tab (both success and 409)
        const historyView = actualVue.ref('history');
        const historyScope = actualVue.effectScope();
        const historyState = historyScope.run(() => useActionCenter(historyView))!;
        mockUserStore.currentUserBasicInfo = { username: 'alice', id: '1' };
        await historyState.load();
        expect(await historyState.acceptRecurring(1)).toBe(true);
        await new Promise(resolve => setImmediate(resolve));
        expect(historyState.historyLoaded.value).toBe(true);
        rejectRecurringSuggestion.mockRejectedValueOnce({ response: { status: 409 } });
        expect(await historyState.rejectRecurring(1)).toBe(false);
        await new Promise(resolve => setImmediate(resolve));
        expect(historyState.historyLoaded.value).toBe(true);

        // Unexpected reconcileWriteOperations throw reports writeRecoveryError for active scope
        Object.defineProperty(services, 'getPendingWriteOperations', {
            configurable: true,
            get: () => { throw new Error('write recovery exploded'); }
        });
        try {
            expect(await historyState.load()).toBe(false);
            expect(historyState.writeRecoveryError.value).toBe('write recovery exploded');
        } finally {
            Object.defineProperty(services, 'getPendingWriteOperations', {
                configurable: true,
                writable: true,
                value: getPendingWriteOperations
            });
        }
        historyScope.stop();
        scope.stop();
    });

    test('deferred user-A accept/reject refreshPending settling after unmount or user-B switch never pollutes or cancels user-B badge refresh', async () => {
        const storageMap = new Map<string, string>();
        Object.defineProperty(globalThis, 'localStorage', {
            configurable: true,
            value: {
                getItem: (key: string) => storageMap.get(key) ?? null,
                setItem: (key: string, value: string) => { storageMap.set(key, value); },
                removeItem: (key: string) => { storageMap.delete(key); }
            }
        });
        const badgeStore = useActionCenterBadgeStore();

        // Case 1: user-A accept -> refreshPending settles AFTER unmount & user-B login + in-flight badge refresh
        mockUserStore.currentUserBasicInfo = { username: 'alice', id: '1' };
        storageMap.set('ebk_user_info', JSON.stringify({ username: 'alice', id: '1' }));
        const scopeA = actualVue.effectScope();
        const stateA = scopeA.run(() => useActionCenter())!;
        await stateA.load();
        expect(badgeStore.totalPendingCount).toBe(2);

        const aliceRefreshPending = deferred();
        acceptRecurringSuggestion.mockResolvedValueOnce(response({ suggestionId: 1, recurringId: 9, status: 'accepted' }));
        getRecurringSuggestions.mockReturnValueOnce(aliceRefreshPending.promise);
        const acceptPromise = stateA.acceptRecurring(1);
        await Promise.resolve();
        await Promise.resolve();

        // Unmount user-A page, reset badge, log in user B, start user B badge refresh (in flight)
        scopeA.stop();
        badgeStore.resetActionCenterBadge();
        mockUserStore.currentUserBasicInfo = { username: 'bob', id: '2' };
        storageMap.set('ebk_user_info', JSON.stringify({ username: 'bob', id: '2' }));

        const bobAnomalies = deferred();
        getAnomalies.mockReturnValueOnce(bobAnomalies.promise);
        getRecurringSuggestions.mockResolvedValueOnce(response({ items: [recurring(20), recurring(21)], total: 5 }));
        getRecoverableImportSessions.mockResolvedValueOnce(response([]));
        getPendingWriteOperations.mockResolvedValueOnce(response([]));
        const bobBadgeRefresh = badgeStore.refreshBadgeCount();

        // Now user-A deferred refreshPending resolves; MUST NOT publish user-A counts or cancel user-B refresh
        aliceRefreshPending.resolve(response({ items: [], total: 0 }));
        expect(await acceptPromise).toBe(false);
        expect(badgeStore.totalPendingCount).toBe(0);
        expect(badgeStore.loading).toBe(true);

        // User-B refresh completes intact with user B's real totals (1 anomaly + 5 recurring = 6)
        bobAnomalies.resolve(response({ items: [{ key: 'large_transaction:20', type: 'large_transaction' }], totalCount: 1 }));
        await bobBadgeRefresh;
        expect(badgeStore.anomalyCount).toBe(1);
        expect(badgeStore.recurringCount).toBe(5);
        expect(badgeStore.totalPendingCount).toBe(6);

        // Case 2: user-A reject (including 409 catch refreshPending) settling AFTER user-B switch without unmount
        mockUserStore.currentUserBasicInfo = { username: 'alice', id: '1' };
        storageMap.set('ebk_user_info', JSON.stringify({ username: 'alice', id: '1' }));
        const scopeShared = actualVue.effectScope();
        const stateShared = scopeShared.run(() => useActionCenter())!;
        await stateShared.load();

        const aliceConflictRefresh = deferred();
        rejectRecurringSuggestion.mockRejectedValueOnce({ response: { status: 409, data: { errorMessage: 'already reviewed' } } });
        getRecurringSuggestions.mockReturnValueOnce(aliceConflictRefresh.promise);
        const rejectPromise = stateShared.rejectRecurring(1);
        await Promise.resolve();
        await Promise.resolve();

        // Switch user A -> B while 409 refreshPending is in flight, and start B's badge refresh
        badgeStore.resetActionCenterBadge();
        mockUserStore.currentUserBasicInfo = { username: 'bob', id: '2' };
        storageMap.set('ebk_user_info', JSON.stringify({ username: 'bob', id: '2' }));
        const bobAnomalies2 = deferred();
        getAnomalies.mockReturnValueOnce(bobAnomalies2.promise);
        getRecurringSuggestions.mockResolvedValueOnce(response({ items: [recurring(30)], total: 4 }));
        getRecoverableImportSessions.mockResolvedValueOnce(response([]));
        getPendingWriteOperations.mockResolvedValueOnce(response([]));
        const bobBadgeRefresh2 = badgeStore.refreshBadgeCount();

        aliceConflictRefresh.resolve(response({ items: [], total: 0 }));
        expect(await rejectPromise).toBe(false);
        expect(badgeStore.totalPendingCount).toBe(0);
        expect(badgeStore.loading).toBe(true);

        bobAnomalies2.resolve(response({ items: [{ key: 'large_transaction:30', type: 'large_transaction' }], totalCount: 1 }));
        await bobBadgeRefresh2;
        expect(badgeStore.totalPendingCount).toBe(5);
        scopeShared.stop();
    });
});
