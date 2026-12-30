import { getActivePinia } from 'pinia';
import { useAccountsStore } from '@/stores/account.ts';
import { useBudgetStore } from '@/stores/budget.ts';
import { useOverviewStore } from '@/stores/overview.ts';
import { useStatisticsStore } from '@/stores/statistics.ts';
import { useTransactionsStore } from '@/stores/transaction.ts';

export interface ImportCompletionStoreSet {
    accountsStore?: Pick<ReturnType<typeof useAccountsStore>, 'updateAccountListInvalidState'>;
    transactionsStore?: Pick<ReturnType<typeof useTransactionsStore>, 'updateTransactionListInvalidState'>
        & Partial<Pick<ReturnType<typeof useTransactionsStore>, 'updateTransactionReconciliationStatementInvalidState'>>;
    overviewStore?: Pick<ReturnType<typeof useOverviewStore>, 'updateTransactionOverviewInvalidState'>;
    statisticsStore?: Pick<ReturnType<typeof useStatisticsStore>, 'updateTransactionStatisticsInvalidState'>;
    budgetStore?: Pick<ReturnType<typeof useBudgetStore>, 'invalidateBudgetList'>;
}

export function invalidateImportCompletionStores(stores?: ImportCompletionStoreSet): void {
    const activePinia = getActivePinia();
    const accountsStore = stores?.accountsStore ?? (activePinia ? useAccountsStore() : null);
    const transactionsStore = stores?.transactionsStore ?? (activePinia ? useTransactionsStore() : null);
    const overviewStore = stores?.overviewStore ?? (activePinia ? useOverviewStore() : null);
    const statisticsStore = stores?.statisticsStore ?? (activePinia ? useStatisticsStore() : null);
    const budgetStore = stores?.budgetStore ?? (activePinia ? useBudgetStore() : null);

    accountsStore?.updateAccountListInvalidState(true);
    transactionsStore?.updateTransactionListInvalidState(true);
    transactionsStore?.updateTransactionReconciliationStatementInvalidState?.(true);
    overviewStore?.updateTransactionOverviewInvalidState(true);
    statisticsStore?.updateTransactionStatisticsInvalidState(true);
    budgetStore?.invalidateBudgetList();
}
