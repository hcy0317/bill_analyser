import { computed, ref } from 'vue';
import { defineStore } from 'pinia';

import services from '@/lib/services.ts';
import { getCurrentUserInfo } from '@/lib/userstate.ts';
import { listUnknownWrites, reconcileWriteOperations } from '@/lib/writeRecovery.ts';
import {
    filterVisibleAnomalies,
    loadDismissedAnomalyKeys,
    normalizeActionCenterAnomalyResponse,
    normalizeRecoverableImportActions,
    resolveDismissedAnomaliesScope,
    summarizeActionCenter,
    type ActionCenterAnomaly,
    type ActionCenterSummary
} from '@/views/base/action-center/actionCenterModel.ts';
import { useUserStore } from './user.ts';

const DEFAULT_ANOMALY_MONTHS = 6;
const OCCURRENCE_PAGE_SIZE = 50;
const MAX_OCCURRENCE_PAGES = 200;

function toNonNegativeInteger(value: unknown): number {
    return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : 0;
}

function safeLocalUnknownWriteCount(): number {
    try {
        return listUnknownWrites().length;
    } catch {
        return 0;
    }
}

export const useActionCenterBadgeStore = defineStore('actionCenterBadge', () => {
    const userStore = useUserStore();

    const anomalyCount = ref<number>(0);
    const recurringCount = ref<number>(0);
    const importCount = ref<number>(0);
    const pendingOccurrenceCount = ref<number>(0);
    const pendingOccurrencesLoaded = ref(false);
    const serverOnlyWriteRecoveryCount = ref<number>(0);
    const localWriteRecoveryCount = ref<number>(0);
    const pendingWriteRecoveryCount = computed<number>(() => serverOnlyWriteRecoveryCount.value + localWriteRecoveryCount.value);
    const loading = ref<boolean>(false);

    const totalPendingCount = computed<number>(() => summarizeActionCenter({
        anomalyCount: anomalyCount.value,
        recurringCount: recurringCount.value,
        importCount: importCount.value,
        writeRecoveryCount: pendingWriteRecoveryCount.value
    }).total + pendingOccurrenceCount.value);

    let generation = 0;
    // A summary sync without occurrences must not cancel the panel’s parallel refresh.
    let occurrenceGeneration = 0;
    let inFlightPromise: Promise<void> | null = null;
    let inFlightGeneration: number | null = null;
    let inFlightUserScope: string | null = null;

    function resolveCurrentUserScope(): string | null {
        const fromStore = resolveDismissedAnomaliesScope(userStore.currentUserBasicInfo);
        if (fromStore) {
            return fromStore;
        }
        try {
            return resolveDismissedAnomaliesScope(getCurrentUserInfo());
        } catch {
            return null;
        }
    }

    function resetActionCenterBadge(): void {
        generation += 1;
        occurrenceGeneration += 1;
        inFlightPromise = null;
        inFlightGeneration = null;
        inFlightUserScope = null;
        loading.value = false;
        anomalyCount.value = 0;
        recurringCount.value = 0;
        importCount.value = 0;
        pendingOccurrenceCount.value = 0;
        pendingOccurrencesLoaded.value = false;
        serverOnlyWriteRecoveryCount.value = 0;
        localWriteRecoveryCount.value = 0;
    }

    function syncFromActionCenterSummary(
        summary: Pick<ActionCenterSummary, 'anomalyCount' | 'recurringCount' | 'importCount' | 'writeRecoveryCount'>,
        occurrenceCount?: number,
        expectedUserScope?: string | null
    ): void {
        const activeUserScope = resolveCurrentUserScope();
        if (expectedUserScope !== undefined && (expectedUserScope === null || activeUserScope === null || expectedUserScope !== activeUserScope)) {
            return;
        }
        generation += 1;
        inFlightPromise = null;
        inFlightGeneration = null;
        inFlightUserScope = null;
        loading.value = false;
        anomalyCount.value = toNonNegativeInteger(summary.anomalyCount);
        recurringCount.value = toNonNegativeInteger(summary.recurringCount);
        importCount.value = toNonNegativeInteger(summary.importCount);
        const totalWriteRecovery = toNonNegativeInteger(summary.writeRecoveryCount);
        const localCount = Math.min(totalWriteRecovery, safeLocalUnknownWriteCount());
        localWriteRecoveryCount.value = localCount;
        serverOnlyWriteRecoveryCount.value = totalWriteRecovery - localCount;
        if (occurrenceCount !== undefined) {
            syncPendingOccurrenceCount(occurrenceCount);
        }
    }

    function syncPendingOccurrenceCount(count: number, expectedUserScope?: string | null): void {
        if (expectedUserScope !== undefined && (!expectedUserScope || expectedUserScope !== resolveCurrentUserScope())) {
            return;
        }
        occurrenceGeneration += 1;
        pendingOccurrenceCount.value = toNonNegativeInteger(count);
        pendingOccurrencesLoaded.value = true;
    }

    function syncLocalWriteRecoveryCount(count?: number): void {
        localWriteRecoveryCount.value = count === undefined
            ? safeLocalUnknownWriteCount()
            : toNonNegativeInteger(count);
    }

    async function fetchAnomalies(): Promise<ActionCenterAnomaly[] | null> {
        try {
            const response = await services.getAnomalies({ months: DEFAULT_ANOMALY_MONTHS });
            if (!response?.data?.success) {
                return null;
            }
            const result = response.data.result;
            return Array.isArray(result?.items)
                ? result.items
                : normalizeActionCenterAnomalyResponse(result).items;
        } catch {
            return null;
        }
    }

    async function fetchPendingRecurringCount(): Promise<number | null> {
        try {
            const response = await services.getRecurringSuggestions({ status: 'pending', limit: 1, offset: 0 });
            if (!response?.data?.success) {
                return null;
            }
            const items = Array.isArray(response.data.result?.items)
                ? response.data.result.items.filter(item => item.status === 'pending')
                : [];
            return Math.max(toNonNegativeInteger(response.data.result?.total), items.length);
        } catch {
            return null;
        }
    }

    async function fetchRecoverableImportCount(): Promise<number | null> {
        try {
            const response = await services.getRecoverableImportSessions();
            if (!response?.data?.success) {
                return null;
            }
            return normalizeRecoverableImportActions(response.data.result).length;
        } catch {
            return null;
        }
    }

    function isCurrentOccurrenceRefresh(scope: string, token: number): boolean {
        return token === occurrenceGeneration && scope === resolveCurrentUserScope();
    }

    async function fetchTotalPendingOccurrenceCount(expectedScope: string, expectedGeneration: number): Promise<number | null> {
        const ids = new Set<number>();
        let offset = 0;
        try {
            for (let page = 0; page < MAX_OCCURRENCE_PAGES && isCurrentOccurrenceRefresh(expectedScope, expectedGeneration); page++) {
                const response = await services.getScheduleOccurrences('pending', offset);
                if (!isCurrentOccurrenceRefresh(expectedScope, expectedGeneration) || !response?.data?.success || !Array.isArray(response.data.result)) {
                    return null;
                }
                const items = response.data.result;
                for (const item of items) {
                    if (item?.status === 'pending') ids.add(item.id);
                }
                if (items.length < OCCURRENCE_PAGE_SIZE) return ids.size;
                offset += items.length;
            }
        } catch {
            return null;
        }
        // Never publish a truncated total if the endpoint keeps returning full pages.
        return null;
    }

    async function refreshPendingOccurrenceCount(expectedScope = resolveCurrentUserScope()): Promise<void> {
        if (!expectedScope || expectedScope !== resolveCurrentUserScope()) return;
        const token = ++occurrenceGeneration;
        const count = await fetchTotalPendingOccurrenceCount(expectedScope, token);
        if (count !== null && isCurrentOccurrenceRefresh(expectedScope, token)) {
            syncPendingOccurrenceCount(count);
        }
    }

    async function fetchServerOnlyWriteRecoveryCount(): Promise<number> {
        if (typeof services.getWriteOperationStatus !== 'function') {
            return 0;
        }
        try {
            const reconciled = await reconcileWriteOperations(services, { includeServerPending: true });
            return reconciled.items.filter(item => item.source === 'server').length;
        } catch {
            return 0;
        }
    }

    function refreshBadgeCount(): Promise<void> {
        const startUserScope = resolveCurrentUserScope();
        if (inFlightPromise && inFlightGeneration === generation && inFlightUserScope === startUserScope) {
            return inFlightPromise;
        }

        const token = ++generation;
        loading.value = true;

        let task: Promise<void> | null = null;
        task = (async () => {
            try {
                const [anomalies, pendingRecurring, recoverableImports, serverOnlyWriteRecovery] = await Promise.all([
                    fetchAnomalies(),
                    fetchPendingRecurringCount(),
                    fetchRecoverableImportCount(),
                    fetchServerOnlyWriteRecoveryCount(),
                    refreshPendingOccurrenceCount(startUserScope)
                ]);

                if (token !== generation) {
                    return;
                }
                const currentUserScope = resolveCurrentUserScope();
                if (currentUserScope !== startUserScope) {
                    return;
                }

                if (anomalies !== null) {
                    const dismissedKeys = loadDismissedAnomalyKeys(currentUserScope);
                    anomalyCount.value = filterVisibleAnomalies(anomalies, dismissedKeys).length;
                }
                if (pendingRecurring !== null) {
                    recurringCount.value = pendingRecurring;
                }
                if (recoverableImports !== null) {
                    importCount.value = recoverableImports;
                }
                serverOnlyWriteRecoveryCount.value = serverOnlyWriteRecovery;
                localWriteRecoveryCount.value = safeLocalUnknownWriteCount();
            } finally {
                if (inFlightPromise === task) {
                    inFlightPromise = null;
                    inFlightGeneration = null;
                    inFlightUserScope = null;
                    loading.value = false;
                }
            }
        })();

        inFlightPromise = task;
        inFlightGeneration = token;
        inFlightUserScope = startUserScope;
        return task;
    }

    return {
        anomalyCount,
        recurringCount,
        importCount,
        pendingOccurrenceCount,
        pendingOccurrencesLoaded,
        pendingWriteRecoveryCount,
        serverOnlyWriteRecoveryCount,
        localWriteRecoveryCount,
        totalPendingCount,
        loading,
        syncFromActionCenterSummary,
        syncPendingOccurrenceCount,
        refreshPendingOccurrenceCount,
        syncLocalWriteRecoveryCount,
        refreshBadgeCount,
        resetActionCenterBadge,
        $reset: resetActionCenterBadge
    };
});
