/* eslint-disable @typescript-eslint/no-explicit-any */
import { beforeEach, describe, expect, jest, test } from '@jest/globals';
import { createPinia, setActivePinia } from 'pinia';

const mockServices = {
    getMatchingPairs: jest.fn<(...args: any[]) => Promise<any>>(),
    deleteMatchingPair: jest.fn<(...args: any[]) => Promise<any>>(),
    createManualPair: jest.fn<(...args: any[]) => Promise<any>>(),
};
const mockLoggerError = jest.fn();
const mockNormalizePairs = jest.fn((result: any) => result.normalized);

const mockInvalidateBudget = jest.fn();
const mockInvalidateStatistics = jest.fn();
const mockInvalidateOverview = jest.fn();
jest.mock('@/stores/budget.ts', () => ({ useBudgetStore: () => ({ invalidateBudgetList: mockInvalidateBudget }) }));
jest.mock('@/stores/statistics.ts', () => ({ useStatisticsStore: () => ({ updateTransactionStatisticsInvalidState: mockInvalidateStatistics }) }));
jest.mock('@/stores/overview.ts', () => ({ useOverviewStore: () => ({ updateTransactionOverviewInvalidState: mockInvalidateOverview }) }));
const mockInvalidateAccounts = jest.fn();
const mockInvalidateTransactions = jest.fn();
const mockInvalidateReconciliation = jest.fn();
jest.mock('@/stores/account.ts', () => ({ useAccountsStore: () => ({ updateAccountListInvalidState: mockInvalidateAccounts }) }));
jest.mock('@/stores/transaction.ts', () => ({ useTransactionsStore: () => ({
    updateTransactionListInvalidState: mockInvalidateTransactions,
    updateTransactionReconciliationStatementInvalidState: mockInvalidateReconciliation
}) }));

jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: mockServices }));
jest.mock('@/lib/logger.ts', () => ({ __esModule: true, default: { error: mockLoggerError } }));
jest.mock('@/models/bill_matching.ts', () => ({
    normalizeMatchingPairsResponse: (result: any) => mockNormalizePairs(result),
}));

import { useMatchingStore } from '@/stores/matching.ts';
import { getErrorMessage } from '@/views/desktop/transactions/list/dialogs/matchingError.ts';

const matchingPairs = [
    { id: 10, pairType: 'transfer' },
    { id: 11, pairType: 'transfer' },
    { id: 12, pairType: '' },
];

beforeEach(() => {
    setActivePinia(createPinia());
    jest.clearAllMocks();
    mockServices.getMatchingPairs.mockResolvedValue({
        data: { success: true, result: { normalized: { pairs: matchingPairs } } },
    });
    mockServices.deleteMatchingPair.mockResolvedValue({ data: { success: true } });
    mockServices.createManualPair.mockResolvedValue({ data: { success: true } });
});

describe('matching store production behavior', () => {
    test.each([true, false])('reset ignores late pair loads, writes and errors (success=%s)', async success => {
        const store = useMatchingStore();
        store.pairs = [{ ...matchingPairs[0], version: 2 }] as typeof store.pairs;
        if (!success) {
            const failure = new Error('previous user');
            mockServices.getMatchingPairs.mockRejectedValueOnce(failure);
            mockServices.deleteMatchingPair.mockRejectedValueOnce(failure);
            mockServices.createManualPair.mockRejectedValueOnce(failure);
        }
        const pending = Promise.all([store.loadPairs('transfer'), store.deletePair(10), store.createManualPair(1, 2)]);
        store.$reset();
        await pending;
        expect(store.pairs).toEqual([]);
        expect(store.error).toBeNull();
        expect(store.pairTypeFilter).toBeUndefined();
        expect(mockInvalidateBudget).not.toHaveBeenCalled();
        expect(mockServices.getMatchingPairs).toHaveBeenCalledTimes(1);
    });

    test('loads, normalizes, counts, and groups pairs including unknown types', async () => {
        const store = useMatchingStore();
        await store.loadPairs('transfer');
        expect(mockServices.getMatchingPairs).toHaveBeenCalledWith({ pairType: 'transfer' });
        expect(mockNormalizePairs).toHaveBeenCalled();
        expect(store.pairs).toEqual(matchingPairs);
        expect(store.pairTypeFilter).toBe('transfer');
        expect(store.pairCount).toBe(3);
        expect(store.pairsByType).toEqual({
            transfer: [matchingPairs[0], matchingPairs[1]],
            unknown: [matchingPairs[2]],
        });
        expect(store.loading).toBe(false);
    });

    test('maps unsuccessful and rejected pair loads', async () => {
        const store = useMatchingStore();
        mockServices.getMatchingPairs.mockResolvedValueOnce({ data: { success: false } });
        await store.loadPairs();
        expect(store.error).toBe('Failed to load pairs');
        mockServices.getMatchingPairs.mockRejectedValueOnce(new Error('pair load failed'));
        await store.loadPairs();
        expect(store.error).toContain('pair load failed');
        expect(mockLoggerError).toHaveBeenCalledWith('Failed to load matching pairs', expect.any(Error));
        expect(store.loading).toBe(false);
    });

    test('prefers server messages to transport errors and does not invalidate on failure', async () => {
        const store = useMatchingStore();
        const failure = Object.assign(new Error('Request failed with status code 409'), {
            isAxiosError: true, response: { data: { error: 'Pair changed' } }
        });
        expect(getErrorMessage(failure, 'fallback')).toBe('Pair changed');
        mockServices.getMatchingPairs.mockRejectedValueOnce(failure);
        await store.loadPairs();
        expect(store.error).toBe('Pair changed');
        mockServices.createManualPair.mockRejectedValueOnce(failure);
        await store.createManualPair(1, 2);
        expect(store.error).toBe('Pair changed');
        store.pairs = [{ ...matchingPairs[0], version: 1 }] as any;
        mockServices.deleteMatchingPair.mockRejectedValueOnce(failure);
        await store.deletePair(10);
        expect(store.error).toBe('Pair changed');
        expect(mockInvalidateBudget).not.toHaveBeenCalled();
    });

    test('deletes a pair on success and maps response and request failures', async () => {
        const store = useMatchingStore();
        store.pairs = matchingPairs.map(pair => ({ ...pair, version: 2 })) as any;
        expect(await store.deletePair(11)).toBe(true);
        expect(mockServices.deleteMatchingPair).toHaveBeenCalledWith({ pairId: 11, expectedPairVersion: 2 });
        expect(store.pairs.map(pair => pair.id)).toEqual([10, 12]);
        expect(mockInvalidateBudget).toHaveBeenCalledTimes(1);
        expect(mockInvalidateStatistics).toHaveBeenCalledWith(true);
        expect(mockInvalidateOverview).toHaveBeenCalledWith(true);
        expect(mockInvalidateAccounts).toHaveBeenCalledWith(true);
        expect(mockInvalidateTransactions).toHaveBeenCalledWith(true);
        expect(mockInvalidateReconciliation).toHaveBeenCalledWith(true);

        mockServices.deleteMatchingPair.mockResolvedValueOnce({ data: { success: false } });
        expect(await store.deletePair(10)).toBe(false);
        expect(store.error).toBe('Failed to delete pair');
        mockServices.deleteMatchingPair.mockRejectedValueOnce('delete failed');
        expect(await store.deletePair(10)).toBe(false);
        expect(store.error).toBe('delete failed');
        expect(mockLoggerError).toHaveBeenCalledWith('Failed to delete matching pair', 'delete failed');
    });

    test('creates a manual pair and refreshes the active pair type', async () => {
        const store = useMatchingStore();
        store.pairTypeFilter = 'transfer';
        expect(await store.createManualPair(1, 2, 'duplicate')).toBe(true);
        expect(mockServices.createManualPair).toHaveBeenCalledWith({
            billId: 1, candidateBillId: 2, pairType: 'duplicate',
        });
        expect(mockServices.getMatchingPairs).toHaveBeenCalledWith({ pairType: 'transfer' });
        expect(mockInvalidateBudget).toHaveBeenCalledTimes(1);
        expect(mockInvalidateStatistics).toHaveBeenCalledWith(true);
        expect(mockInvalidateOverview).toHaveBeenCalledWith(true);
        expect(mockInvalidateAccounts).toHaveBeenCalledWith(true);
        expect(mockInvalidateTransactions).toHaveBeenCalledWith(true);
        expect(mockInvalidateReconciliation).toHaveBeenCalledWith(true);
    });

    test('requires a displayed version and does not remove a newer pair on late clear', async () => {
        const store = useMatchingStore();
        expect(await store.deletePair(10)).toBe(false);
        expect(mockServices.deleteMatchingPair).not.toHaveBeenCalled();
        store.pairs = [{ ...matchingPairs[0], version: 2 }] as any;
        let finish!: (value: any) => void;
        mockServices.deleteMatchingPair.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
        const pending = store.deletePair(10);
        store.pairs = [{ ...matchingPairs[0], version: 4 }] as any;
        finish({ data: { success: true } });
        expect(await pending).toBe(true);
        expect(store.pairs[0]?.version).toBe(4);
        mockServices.deleteMatchingPair.mockRejectedValueOnce({ response: { status: 409 } });
        expect(await store.deletePair(10)).toBe(false);
        expect(mockServices.getMatchingPairs).toHaveBeenCalled();
    });

    test('maps unsuccessful and rejected manual-pair creation', async () => {
        const store = useMatchingStore();
        mockServices.createManualPair.mockResolvedValueOnce({ data: { success: false } });
        expect(await store.createManualPair(1, 2)).toBe(false);
        expect(store.error).toBe('Failed to create pair');
        mockServices.createManualPair.mockRejectedValueOnce('create failed');
        expect(await store.createManualPair(1, 2)).toBe(false);
        expect(store.error).toBe('create failed');
        expect(mockLoggerError).toHaveBeenCalledWith('Failed to create manual pair', 'create failed');
    });

    test('resets pairs, filters, loading, and errors', () => {
        const store = useMatchingStore();
        store.pairs = matchingPairs as any;
        store.pairTypeFilter = 'transfer';
        store.loading = true;
        store.error = 'old';
        store.$reset();
        expect(store.$state).toEqual({ pairs: [], loading: false, error: null, pairTypeFilter: undefined });
    });

    test('prevents stale in-flight loadPairs from resurrecting a deleted pair or clearing newer loading state', async () => {
        const store = useMatchingStore();
        store.pairs = [{ ...matchingPairs[0], version: 2 }] as any;
        let resolveStale!: (value: any) => void;
        mockServices.getMatchingPairs.mockReturnValueOnce(new Promise(resolve => { resolveStale = resolve; }));
        mockServices.deleteMatchingPair.mockResolvedValueOnce({ data: { success: true } });

        const staleLoad = store.loadPairs('transfer');
        expect(await store.deletePair(10)).toBe(true);
        expect(store.pairs).toEqual([]);

        resolveStale({ data: { success: true, result: { pairs: [{ id: 10, pair_type: 'transfer', left_bill_id: 1, right_bill_id: 2, source: 'manual', created_at: '2026-01-01', version: 3 }] } } });
        await staleLoad;
        expect(store.pairs).toEqual([]);
    });
});
