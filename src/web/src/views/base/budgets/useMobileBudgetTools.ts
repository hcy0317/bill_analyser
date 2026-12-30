import { ref, unref, watch, getCurrentScope, onScopeDispose } from 'vue';
import { useBudgetStore } from '@/stores/budget.ts';
import { DEFAULT_BUDGET_FORECAST_HISTORY_PERIODS } from '@/config/budget.ts';
import { BudgetForecastStrategy, type BudgetHistoryRequest, type BudgetForecastResponse, type BudgetHistoryResponse } from '@/models/budget.ts';

export function useMobileBudgetTools(onImported: () => void = () => undefined) {
    const store = useBudgetStore();
    const view = ref<'execution' | 'forecast' | 'history'>('execution');
    const monthsHistory = ref(DEFAULT_BUDGET_FORECAST_HISTORY_PERIODS), forecastStrategy = ref(BudgetForecastStrategy.HistoricalAverage);
    const busy = ref(false), writeBusy = ref(false), error = ref('');
    const forecast = ref<BudgetForecastResponse | null>(null), history = ref<BudgetHistoryResponse | null>(null);
    const importDraft = ref<unknown[] | null>(null);
    const overwriteExisting = ref<boolean>(false);
    const importResult = ref<{ importedCount: number; updatedCount: number; skippedCount?: number; failedCount?: number; errors?: string[] } | null>(null);
    let scope: BudgetHistoryRequest = {}, generation = 0, disposed = false;
    function getInvalidationEpoch(): number {
        return unref(store.budgetInvalidationEpoch) ?? 0;
    }
    function handleInvalidation(): void {
        generation++;
        forecast.value = null;
        history.value = null;
        busy.value = false;
        if (!disposed && view.value !== 'execution') {
            void refresh();
        }
    }
    const stopEpochWatch = watch(getInvalidationEpoch, () => { handleInvalidation(); }, { flush: 'sync' });
    if (getCurrentScope()) onScopeDispose(() => { disposed = true; generation++; stopEpochWatch(); });
    async function refresh(): Promise<void> {
        if (disposed || view.value === 'execution') return;
        const token = ++generation, epoch = getInvalidationEpoch(), target = view.value, request = { ...scope };
        const isCurrent = (): boolean => !disposed && token === generation && epoch === getInvalidationEpoch();
        busy.value = true; error.value = '';
        try {
            if (target === 'forecast') {
                const result = await store.loadBudgetForecast({ ...request, monthsHistory: monthsHistory.value, forecastStrategy: forecastStrategy.value });
                if (isCurrent()) forecast.value = result;
            } else {
                const result = await store.loadBudgetHistory(request);
                if (isCurrent()) history.value = result;
            }
        } catch { if (isCurrent()) error.value = 'Unable to load budget insights. Retry this view.'; }
        finally { if (isCurrent()) busy.value = false; }
    }
    async function setScope(request: BudgetHistoryRequest): Promise<void> {
        generation++; scope = { ...request }; forecast.value = null; history.value = null; busy.value = false;
        await refresh();
    }
    async function setView(next: typeof view.value): Promise<void> {
        generation++; view.value = next; busy.value = false; error.value = ''; await refresh();
    }
    function stageImport(text: string): void {
        if (writeBusy.value || disposed) return;
        importDraft.value = null; importResult.value = null; overwriteExisting.value = false; error.value = '';
        try {
            const value: unknown = JSON.parse(text);
            if (!Array.isArray(value) || !value.length || value.some(row => !row || typeof row !== 'object' || Array.isArray(row))) throw new Error('Invalid import');
            importDraft.value = value;
        } catch { error.value = 'Select a valid budget JSON array'; }
    }
    async function confirmImport(): Promise<void> {
        if (disposed || writeBusy.value || !importDraft.value) return;
        writeBusy.value = true; error.value = '';
        const epochBefore = getInvalidationEpoch();
        try {
            const result = await store.importBudgets({ budgets: importDraft.value, overwriteExisting: overwriteExisting.value });
            if (disposed) return;
            importResult.value = result; importDraft.value = null;
            if (getInvalidationEpoch() === epochBefore) {
                handleInvalidation();
            }
            await onImported();
        } catch { if (!disposed) error.value = 'Budget import failed. Your selected data is kept for retry.'; }
        finally { if (!disposed) writeBusy.value = false; }
    }
    async function exportJson(): Promise<string | undefined> {
        if (disposed || writeBusy.value) return;
        writeBusy.value = true; error.value = '';
        try {
            const result = await store.exportBudgets();
            if (!Array.isArray(result.budgets)) throw new Error('Invalid export');
            if (!disposed) return JSON.stringify(result.budgets, null, 2);
        } catch { if (!disposed) error.value = 'Unable to export budgets'; }
        finally { if (!disposed) writeBusy.value = false; }
        return undefined;
    }
    return { view, monthsHistory, forecastStrategy, busy, writeBusy, error, forecast, history, importDraft, overwriteExisting, importResult, refresh, setScope, setView, stageImport, confirmImport, exportJson };
}
