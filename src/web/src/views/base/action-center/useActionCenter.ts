import { computed, getCurrentScope, onScopeDispose, ref, watch, type Ref } from 'vue';

import { TemplateType } from '@/core/template.ts';
import { useActionCenterBadgeStore } from '@/stores/actionCenterBadge.ts';
import { useTransactionTemplatesStore } from '@/stores/transactionTemplate.ts';
import { useUserStore } from '@/stores/user.ts';
import { getApiErrorMessageOrDefault } from '@/lib/api_error.ts';
import services from '@/lib/services.ts';
import { getCurrentUserInfo } from '@/lib/userstate.ts';
import {
    acknowledgeWriteOperation,
    reconcileWriteOperations,
    WRITE_RECOVERY_EVENT,
    WRITE_RECOVERY_STORAGE_PREFIX,
    type WriteRecoveryItem
} from '@/lib/writeRecovery.ts';
import type { RecurringDetectResponse, RecurringSuggestion } from '@/models/recurring_suggestion.ts';
import {
    DISMISSED_ANOMALIES_STORAGE_PREFIX,
    filterVisibleAnomalies,
    loadDismissedAnomalyKeys,
    normalizeActionCenterAnomalyResponse,
    normalizeRecoverableImportActions,
    resolveDismissedAnomaliesScope,
    saveDismissedAnomalyKeys,
    type ImportAction,
    summarizeActionCenter
} from './actionCenterModel.ts';

const RECURRING_PAGE_LIMIT = 50;
type RecurringListStatus = 'pending' | 'accepted' | 'rejected';

async function loadRecurringSuggestionsByStatus(
    status: RecurringListStatus, offset: number
) {
    const response = await services.getRecurringSuggestions({
        status,
        limit: RECURRING_PAGE_LIMIT,
        offset
    });
    if (!response.data.success) {
        throw new Error('Failed to load action center');
    }

    const page = response.data.result?.items ?? [];
    const total = response.data.result?.total ?? page.length;
    return {
        items: page.filter(item => item.status === status), total,
        offset: offset + page.length,
        hasMore: page.length > 0 && offset + page.length < total
    };
}

function compareRecurringSuggestions(
    left: RecurringSuggestion,
    right: RecurringSuggestion
): number {
    return right.confidenceScore - left.confidenceScore
        || String(right.lastOccurrence ?? '').localeCompare(String(left.lastOccurrence ?? ''))
        || right.id - left.id;
}

export function useActionCenter(recurringView: Ref<'pending' | 'history'> = ref('pending')) {
    const actionCenterBadgeStore = useActionCenterBadgeStore();
    const transactionTemplatesStore = useTransactionTemplatesStore();
    const userStore = useUserStore();
    const months = ref(6);
    const loading = ref(false);
    const detecting = ref(false);
    const mutatingSuggestionId = ref<number | null>(null);
    const error = ref<string | null>(null);
    const detectResult = ref<RecurringDetectResponse | null>(null);
    const anomalyData = ref(normalizeActionCenterAnomalyResponse(null));
    function resolveUserScope(): string | null {
        const fromStore = resolveDismissedAnomaliesScope(userStore.currentUserBasicInfo);
        if (fromStore) return fromStore;
        try {
            return resolveDismissedAnomaliesScope(getCurrentUserInfo());
        } catch {
            return null;
        }
    }
    const currentUserScope = computed(() => resolveUserScope());
    const dismissedAnomalyKeys = ref<string[]>(loadDismissedAnomalyKeys(currentUserScope.value));
    const dismissedAnomalyKeySet = computed(() => new Set(dismissedAnomalyKeys.value));
    const visibleAnomalies = computed(() => filterVisibleAnomalies(anomalyData.value.items, dismissedAnomalyKeySet.value));
    const dismissedAnomalyCount = computed(() => Math.max(0, anomalyData.value.items.length - visibleAnomalies.value.length));
    const recurringSuggestions = ref<RecurringSuggestion[]>([]);
    const recurringHistory = ref<RecurringSuggestion[]>([]);
    const importActions = ref<ImportAction[]>([]);
    const writeRecoveryItems = ref<WriteRecoveryItem[]>([]);
    const reviewingWriteKey = ref<string | null>(null);
    const anomalyError = ref<string | null>(null);
    const pendingError = ref<string | null>(null);
    const importError = ref<string | null>(null);
    const writeRecoveryError = ref<string | null>(null);
    const sourcesLoaded = ref(false);
    const hasSourceErrors = computed(() => !!(anomalyError.value || pendingError.value || importError.value || writeRecoveryError.value));
    const pendingTotal = ref(0);
    const pendingHasMore = ref(false);
    const pendingLoading = ref(false);
    const historyLoaded = ref(false);
    const historyLoading = ref(false);
    const historyError = ref<string | null>(null);
    const historyTotal = ref<number | null>(null);
    const historyHasMore = ref(false);
    let pendingOffset = 0;
    let historyPages = { accepted: { offset: 0, total: 0, hasMore: true }, rejected: { offset: 0, total: 0, hasMore: true } };
    let generation = 0;
    let historyGeneration = 0;
    let writeRecoveryGeneration = 0;
    let disposed = false;
    let refreshAfterReview = false;
    let activeWriteRecoveryRefreshToken: number | null = null;
    let pendingWriteRecoveryRefresh = false;
    const scheduleTrailingWriteRecoveryRefresh = () => {
        if (!disposed && pendingWriteRecoveryRefresh && !loading.value && activeWriteRecoveryRefreshToken === null && reviewingWriteKey.value === null) {
            pendingWriteRecoveryRefresh = false;
            void refreshWriteRecovery();
        }
    };
    const handleWriteRecoveryChange = () => {
        if (disposed) return;
        if (loading.value || activeWriteRecoveryRefreshToken !== null || reviewingWriteKey.value !== null) {
            pendingWriteRecoveryRefresh = true;
            return;
        }
        void refreshWriteRecovery();
    };
    const handleWriteRecoveryStorage = (event: StorageEvent) => {
        if (event.key === null || event.key.startsWith(WRITE_RECOVERY_STORAGE_PREFIX)) {
            handleWriteRecoveryChange();
        }
        if (event.key === null || event.key.startsWith(DISMISSED_ANOMALIES_STORAGE_PREFIX)) {
            const scope = resolveUserScope();
            if (scope) {
                dismissedAnomalyKeys.value = loadDismissedAnomalyKeys(scope);
                if (sourcesLoaded.value) publishBadgeSummary(scope);
            }
        }
    };
    if (getCurrentScope()) {
        if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') {
            window.addEventListener(WRITE_RECOVERY_EVENT, handleWriteRecoveryChange);
            window.addEventListener('storage', handleWriteRecoveryStorage);
        }
        onScopeDispose(() => {
            disposed = true;
            generation++;
            historyGeneration++;
            writeRecoveryGeneration++;
            activeWriteRecoveryRefreshToken = null;
            pendingWriteRecoveryRefresh = false;
            refreshAfterReview = false;
            if (typeof window !== 'undefined' && typeof window.removeEventListener === 'function') {
                window.removeEventListener(WRITE_RECOVERY_EVENT, handleWriteRecoveryChange);
                window.removeEventListener('storage', handleWriteRecoveryStorage);
            }
        });
    }
    const current = (token: number, expectedScope: string | null) =>
        !disposed && token === generation && resolveUserScope() === expectedScope;
    const merge = (items: RecurringSuggestion[]) => [...new Map(items.map(item => [item.id, item])).values()];

    function resetHistory(): void {
        historyGeneration++;
        historyPages = { accepted: { offset: 0, total: 0, hasMore: true }, rejected: { offset: 0, total: 0, hasMore: true } };
        recurringHistory.value = [];
        historyLoaded.value = false;
        historyLoading.value = false;
        historyError.value = null;
        historyTotal.value = null;
        historyHasMore.value = false;
    }

    function resetForUserScopeChange(scope: string | null): void {
        generation++;
        writeRecoveryGeneration++;
        activeWriteRecoveryRefreshToken = null;
        pendingWriteRecoveryRefresh = false;
        refreshAfterReview = false;
        loading.value = false;
        detecting.value = false;
        mutatingSuggestionId.value = null;
        reviewingWriteKey.value = null;
        error.value = null;
        detectResult.value = null;
        anomalyData.value = normalizeActionCenterAnomalyResponse(null);
        dismissedAnomalyKeys.value = loadDismissedAnomalyKeys(scope);
        recurringSuggestions.value = [];
        pendingOffset = 0;
        pendingTotal.value = 0;
        pendingHasMore.value = false;
        pendingLoading.value = false;
        resetHistory();
        importActions.value = [];
        writeRecoveryItems.value = [];
        anomalyError.value = null;
        pendingError.value = null;
        importError.value = null;
        writeRecoveryError.value = null;
        sourcesLoaded.value = false;
    }

    async function loadHistory(): Promise<boolean> {
        if (disposed || historyLoading.value || (historyLoaded.value && !historyHasMore.value)) return false;
        const token = historyGeneration;
        const expectedScope = resolveUserScope();
        const isHistoryCurrent = () => !disposed && token === historyGeneration && resolveUserScope() === expectedScope;
        historyLoading.value = true;
        historyError.value = null;
        try {
            const pages = await Promise.all((['accepted', 'rejected'] as const).map(async status => ({
                status, page: historyPages[status].hasMore
                    ? await loadRecurringSuggestionsByStatus(status, historyPages[status].offset) : null
            })));
            if (!isHistoryCurrent()) return false;
            for (const { status, page } of pages) {
                if (!page) continue;
                historyPages[status] = page;
                recurringHistory.value = merge([...recurringHistory.value, ...page.items]);
            }
            recurringHistory.value.sort(compareRecurringSuggestions);
            historyTotal.value = historyPages.accepted.total + historyPages.rejected.total;
            historyHasMore.value = historyPages.accepted.hasMore || historyPages.rejected.hasMore;
            historyLoaded.value = true;
            return true;
        } catch (loadError) {
            if (isHistoryCurrent()) historyError.value = getApiErrorMessageOrDefault(loadError, 'Failed to load action center');
            return false;
        } finally {
            if (isHistoryCurrent()) historyLoading.value = false;
        }
    }

    async function loadMorePending(): Promise<boolean> {
        if (disposed || loading.value || pendingLoading.value || mutatingSuggestionId.value !== null || !pendingHasMore.value) return false;
        const token = generation;
        const expectedScope = resolveUserScope();
        pendingLoading.value = true;
        error.value = null;
        try {
            const page = await loadRecurringSuggestionsByStatus('pending', pendingOffset);
            if (!current(token, expectedScope)) return false;
            recurringSuggestions.value = merge([...recurringSuggestions.value, ...page.items]);
            pendingOffset = page.offset;
            pendingTotal.value = page.total;
            pendingHasMore.value = page.hasMore;
            publishBadgeSummary(expectedScope);
            return true;
        } catch (loadError) {
            if (current(token, expectedScope)) error.value = getApiErrorMessageOrDefault(loadError, 'Failed to load action center');
            return false;
        } finally {
            if (current(token, expectedScope)) pendingLoading.value = false;
        }
    }
    watch(recurringView, value => {
        if (value === 'history' && !historyLoaded.value) void loadHistory();
    });
    watch(currentUserScope, scope => {
        resetForUserScopeChange(scope);
    }, { flush: 'sync' });

    const summary = computed(() => summarizeActionCenter({
        anomalyCount: visibleAnomalies.value.length,
        recurringCount: Math.max(pendingTotal.value, recurringSuggestions.value.length),
        importCount: importActions.value.length,
        writeRecoveryCount: writeRecoveryItems.value.length
    }));

    function publishBadgeSummary(expectedScope?: string | null): void {
        const activeScope = resolveUserScope();
        if (disposed || activeScope === null || (expectedScope !== undefined && expectedScope !== activeScope)) {
            return;
        }
        actionCenterBadgeStore.syncFromActionCenterSummary(summary.value, undefined, activeScope);
    }

    function dismissAnomaly(key: string): void {
        if (disposed) return;
        const normalizedKey = typeof key === 'string' ? key.trim() : '';
        if (!normalizedKey) return;
        dismissedAnomalyKeys.value = saveDismissedAnomalyKeys(
            resolveUserScope(),
            [...dismissedAnomalyKeys.value, normalizedKey]
        );
        if (sourcesLoaded.value) publishBadgeSummary();
    }

    function restoreDismissedAnomalies(): void {
        if (disposed) return;
        dismissedAnomalyKeys.value = saveDismissedAnomalyKeys(resolveUserScope(), []);
        if (sourcesLoaded.value) publishBadgeSummary();
    }

    async function refreshWriteRecovery(expectedScope: string | null = resolveUserScope()): Promise<boolean> {
        if (typeof services.getWriteOperationStatus !== 'function') {
            return true;
        }
        const wrToken = ++writeRecoveryGeneration;
        activeWriteRecoveryRefreshToken = wrToken;
        const isWriteRecoveryCurrent = () => !disposed && wrToken === writeRecoveryGeneration && resolveUserScope() === expectedScope;
        try {
            const reconciled = await reconcileWriteOperations(services, { includeServerPending: true });
            if (!isWriteRecoveryCurrent()) return false;
            writeRecoveryItems.value = reconciled.items;
            if (sourcesLoaded.value) publishBadgeSummary(expectedScope);
            if (reconciled.hadError) {
                writeRecoveryError.value = reconciled.errorMessage ?? 'Failed to check write receipt status';
                return false;
            }
            writeRecoveryError.value = null;
            return true;
        } catch (loadError) {
            if (isWriteRecoveryCurrent()) {
                writeRecoveryError.value = getApiErrorMessageOrDefault(loadError, 'Failed to load pending write receipts');
            }
            return false;
        } finally {
            if (activeWriteRecoveryRefreshToken === wrToken) {
                activeWriteRecoveryRefreshToken = null;
            }
            if (isWriteRecoveryCurrent()) {
                scheduleTrailingWriteRecoveryRefresh();
            }
        }
    }

    async function confirmWriteRecovery(key: string): Promise<boolean> {
        if (disposed || reviewingWriteKey.value !== null) return false;
        const item = writeRecoveryItems.value.find(candidate => candidate.key === key);
        if (!item) return false;
        const token = generation;
        const expectedScope = resolveUserScope();
        const wrToken = ++writeRecoveryGeneration;
        activeWriteRecoveryRefreshToken = null;
        reviewingWriteKey.value = key;
        error.value = null;
        const isConfirmCurrent = () => !disposed && token === generation && wrToken === writeRecoveryGeneration && resolveUserScope() === expectedScope;
        try {
            await acknowledgeWriteOperation(item, services);
            if (!isConfirmCurrent()) return false;
            writeRecoveryGeneration += 1;
            writeRecoveryItems.value = writeRecoveryItems.value.filter(candidate => candidate.key !== key);
            publishBadgeSummary(expectedScope);
            return true;
        } catch (confirmError) {
            if (isConfirmCurrent()) {
                error.value = getApiErrorMessageOrDefault(confirmError, 'Failed to confirm write receipt');
            }
            return false;
        } finally {
            if (!disposed && resolveUserScope() === expectedScope && reviewingWriteKey.value === key) {
                reviewingWriteKey.value = null;
                scheduleTrailingWriteRecoveryRefresh();
            }
        }
    }

    async function refreshPending(token: number, expectedScope: string | null): Promise<boolean> {
        pendingLoading.value = true;
        pendingError.value = null;
        try {
            const pending = await loadRecurringSuggestionsByStatus('pending', 0);
            if (!current(token, expectedScope)) return false;
            recurringSuggestions.value = merge(pending.items);
            pendingTotal.value = pending.total;
            pendingOffset = pending.offset;
            pendingHasMore.value = pending.hasMore;
            return true;
        } catch (loadError) {
            if (current(token, expectedScope)) pendingError.value = getApiErrorMessageOrDefault(loadError, 'Failed to load action center');
            return false;
        } finally {
            if (current(token, expectedScope)) pendingLoading.value = false;
        }
    }

    async function load(): Promise<boolean> {
        if (disposed) return false;
        if (mutatingSuggestionId.value !== null) {
            refreshAfterReview = true;
            return false;
        }
        const token = ++generation;
        const expectedScope = resolveUserScope();
        loading.value = true;
        pendingLoading.value = false;
        error.value = null;
        resetHistory();
        if (recurringView.value === 'history') void loadHistory();
        anomalyError.value = null;
        importError.value = null;
        if (expectedScope) {
            dismissedAnomalyKeys.value = loadDismissedAnomalyKeys(expectedScope);
        }
        const results = await Promise.all([
            refreshWriteRecovery(expectedScope),
            refreshPending(token, expectedScope),
            (async () => {
                try {
                    const response = await services.getAnomalies({ months: months.value });
                    if (!current(token, expectedScope)) return false;
                    if (!response.data.success) throw new Error('Failed to load action center');
                    anomalyData.value = response.data.result ?? normalizeActionCenterAnomalyResponse(null);
                    return true;
                } catch (loadError) {
                    if (current(token, expectedScope)) anomalyError.value = getApiErrorMessageOrDefault(loadError, 'Failed to load action center');
                    return false;
                }
            })(),
            (async () => {
                try {
                    const response = await services.getRecoverableImportSessions();
                    if (!current(token, expectedScope)) return false;
                    if (!response.data.success) throw new Error('Failed to load action center');
                    importActions.value = normalizeRecoverableImportActions(response.data.result);
                    return true;
                } catch (loadError) {
                    if (current(token, expectedScope)) importError.value = getApiErrorMessageOrDefault(loadError, 'Failed to load action center');
                    return false;
                }
            })()
        ]);
        if (!current(token, expectedScope)) return false;
        loading.value = false;
        sourcesLoaded.value = true;
        publishBadgeSummary(expectedScope);
        scheduleTrailingWriteRecoveryRefresh();
        return results.every(Boolean);
    }

    async function detectRecurring(): Promise<boolean> {
        if (disposed || detecting.value || mutatingSuggestionId.value !== null) return false;
        const token = generation;
        const expectedScope = resolveUserScope();
        detecting.value = true;
        error.value = null;
        try {
            const response = await services.detectRecurringPatterns();
            if (!current(token, expectedScope)) return false;
            if (!response.data.success || !response.data.result) {
                throw new Error('Failed to discover recurring patterns');
            }
            detectResult.value = response.data.result;
            await load();
            return true;
        } catch (detectError) {
            if (current(token, expectedScope)) error.value = getApiErrorMessageOrDefault(detectError, 'Failed to discover recurring patterns');
            return false;
        } finally {
            if (!disposed && resolveUserScope() === expectedScope) detecting.value = false;
        }
    }

    async function updateRecurring(id: number, action: 'accept' | 'reject'): Promise<boolean> {
        if (disposed || loading.value || pendingLoading.value || detecting.value || mutatingSuggestionId.value !== null) return false;
        const token = generation;
        const expectedScope = resolveUserScope();
        mutatingSuggestionId.value = id;
        error.value = null;
        try {
            const response = action === 'accept'
                ? await services.acceptRecurringSuggestion({ suggestionId: id })
                : await services.rejectRecurringSuggestion({ suggestionId: id });
            if (action === 'accept' && response.data.success && resolveUserScope() === expectedScope) {
                transactionTemplatesStore.updateTransactionTemplateListInvalidState(TemplateType.Schedule.type, true);
            }
            if (!current(token, expectedScope)) return false;
            if (!response.data.success) {
                throw new Error('Failed to update recurring suggestion');
            }
            resetHistory();
            const refreshed = await refreshPending(token, expectedScope);
            if (!current(token, expectedScope)) return false;
            if (refreshed) publishBadgeSummary(expectedScope);
            if (recurringView.value === 'history') void loadHistory();
            return true;
        } catch (mutationError) {
            if (!current(token, expectedScope)) return false;
            error.value = getApiErrorMessageOrDefault(mutationError, 'Failed to update recurring suggestion');
            const status = (mutationError as { response?: { status?: number } })?.response?.status;
            if (status === 404 || status === 409) {
                resetHistory();
                const refreshed = await refreshPending(token, expectedScope);
                if (!current(token, expectedScope)) return false;
                if (refreshed) publishBadgeSummary(expectedScope);
                if (recurringView.value === 'history') void loadHistory();
            }
            return false;
        } finally {
            if (current(token, expectedScope)) {
                mutatingSuggestionId.value = null;
                if (refreshAfterReview) {
                    refreshAfterReview = false;
                    void load();
                }
            }
        }
    }

    return {
        months,
        loading,
        detecting,
        mutatingSuggestionId,
        error,
        detectResult,
        anomalyData,
        visibleAnomalies,
        dismissedAnomalyCount,
        dismissAnomaly,
        restoreDismissedAnomalies,
        recurringSuggestions,
        recurringHistory,
        importActions, writeRecoveryItems, reviewingWriteKey,
        anomalyError, pendingError, importError, writeRecoveryError, sourcesLoaded, hasSourceErrors,
        pendingTotal, pendingHasMore, pendingLoading,
        historyLoaded, historyLoading, historyError, historyTotal, historyHasMore,
        loadMorePending, loadHistory,
        summary,
        load,
        detectRecurring,
        acceptRecurring: (id: number) => updateRecurring(id, 'accept'),
        rejectRecurring: (id: number) => updateRecurring(id, 'reject'),
        confirmWriteRecovery
    };
}
