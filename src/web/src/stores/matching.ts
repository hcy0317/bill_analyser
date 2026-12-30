import { ref, computed } from 'vue';
import { defineStore } from 'pinia';

import { useBudgetStore } from './budget.ts';
import { useOverviewStore } from './overview.ts';
import { useStatisticsStore } from './statistics.ts';
import { useAccountsStore } from './account.ts';
import { useTransactionsStore } from './transaction.ts';
import { getApiErrorMessageOrDefault } from '@/lib/api_error.ts';

import type {
    BillMatchingPairDetail
} from '@/models/bill_matching.ts';
import { normalizeMatchingPairsResponse } from '@/models/bill_matching.ts';
import { matchingPairExpectedState } from '@/models/matching_relation.ts';

import services from '@/lib/services.ts';
import logger from '@/lib/logger.ts';

export const useMatchingStore = defineStore('matching', () => {
    const pairs = ref<BillMatchingPairDetail[]>([]);
    const loading = ref(false);
    const error = ref<string | null>(null);
    const pairTypeFilter = ref<string | undefined>(undefined);
    let sessionVersion = 0;

    const pairCount = computed(() => pairs.value.length);

    const pairsByType = computed(() => {
        const grouped: Record<string, BillMatchingPairDetail[]> = {};
        for (const pair of pairs.value) {
            const key = pair.pairType || 'unknown';
            if (!grouped[key]) {
                grouped[key] = [];
            }
            grouped[key].push(pair);
        }
        return grouped;
    });

    function invalidatePairDependentViews(): void {
        const transactionsStore = useTransactionsStore();
        transactionsStore.updateTransactionListInvalidState(true);
        transactionsStore.updateTransactionReconciliationStatementInvalidState(true);
        useAccountsStore().updateAccountListInvalidState(true);
        useOverviewStore().updateTransactionOverviewInvalidState(true);
        useStatisticsStore().updateTransactionStatisticsInvalidState(true);
        useBudgetStore().invalidateBudgetList();
    }

    let pairsLoadSeq = 0;

    async function loadPairs(pairType?: string): Promise<void> {
        const version = sessionVersion;
        const seq = ++pairsLoadSeq;
        loading.value = true;
        error.value = null;
        try {
            const response = await services.getMatchingPairs({ pairType });
            if (version !== sessionVersion || seq !== pairsLoadSeq) return;
            const apiData = response.data;
            if (apiData?.success && apiData.result) {
                const normalized = normalizeMatchingPairsResponse(apiData.result);
                pairs.value = normalized.pairs;
                pairTypeFilter.value = pairType;
            } else {
                error.value = 'Failed to load pairs';
            }
        } catch (err) {
            if (version !== sessionVersion || seq !== pairsLoadSeq) return;
            logger.error('Failed to load matching pairs', err);
            error.value = getApiErrorMessageOrDefault(err, 'Failed to load pairs');
        } finally {
            if (version === sessionVersion && seq === pairsLoadSeq) loading.value = false;
        }
    }

    async function deletePair(pairId: number): Promise<boolean> {
        const version = sessionVersion;
        const pair = pairs.value.find(item => item.id === pairId);
        const expected = pair && matchingPairExpectedState(pair);
        if (!expected) {
            error.value = 'Matching pair version unavailable; refresh required';
            return false;
        }
        try {
            const response = await services.deleteMatchingPair({ pairId, ...expected });
            if (version !== sessionVersion) return false;
            if (response.data?.success) {
                pairsLoadSeq += 1;
                pairs.value = pairs.value.filter(p => p.id !== pairId || p.version !== expected.expectedPairVersion ||
                    p.relation?.['groupVersion'] !== expected.expectedGroupVersion);
                invalidatePairDependentViews();
                return true;
            }
            error.value = 'Failed to delete pair';
            return false;
        } catch (err) {
            if (version !== sessionVersion) return false;
            logger.error('Failed to delete matching pair', err);
            if ((err as { response?: { status?: number } })?.response?.status === 409) {
                await loadPairs(pairTypeFilter.value);
                if (version !== sessionVersion) return false;
            }
            error.value = getApiErrorMessageOrDefault(err, 'Failed to delete pair');
            return false;
        }
    }

    async function createManualPair(
        billId: number,
        candidateBillId: number,
        pairType?: string
    ): Promise<boolean> {
        const version = sessionVersion;
        try {
            const response = await services.createManualPair({ billId, candidateBillId, pairType });
            if (version !== sessionVersion) return false;
            if (response.data?.success) {
                invalidatePairDependentViews();
                await loadPairs(pairTypeFilter.value);
                return true;
            }
            error.value = 'Failed to create pair';
            return false;
        } catch (err) {
            if (version !== sessionVersion) return false;
            logger.error('Failed to create manual pair', err);
            error.value = getApiErrorMessageOrDefault(err, 'Failed to create pair');
            return false;
        }
    }

    function $reset(): void {
        sessionVersion += 1;
        pairs.value = [];
        loading.value = false;
        error.value = null;
        pairTypeFilter.value = undefined;
    }

    return {
        pairs,
        loading,
        error,
        pairTypeFilter,
        pairCount,
        pairsByType,
        invalidatePairDependentViews,
        loadPairs,
        deletePair,
        createManualPair,
        $reset
    };
});
