<template>
    <section data-testid="mobile-budget-tools">
        <f7-list strong inset>
            <f7-list-input type="select" :label="tt('Period')" v-model:value="periodType" :disabled="writeBusy">
                <option v-for="item in periods" :key="item.value" :value="item.value">{{ tt(item.label) }}</option>
            </f7-list-input>
            <f7-list-input type="date" :label="tt('Budget Reference Date')" v-model:value="anchor" :disabled="writeBusy" />
        </f7-list>
        <f7-block>
            <f7-button :disabled="writeBusy" @click="applyPeriod">{{ tt('Apply Period') }}</f7-button>
            <p>{{ applied.startDate }} — {{ applied.endDate }}</p>
            <div class="display-flex flex-wrap justify-content-space-between">
                <f7-button v-for="item in views" :key="item.value" :fill="view === item.value" @click="selectView(item.value)">{{ tt(item.label) }}</f7-button>
            </div>
            <p v-if="error" role="alert">{{ tt(error) }}</p>
            <f7-preloader v-if="busy" :aria-label="tt('Loading')" />
            <f7-button v-if="view !== 'execution'" :disabled="busy" @click="refresh">{{ tt('Refresh') }}</f7-button>
        </f7-block>
        <template v-if="view === 'forecast'">
            <f7-list strong inset>
                <f7-list-input type="select" :label="tt('Forecast Strategy')" v-model:value="forecastStrategy" :disabled="busy" @change="refresh">
                    <option :value="BudgetForecastStrategy.HistoricalAverage">{{ tt('Historical Average Strategy') }}</option>
                    <option :value="BudgetForecastStrategy.MovingAverage">{{ tt('Moving Average Strategy') }}</option>
                </f7-list-input>
                <f7-list-input type="select" :label="tt('History Periods')" v-model:value="monthsHistory" :disabled="busy" @change="refresh">
                    <option v-for="count in [3,6,9,12]" :key="count" :value="count">{{ count }}</option>
                </f7-list-input>
            </f7-list>
            <f7-block>{{ tt('Plans and statistical forecasts are shown separately, never added together.') }}</f7-block>
            <f7-block v-if="forecast">
                <p v-if="forecast.currency && forecast.complete !== false && forecast.totalForecastCents !== null && forecast.totalForecastCents !== undefined">
                    {{ tt('Projected Total') }}: {{ formatBudgetCurrencyAmount(forecast.totalForecastCents, forecast.currency) }}
                </p>
                <p v-else-if="forecast.forecasts.length">
                    {{ tt('Projected Total') }}: — ({{ tt('Mixed or unknown currency totals are not summed') }})
                </p>
            </f7-block>
            <f7-list v-if="forecast?.forecasts.length" strong inset dividers>
                <f7-list-item
                    v-for="item in forecast?.forecasts"
                    :key="`${item.categoryName}::${item.currency ?? 'unknown'}`"
                    :title="item.currency ? `${item.categoryName} (${item.currency})` : item.categoryName"
                    :after="formatBudgetCurrencyAmount(item.projectedTotalCents, item.currency)"
                >
                    <template #footer>
                        {{ tt('Actual') }}: {{ formatBudgetCurrencyAmount(item.currentSpentCents, item.currency) }} · {{ tt('Historical Average') }}: {{ formatBudgetCurrencyAmount(item.historicalAverageCents, item.currency) }}
                        <template v-if="!item.currency || item.complete === false"> · {{ tt('Unknown Currency') }}</template>
                    </template>
                </f7-list-item>
            </f7-list>
            <f7-list v-else-if="!busy && !error" strong inset>
                <f7-list-item :title="tt('No forecast data')" />
            </f7-list>
        </template>
        <template v-if="view === 'history'">
            <f7-list v-if="history?.items.length" strong inset dividers>
                <f7-list-item v-for="item in history?.items" :key="`${item.budgetId}:${item.periodStart}:${item.id}`" :title="item.name || item.category" :after="formatBudgetCurrencyAmount(item.spentAmountCents, item.currency)">
                    <template #footer>
                        {{ item.periodStart }} — {{ item.periodEnd }} · {{ tt('Budget') }}: {{ formatBudgetCurrencyAmount(item.budgetAmountCents, item.currency) }}
                        <budget-actual-breakdown :value="item.actualBreakdown" />
                    </template>
                </f7-list-item>
            </f7-list>
            <f7-list v-else-if="!busy && !error" strong inset>
                <f7-list-item :title="tt('No budget history')" />
            </f7-list>
        </template>
        <f7-block>
            <input ref="fileInput" class="display-none" type="file" accept="application/json,.json" @change="fileChanged" />
            <p>{{ tt('Import and export apply to all budgets, not just this period.') }}</p>
            <div class="display-flex justify-content-space-between">
                <f7-button :disabled="writeBusy" @click="fileInput?.click()">{{ tt('Import Budgets') }}</f7-button>
                <f7-button :disabled="writeBusy" @click="download">{{ tt('Export Budgets') }}</f7-button>
            </div>
            <template v-if="importDraft">
                <p>{{ tt('Selected Budget Records') }}: {{ importDraft.length }}</p>
                <f7-list strong inset>
                    <f7-list-item
                        checkbox
                        :checked="overwriteExisting"
                        :title="tt('Overwrite Existing Budgets')"
                        @change="overwriteExisting = ($event.target as HTMLInputElement).checked"
                    />
                </f7-list>
                <f7-button fill :disabled="writeBusy" @click="confirmImport">{{ tt('Confirm Import') }}</f7-button>
                <f7-button :disabled="writeBusy" @click="importDraft = null">{{ tt('Cancel') }}</f7-button>
            </template>
            <template v-if="importResult">
                <p>
                    {{ tt('Imported') }}: {{ importResult.importedCount }} · {{ tt('Updated') }}: {{ importResult.updatedCount }}
                    <template v-if="(importResult.skippedCount || 0) > 0"> · {{ tt('Skipped') }}: {{ importResult.skippedCount }}</template>
                    · {{ tt('Failed') }}: {{ importResult.failedCount || 0 }}
                </p>
                <p v-for="(message,index) in importResult.errors" :key="index">{{ message }}</p>
            </template>
        </f7-block>
    </section>
</template>
<script setup lang="ts">
import { ref, watch } from 'vue';
import { useI18n } from '@/locales/helpers.ts';
import { BudgetPeriodType, BudgetForecastStrategy, type BudgetHistoryRequest, type BudgetType } from '@/models/budget.ts';
import { budgetPeriodRequest, localBudgetDate } from '@/views/base/budgets/period.ts';
import { useMobileBudgetTools } from '@/views/base/budgets/useMobileBudgetTools.ts';
import { formatBudgetCurrencyAmount } from '@/views/base/budgets/currencyPresentation.ts';
import BudgetActualBreakdown from '@/components/common/BudgetActualBreakdown.vue';
const props = defineProps<{ type: BudgetType }>();
const emit = defineEmits<{ scopeChange: [scope: BudgetHistoryRequest]; viewChange: [view: string]; imported: [] }>();
const { tt } = useI18n();
const { view, monthsHistory, forecastStrategy, busy, writeBusy, error, forecast, history, importDraft, overwriteExisting, importResult, setScope, setView, refresh, stageImport, confirmImport, exportJson } = useMobileBudgetTools(() => emit('imported'));
const periodType = ref(BudgetPeriodType.Monthly), anchor = ref(localBudgetDate());
const applied = ref(budgetPeriodRequest(periodType.value,anchor.value));
const fileInput = ref<HTMLInputElement | null>(null);
const periods = Object.values(BudgetPeriodType).map(value => ({ value, label: value[0]!.toUpperCase()+value.slice(1) }));
const views = [{value:'execution',label:'Budget Execution'},{value:'forecast',label:'Statistical Forecast'},{value:'history',label:'Budget History'}] as const;
watch(() => props.type, type => setScope({...applied.value,type}), {immediate:true});
function applyPeriod(): void {
    try { applied.value = budgetPeriodRequest(periodType.value,anchor.value); emit('scopeChange',applied.value); void setScope({...applied.value,type:props.type}); }
    catch { error.value = 'Invalid budget date'; }
}
function selectView(next: typeof view.value): void { emit('viewChange',next); void setView(next); }
async function fileChanged(event: Event): Promise<void> {
    const input = event.target as HTMLInputElement, file = input.files?.[0];
    if (!file) return;
    try { stageImport(await file.text()); }
    catch { error.value = 'Unable to read budget file'; }
    finally { input.value = ''; }
}
async function download(): Promise<void> {
    const text = await exportJson(); if (text === undefined) return;
    const url = URL.createObjectURL(new Blob([text],{type:'application/json'}));
    const link = document.createElement('a'); link.href = url; link.download = `budgets_export_${localBudgetDate()}.json`;
    try { link.click(); } finally { URL.revokeObjectURL(url); }
}
</script>
