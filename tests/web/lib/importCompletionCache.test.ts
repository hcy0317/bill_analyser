import { afterEach, describe, expect, jest, test } from '@jest/globals';
import { createPinia, setActivePinia } from 'pinia';

const mockAccountsStore = { updateAccountListInvalidState: jest.fn() };
const mockTransactionsStore = {
    updateTransactionListInvalidState: jest.fn(),
    updateTransactionReconciliationStatementInvalidState: jest.fn()
};
const mockOverviewStore = { updateTransactionOverviewInvalidState: jest.fn() };
const mockStatisticsStore = { updateTransactionStatisticsInvalidState: jest.fn() };
const mockBudgetStore = { invalidateBudgetList: jest.fn() };

jest.mock('@/stores/account.ts', () => ({ useAccountsStore: () => mockAccountsStore }));
jest.mock('@/stores/transaction.ts', () => ({ useTransactionsStore: () => mockTransactionsStore }));
jest.mock('@/stores/overview.ts', () => ({ useOverviewStore: () => mockOverviewStore }));
jest.mock('@/stores/statistics.ts', () => ({ useStatisticsStore: () => mockStatisticsStore }));
jest.mock('@/stores/budget.ts', () => ({ useBudgetStore: () => mockBudgetStore }));

import { invalidateImportCompletionStores } from '@/lib/importCompletionCache.ts';

afterEach(() => {
    setActivePinia(undefined);
    mockAccountsStore.updateAccountListInvalidState.mockReset();
    mockTransactionsStore.updateTransactionListInvalidState.mockReset();
    mockTransactionsStore.updateTransactionReconciliationStatementInvalidState.mockReset();
    mockOverviewStore.updateTransactionOverviewInvalidState.mockReset();
    mockStatisticsStore.updateTransactionStatisticsInvalidState.mockReset();
    mockBudgetStore.invalidateBudgetList.mockReset();
});

describe('invalidateImportCompletionStores', () => {
    test('safely no-ops when no Pinia instance is active and no explicit stores are provided', () => {
        expect(() => invalidateImportCompletionStores()).not.toThrow();
        expect(mockAccountsStore.updateAccountListInvalidState).not.toHaveBeenCalled();
        expect(mockTransactionsStore.updateTransactionListInvalidState).not.toHaveBeenCalled();
        expect(mockTransactionsStore.updateTransactionReconciliationStatementInvalidState).not.toHaveBeenCalled();
        expect(mockOverviewStore.updateTransactionOverviewInvalidState).not.toHaveBeenCalled();
        expect(mockStatisticsStore.updateTransactionStatisticsInvalidState).not.toHaveBeenCalled();
        expect(mockBudgetStore.invalidateBudgetList).not.toHaveBeenCalled();
    });

    test('invalidates all five Pinia stores and reconciliation statement when Pinia is active', () => {
        setActivePinia(createPinia());
        invalidateImportCompletionStores();
        expect(mockAccountsStore.updateAccountListInvalidState).toHaveBeenCalledWith(true);
        expect(mockTransactionsStore.updateTransactionListInvalidState).toHaveBeenCalledWith(true);
        expect(mockTransactionsStore.updateTransactionReconciliationStatementInvalidState).toHaveBeenCalledWith(true);
        expect(mockOverviewStore.updateTransactionOverviewInvalidState).toHaveBeenCalledWith(true);
        expect(mockStatisticsStore.updateTransactionStatisticsInvalidState).toHaveBeenCalledWith(true);
        expect(mockBudgetStore.invalidateBudgetList).toHaveBeenCalledTimes(1);
    });

    test('invalidates explicitly provided stores even without an active Pinia instance', () => {
        const explicit = {
            accountsStore: { updateAccountListInvalidState: jest.fn() },
            transactionsStore: {
                updateTransactionListInvalidState: jest.fn(),
                updateTransactionReconciliationStatementInvalidState: jest.fn()
            },
            overviewStore: { updateTransactionOverviewInvalidState: jest.fn() },
            statisticsStore: { updateTransactionStatisticsInvalidState: jest.fn() },
            budgetStore: { invalidateBudgetList: jest.fn() }
        };
        invalidateImportCompletionStores(explicit);
        expect(explicit.accountsStore.updateAccountListInvalidState).toHaveBeenCalledWith(true);
        expect(explicit.transactionsStore.updateTransactionListInvalidState).toHaveBeenCalledWith(true);
        expect(explicit.transactionsStore.updateTransactionReconciliationStatementInvalidState).toHaveBeenCalledWith(true);
        expect(explicit.overviewStore.updateTransactionOverviewInvalidState).toHaveBeenCalledWith(true);
        expect(explicit.statisticsStore.updateTransactionStatisticsInvalidState).toHaveBeenCalledWith(true);
        expect(explicit.budgetStore.invalidateBudgetList).toHaveBeenCalledTimes(1);
        expect(mockAccountsStore.updateAccountListInvalidState).not.toHaveBeenCalled();
        expect(mockBudgetStore.invalidateBudgetList).not.toHaveBeenCalled();
    });

    test('tolerates explicit store sets omitting optional reconciliation invalidation and budgetStore', () => {
        const legacyExplicit = {
            accountsStore: { updateAccountListInvalidState: jest.fn() },
            transactionsStore: { updateTransactionListInvalidState: jest.fn() },
            overviewStore: { updateTransactionOverviewInvalidState: jest.fn() },
            statisticsStore: { updateTransactionStatisticsInvalidState: jest.fn() }
        };
        expect(() => invalidateImportCompletionStores(legacyExplicit)).not.toThrow();
        expect(legacyExplicit.transactionsStore.updateTransactionListInvalidState).toHaveBeenCalledWith(true);
    });
});
