import { afterEach, beforeEach, describe, expect, jest, test } from '@jest/globals';
import { createPinia, setActivePinia } from 'pinia';

const actualVue = jest.requireActual('vue') as any;
const mockUserStore = actualVue.reactive({
    currentUserBasicInfo: { username: 'alice', id: '1' } as { username?: string; id?: string } | null
});

const getAnomalies = jest.fn<(...args: any[]) => Promise<any>>();
const getRecurringSuggestions = jest.fn<(...args: any[]) => Promise<any>>();
const getRecoverableImportSessions = jest.fn<() => Promise<any>>();
const getScheduleOccurrences = jest.fn<(...args: any[]) => Promise<any>>();
const getPendingWriteOperations = jest.fn<() => Promise<any>>();
const getWriteOperationStatus = jest.fn<(...args: any[]) => Promise<any>>();

const mockServices: {
    getAnomalies: typeof getAnomalies;
    getRecurringSuggestions: typeof getRecurringSuggestions;
    getRecoverableImportSessions: typeof getRecoverableImportSessions;
    getScheduleOccurrences?: typeof getScheduleOccurrences;
    getPendingWriteOperations: typeof getPendingWriteOperations;
    getWriteOperationStatus?: typeof getWriteOperationStatus;
} = {
    getAnomalies,
    getRecurringSuggestions,
    getRecoverableImportSessions,
    getScheduleOccurrences,
    getPendingWriteOperations,
    getWriteOperationStatus
};

jest.mock('@/stores/user.ts', () => ({
    __esModule: true,
    useUserStore: () => mockUserStore
}));

jest.mock('@/lib/services.ts', () => ({
    __esModule: true,
    default: mockServices
}));

import { useActionCenterBadgeStore } from '@/stores/actionCenterBadge.ts';
import * as writeRecovery from '@/lib/writeRecovery.ts';
import {
    DISMISSED_ANOMALIES_STORAGE_PREFIX,
    saveDismissedAnomalyKeys
} from '@/views/base/action-center/actionCenterModel.ts';

function ok(result: unknown): any {
    return { data: { success: true, result } };
}

function fail(result: unknown = null): any {
    return { data: { success: false, result } };
}

function deferred<T = any>() {
    let resolve!: (value: T) => void;
    let reject!: (error: Error) => void;
    const promise = new Promise<T>((yes, no) => {
        resolve = yes;
        reject = no;
    });
    return { promise, resolve, reject };
}

let storageValues: Map<string, string>;
const originalLocalStorage = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');

function installStorage(values: Map<string, string>): void {
    Object.defineProperty(globalThis, 'localStorage', {
        configurable: true,
        value: {
            getItem: (key: string) => values.get(key) ?? null,
            setItem: (key: string, value: string) => { values.set(key, value); },
            removeItem: (key: string) => { values.delete(key); }
        }
    });
}

beforeEach(() => {
    setActivePinia(createPinia());
    jest.resetAllMocks();
    storageValues = new Map<string, string>();
    installStorage(storageValues);
    storageValues.set('ebk_user_info', JSON.stringify({ username: 'alice', id: '1' }));
    mockUserStore.currentUserBasicInfo = { username: 'alice', id: '1' };
    mockServices.getScheduleOccurrences = getScheduleOccurrences;
    mockServices.getWriteOperationStatus = getWriteOperationStatus;

    getAnomalies.mockResolvedValue(ok({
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
    getRecurringSuggestions.mockResolvedValue(ok({ items: [{ id: 1, status: 'pending' }], total: 3 }));
    getRecoverableImportSessions.mockResolvedValue(ok([
        { session_id: 'imp-1', status: 'preview', session_version: 1, preview_count: 4, created_at: '2026-08-10' }
    ]));
    getScheduleOccurrences.mockResolvedValue(ok([
        { id: 11, status: 'pending' },
        { id: 12, status: 'pending' },
        { id: 13, status: 'to_match' }
    ]));
    getPendingWriteOperations.mockResolvedValue(ok(['server-write-op-0001']));
    getWriteOperationStatus.mockResolvedValue(ok({
        operationKey: 'server-write-op-0001',
        state: 'pending',
        reviewed: false,
        receipt: { method: 'POST', path: '/api/bills', statusCode: null }
    }));
});

afterEach(() => {
    if (originalLocalStorage) {
        Object.defineProperty(globalThis, 'localStorage', originalLocalStorage);
    } else {
        Reflect.deleteProperty(globalThis, 'localStorage');
    }
});

describe('useActionCenterBadgeStore', () => {
    test('counts pending occurrences across all pages and retains the last total on an incomplete refresh', async () => {
        const store = useActionCenterBadgeStore();
        const page = Array.from({ length: 50 }, (_, id) => ({ id, status: 'pending' }));
        getScheduleOccurrences.mockResolvedValueOnce(ok(page))
            .mockResolvedValueOnce(ok([{ id: 50, status: 'pending' }]));
        await store.refreshBadgeCount();
        expect(getScheduleOccurrences.mock.calls).toEqual([['pending', 0], ['pending', 50]]);
        expect(store.pendingOccurrenceCount).toBe(51);
        expect(store.totalPendingCount).toBe(58);

        getScheduleOccurrences.mockResolvedValueOnce(ok(page)).mockRejectedValueOnce(new Error('offline'));
        await store.refreshPendingOccurrenceCount();
        expect(store.pendingOccurrenceCount).toBe(51);

        getScheduleOccurrences.mockResolvedValue(ok(page));
        await store.refreshPendingOccurrenceCount();
        expect(store.pendingOccurrenceCount).toBe(51);
    });

    test('occurrence refresh rejects stale scopes and stops paging after a user switch or reset', async () => {
        const store = useActionCenterBadgeStore();
        const gate = deferred();
        getScheduleOccurrences.mockReturnValueOnce(gate.promise);
        const alice = store.refreshPendingOccurrenceCount('user:alice');
        mockUserStore.currentUserBasicInfo = { username: 'bob', id: '2' };
        gate.resolve(ok(Array.from({ length: 50 }, (_, id) => ({ id, status: 'pending' }))));
        await alice;
        expect(store.pendingOccurrenceCount).toBe(0);
        store.syncPendingOccurrenceCount(7, 'user:bob');
        store.syncPendingOccurrenceCount(50, 'user:alice');
        store.syncPendingOccurrenceCount(50, null);
        await store.refreshPendingOccurrenceCount('user:alice');
        await store.refreshPendingOccurrenceCount(null);
        expect(getScheduleOccurrences).toHaveBeenCalledTimes(1);
        expect(store.pendingOccurrenceCount).toBe(7);

        const bob = store.refreshPendingOccurrenceCount();
        store.$reset();
        await bob;
        expect(store.pendingOccurrenceCount).toBe(0);
    });

    test('panel refresh supersedes only the occurrence fetch and survives a parallel summary update', async () => {
        const store = useActionCenterBadgeStore();
        const gate = deferred();
        getScheduleOccurrences.mockReturnValueOnce(gate.promise);
        const refresh = store.refreshBadgeCount();
        await store.refreshPendingOccurrenceCount();
        gate.resolve(ok([]));
        await refresh;
        expect(store.pendingOccurrenceCount).toBe(2);
        expect(store.recurringCount).toBe(3);

        getScheduleOccurrences.mockResolvedValueOnce(ok([]));
        const panelRefresh = store.refreshPendingOccurrenceCount();
        store.syncFromActionCenterSummary({ anomalyCount: 1, recurringCount: 0, importCount: 0, writeRecoveryCount: 0 }, undefined, 'user:alice');
        await panelRefresh;
        expect(store.totalPendingCount).toBe(1);
    });

    test('computes totalPendingCount and pendingWriteRecoveryCount with per-user dismissed anomaly filtering', async () => {
        saveDismissedAnomalyKeys('user:alice', ['large_transaction:1']);
        saveDismissedAnomalyKeys('user:bob', ['duplicate_charge:2:3']);

        const store = useActionCenterBadgeStore();
        await store.refreshBadgeCount();

        // alice: 1 visible anomaly + 3 recurring + 1 import + 2 pending occurrences + 1 write recovery = 8
        expect(store.anomalyCount).toBe(1);
        expect(store.recurringCount).toBe(3);
        expect(store.importCount).toBe(1);
        expect(store.pendingOccurrenceCount).toBe(2);
        expect(store.pendingWriteRecoveryCount).toBe(1);
        expect(store.totalPendingCount).toBe(8);
        expect(store.loading).toBe(false);

        // Switching to bob applies only bob's dismissed anomalies
        store.resetActionCenterBadge();
        mockUserStore.currentUserBasicInfo = { username: 'bob', id: '2' };
        storageValues.set('ebk_user_info', JSON.stringify({ username: 'bob', id: '2' }));
        saveDismissedAnomalyKeys('user:bob', ['large_transaction:1', 'duplicate_charge:2:3']);
        await store.refreshBadgeCount();
        expect(store.anomalyCount).toBe(0);
        expect(store.totalPendingCount).toBe(7);
    });

    test('coalesces concurrent refreshBadgeCount calls into a single in-flight fetch', async () => {
        const gate = deferred();
        getAnomalies.mockReturnValueOnce(gate.promise);

        const store = useActionCenterBadgeStore();
        const first = store.refreshBadgeCount();
        const second = store.refreshBadgeCount();

        expect(store.loading).toBe(true);
        expect(getAnomalies).toHaveBeenCalledTimes(1);
        expect(getRecurringSuggestions).toHaveBeenCalledTimes(1);
        expect(getRecoverableImportSessions).toHaveBeenCalledTimes(1);
        expect(getScheduleOccurrences).toHaveBeenCalledTimes(1);
        expect(getPendingWriteOperations).toHaveBeenCalledTimes(1);

        gate.resolve(ok({ items: [], totalCount: 0, analyzedBills: 0, analyzedMonths: 6, startDate: '', endDate: '' }));
        await Promise.all([first, second]);
        expect(store.loading).toBe(false);
        expect(store.totalPendingCount).toBe(7);

        // Subsequent refresh after completion starts a new fetch
        await store.refreshBadgeCount();
        expect(getAnomalies).toHaveBeenCalledTimes(2);
    });

    test('cancels in-flight refresh on resetActionCenterBadge and $reset so previous user responses never leak', async () => {
        const userAGate = deferred();
        getAnomalies.mockReturnValueOnce(userAGate.promise);

        const store = useActionCenterBadgeStore();
        const userAFetch = store.refreshBadgeCount();
        expect(store.loading).toBe(true);

        // Logout resets state and bumps generation
        store.resetActionCenterBadge();
        expect(store.totalPendingCount).toBe(0);
        expect(store.pendingWriteRecoveryCount).toBe(0);
        expect(store.loading).toBe(false);

        // Next user logs in and resolves with zero pending items
        mockUserStore.currentUserBasicInfo = { username: 'bob', id: '2' };
        storageValues.set('ebk_user_info', JSON.stringify({ username: 'bob', id: '2' }));
        getAnomalies.mockResolvedValueOnce(ok({ items: [], totalCount: 0 }));
        getRecurringSuggestions.mockResolvedValueOnce(ok({ items: [], total: 0 }));
        getRecoverableImportSessions.mockResolvedValueOnce(ok([]));
        getScheduleOccurrences.mockResolvedValueOnce(ok([]));
        getPendingWriteOperations.mockResolvedValueOnce(ok([]));

        await store.refreshBadgeCount();
        expect(store.totalPendingCount).toBe(0);

        // User A late response resolves now and MUST be ignored
        userAGate.resolve(ok({
            items: [{ key: 'large_transaction:99', type: 'large_transaction', severity: 'error', billIds: [99], amountCents: 9999, occurredOn: '2026-08-01', category: '', counterparty: '', description: '', message: '' }],
            totalCount: 1
        }));
        await userAFetch;

        expect(store.totalPendingCount).toBe(0);
        expect(store.pendingWriteRecoveryCount).toBe(0);

        // Verify $reset() also resets counts and bumps generation
        store.syncFromActionCenterSummary({ anomalyCount: 2, recurringCount: 1, importCount: 0, writeRecoveryCount: 1 }, 3);
        expect(store.totalPendingCount).toBe(7);
        store.$reset();
        expect(store.totalPendingCount).toBe(0);
        expect(store.pendingWriteRecoveryCount).toBe(0);
        expect(store.pendingOccurrenceCount).toBe(0);
    });

    test('discards in-flight refresh if user identity switches mid-flight without explicit reset', async () => {
        const gate = deferred();
        getAnomalies.mockReturnValueOnce(gate.promise);

        const store = useActionCenterBadgeStore();
        const fetchPromise = store.refreshBadgeCount();
        mockUserStore.currentUserBasicInfo = { username: 'bob', id: '2' };

        gate.resolve(ok({ items: [{ key: 'large_transaction:1', type: 'large_transaction' }], totalCount: 1 }));
        await fetchPromise;

        expect(store.totalPendingCount).toBe(0);
    });

    test('syncFromActionCenterSummary and syncPendingOccurrenceCount update counts immediately and supersede stale refresh', async () => {
        const gate = deferred();
        getAnomalies.mockReturnValueOnce(gate.promise);

        const store = useActionCenterBadgeStore();
        const staleRefresh = store.refreshBadgeCount();

        store.syncFromActionCenterSummary({
            anomalyCount: 1,
            recurringCount: 2,
            importCount: 0,
            writeRecoveryCount: 1
        });
        store.syncPendingOccurrenceCount(3);
        expect(store.totalPendingCount).toBe(7);
        expect(store.pendingWriteRecoveryCount).toBe(1);

        // Stale background refresh resolves with higher numbers, must not overwrite synced state
        gate.resolve(ok({ items: [{ key: 'a' }, { key: 'b' }, { key: 'c' }], totalCount: 3 }));
        await staleRefresh;
        expect(store.anomalyCount).toBe(1);
        expect(store.totalPendingCount).toBe(7);

        // Dismissing anomaly decrements immediately while keeping pendingOccurrenceCount intact
        store.syncFromActionCenterSummary({
            anomalyCount: 0,
            recurringCount: 2,
            importCount: 0,
            writeRecoveryCount: 1
        });
        expect(store.totalPendingCount).toBe(6);
    });

    test('handles background errors, non-success payloads, missing optional APIs, raw anomalies, and throwing storage gracefully', async () => {
        const store = useActionCenterBadgeStore();
        const writes = jest.spyOn(writeRecovery, 'listUnknownWrites').mockImplementationOnce(() => { throw new Error('unavailable'); });
        try {
            store.syncLocalWriteRecoveryCount();
            expect(store.localWriteRecoveryCount).toBe(0);
        } finally {
            writes.mockRestore();
        }
        // Raw anomalies payload (non-normalized shape) and user fallback via getCurrentUserInfo
        mockUserStore.currentUserBasicInfo = null;
        getAnomalies.mockResolvedValueOnce(ok({
            anomalies: [{ type: 'large_transaction', billId: 7, severity: 'warning', amountCents: 1000, date: '2026-08-05' }]
        }));
        getRecurringSuggestions.mockResolvedValueOnce(fail());
        getRecoverableImportSessions.mockResolvedValueOnce(fail());
        getScheduleOccurrences.mockResolvedValueOnce(fail());
        delete mockServices.getWriteOperationStatus;
        storageValues.set('ebk_unconfirmed_writes:user:alice', JSON.stringify([
            { key: 'local-only-write-0001', owner: 'user:alice', method: 'POST', path: '/api/bills', createdAt: 1 }
        ]));

        await store.refreshBadgeCount();
        expect(store.anomalyCount).toBe(1);
        expect(store.pendingWriteRecoveryCount).toBe(1);
        expect(store.totalPendingCount).toBe(2);

        // All requests reject + optional getScheduleOccurrences absent + storage throws
        delete mockServices.getScheduleOccurrences;
        mockServices.getWriteOperationStatus = getWriteOperationStatus;
        getAnomalies.mockRejectedValueOnce(new Error('net'));
        getRecurringSuggestions.mockRejectedValueOnce(new Error('net'));
        getRecoverableImportSessions.mockRejectedValueOnce(new Error('net'));
        getPendingWriteOperations.mockRejectedValueOnce(new Error('net'));
        Object.defineProperty(globalThis, 'localStorage', {
            configurable: true,
            value: {
                getItem: () => { throw new Error('storage blocked'); },
                setItem: () => { throw new Error('storage blocked'); },
                removeItem: () => { throw new Error('storage blocked'); }
            }
        });

        await expect(store.refreshBadgeCount()).resolves.toBeUndefined();
        expect(store.loading).toBe(false);
        expect(store.pendingWriteRecoveryCount).toBe(0);

        // Also cover getScheduleOccurrences throwing and reconcileWriteOperations throwing
        mockServices.getScheduleOccurrences = getScheduleOccurrences;
        getAnomalies.mockResolvedValueOnce(fail());
        getRecurringSuggestions.mockResolvedValueOnce(ok({ items: undefined, total: -5 }));
        getRecoverableImportSessions.mockResolvedValueOnce(ok([]));
        getScheduleOccurrences.mockRejectedValueOnce(new Error('occ fail'));
        Object.defineProperty(mockServices, 'getPendingWriteOperations', {
            configurable: true,
            get: () => { throw new Error('sync throw'); }
        });
        try {
            await expect(store.refreshBadgeCount()).resolves.toBeUndefined();
        } finally {
            Object.defineProperty(mockServices, 'getPendingWriteOperations', {
                configurable: true,
                writable: true,
                value: getPendingWriteOperations
            });
        }
        expect(DISMISSED_ANOMALIES_STORAGE_PREFIX).toBe('ebk_dismissed_anomalies:');
    });

    test('rejects mismatched-scope syncFromActionCenterSummary without cancelling active user refresh', async () => {
        const bobGate = deferred();
        mockUserStore.currentUserBasicInfo = { username: 'bob', id: '2' };
        storageValues.set('ebk_user_info', JSON.stringify({ username: 'bob', id: '2' }));
        getAnomalies.mockReturnValueOnce(bobGate.promise);
        getRecurringSuggestions.mockResolvedValueOnce(ok({ items: [{ id: 1, status: 'pending' }], total: 2 }));
        getRecoverableImportSessions.mockResolvedValueOnce(ok([]));
        getScheduleOccurrences.mockResolvedValueOnce(ok([]));
        getPendingWriteOperations.mockResolvedValueOnce(ok([]));

        const store = useActionCenterBadgeStore();
        const bobRefresh = store.refreshBadgeCount();
        expect(store.loading).toBe(true);

        // Stale alice or null-scope summary must be ignored and must not cancel bob's in-flight refresh
        store.syncFromActionCenterSummary({ anomalyCount: 9, recurringCount: 9, importCount: 9, writeRecoveryCount: 9 }, 5, 'user:alice');
        store.syncFromActionCenterSummary({ anomalyCount: 9, recurringCount: 9, importCount: 9, writeRecoveryCount: 9 }, 5, null);
        expect(store.totalPendingCount).toBe(0);
        expect(store.loading).toBe(true);

        bobGate.resolve(ok({ items: [{ key: 'large_transaction:1', type: 'large_transaction' }], totalCount: 1 }));
        await bobRefresh;
        expect(store.anomalyCount).toBe(1);
        expect(store.recurringCount).toBe(2);
        expect(store.totalPendingCount).toBe(3);

        // Matching bob scope succeeds
        store.syncFromActionCenterSummary({ anomalyCount: 0, recurringCount: 2, importCount: 0, writeRecoveryCount: 0 }, undefined, 'user:bob');
        expect(store.totalPendingCount).toBe(2);
    });

    test('reconciles local unknown writes add/clear cleanly alongside non-write and server-only pending counts', async () => {
        const store = useActionCenterBadgeStore();
        // 3 anomalies + 0 store writes
        store.syncFromActionCenterSummary({ anomalyCount: 3, recurringCount: 0, importCount: 0, writeRecoveryCount: 0 }, 0, 'user:alice');
        expect(store.totalPendingCount).toBe(3);
        expect(store.pendingWriteRecoveryCount).toBe(0);

        // 1 new local unknown write fires -> total becomes 4
        store.syncLocalWriteRecoveryCount(1);
        expect(store.pendingWriteRecoveryCount).toBe(1);
        expect(store.totalPendingCount).toBe(4);

        // Clearing the local unknown write -> drops cleanly back to 3
        store.syncLocalWriteRecoveryCount(0);
        expect(store.pendingWriteRecoveryCount).toBe(0);
        expect(store.totalPendingCount).toBe(3);

        // Server-only write (1) + local write (1) via refreshBadgeCount, then clearing local write preserves server-only count
        storageValues.set('ebk_unconfirmed_writes:user:alice', JSON.stringify([
            { key: 'local-only-write-0002', owner: 'user:alice', method: 'POST', path: '/api/bills', createdAt: 1 }
        ]));
        getAnomalies.mockResolvedValueOnce(ok({ items: [], totalCount: 0 }));
        getRecurringSuggestions.mockResolvedValueOnce(ok({ items: [], total: 0 }));
        getRecoverableImportSessions.mockResolvedValueOnce(ok([]));
        getScheduleOccurrences.mockResolvedValueOnce(ok([]));
        getPendingWriteOperations.mockResolvedValueOnce(ok(['server-write-op-0001']));
        getWriteOperationStatus.mockImplementation(async (key: string) => ok({
            operationKey: key,
            state: 'pending',
            reviewed: false,
            receipt: { method: 'POST', path: '/api/bills', statusCode: null }
        }));

        await store.refreshBadgeCount();
        expect(store.serverOnlyWriteRecoveryCount).toBe(1);
        expect(store.localWriteRecoveryCount).toBe(1);
        expect(store.pendingWriteRecoveryCount).toBe(2);
        expect(store.totalPendingCount).toBe(2);

        storageValues.delete('ebk_unconfirmed_writes:user:alice');
        store.syncLocalWriteRecoveryCount();
        expect(store.localWriteRecoveryCount).toBe(0);
        expect(store.pendingWriteRecoveryCount).toBe(1);
        expect(store.totalPendingCount).toBe(1);
    });

    test('starts a fresh refresh when user switches mid-flight without resetting first', async () => {
        const aliceGate = deferred();
        getAnomalies.mockReturnValueOnce(aliceGate.promise);

        const store = useActionCenterBadgeStore();
        const aliceRefresh = store.refreshBadgeCount();

        mockUserStore.currentUserBasicInfo = { username: 'bob', id: '2' };
        storageValues.set('ebk_user_info', JSON.stringify({ username: 'bob', id: '2' }));
        getAnomalies.mockResolvedValueOnce(ok({ items: [], totalCount: 0 }));
        getRecurringSuggestions.mockResolvedValueOnce(ok({ items: [], total: 0 }));
        getRecoverableImportSessions.mockResolvedValueOnce(ok([]));
        getScheduleOccurrences.mockResolvedValueOnce(ok([]));
        getPendingWriteOperations.mockResolvedValueOnce(ok([]));

        const bobRefresh = store.refreshBadgeCount();
        expect(bobRefresh).not.toBe(aliceRefresh);
        await bobRefresh;
        expect(store.totalPendingCount).toBe(0);

        aliceGate.resolve(ok({ items: [{ key: 'large_transaction:99', type: 'large_transaction' }], totalCount: 1 }));
        await aliceRefresh;
        expect(store.totalPendingCount).toBe(0);
    });
});
