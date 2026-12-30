<template>
    <div class="finance-workspace-panel budget-forecast-panel">
        <div class="finance-summary-row budget-forecast-summary">
            <div class="finance-summary-cell">
                <span class="finance-summary-label">{{ tt('Period') }}</span>
                <span class="finance-summary-value budget-forecast-period-value finance-tabular"
                      :class="{ 'text-medium-emphasis': !currentForecast }">
                    {{ currentForecast ? `${currentForecast.periodStart} — ${currentForecast.periodEnd}` : '—' }}
                </span>
                <span class="finance-summary-sub finance-tabular">
                    {{ tt('History Periods') }}: {{ currentForecast?.historyPeriods || forecastMonthsHistory }}
                </span>
            </div>

            <div class="finance-summary-cell">
                <span class="finance-summary-label">{{ tt('Projected Total') }}</span>
                <div v-if="currentForecast" class="d-flex align-center flex-wrap ga-2">
                    <span class="finance-summary-value finance-tabular"
                          :class="{ 'text-medium-emphasis': !hasSummaryForecastTotal }">
                        {{ summaryForecastTotalText }}
                    </span>
                    <v-chip v-if="currentForecast.currency" size="small" variant="tonal" color="primary">
                        {{ currentForecast.currency }}
                    </v-chip>
                </div>
                <span v-else class="finance-summary-value finance-tabular text-medium-emphasis">—</span>
                <span v-if="currentForecast && !hasSummaryForecastTotal && rawForecastCount > 0"
                      class="finance-summary-sub text-medium-emphasis">
                    {{ tt('Mixed or unknown currency totals are not summed') }}
                </span>
            </div>

            <div class="finance-summary-cell">
                <span class="finance-summary-label">{{ tt('Forecast Strategy') }}</span>
                <span class="finance-summary-value budget-forecast-strategy-value"
                      :class="{ 'text-medium-emphasis': !currentForecast }">
                    {{ currentForecast ? tt(currentForecast.forecastStrategy === 'moving_average' ? 'Moving Average Strategy' : 'Historical Average Strategy') : '—' }}
                </span>
                <span class="finance-summary-sub finance-tabular">
                    {{ tt('Sample Periods') }}: {{ currentForecast ? (currentForecast.historyPeriods || forecastMonthsHistory) : '—' }}
                </span>
            </div>

            <div class="finance-summary-cell">
                <span class="finance-summary-label">{{ tt('Over Budget') }}</span>
                <div v-if="currentForecast" class="d-flex align-center flex-wrap ga-2">
                    <span class="finance-summary-value finance-tabular"
                          :class="forecastRiskSummary.overBudgetCount > 0 ? 'text-error' : 'text-success'">
                        {{ forecastRiskSummary.overBudgetCount }}
                    </span>
                    <v-chip size="small"
                            variant="tonal"
                            :color="forecastRiskSummary.overBudgetCount > 0 ? 'error' : 'success'"
                            class="finance-tabular">
                        {{ tt('Over Budget Count', { count: forecastRiskSummary.overBudgetCount }) }}
                    </v-chip>
                </div>
                <span v-else class="finance-summary-value finance-tabular text-medium-emphasis">—</span>
            </div>

            <div class="finance-summary-cell">
                <span class="finance-summary-label">{{ tt('Confidence') }}</span>
                <div v-if="currentForecast" class="d-flex align-center flex-wrap ga-2">
                    <span class="finance-summary-value finance-tabular"
                          :class="forecastRiskSummary.lowConfidenceCount > 0 ? 'text-warning' : undefined">
                        {{ forecastRiskSummary.lowConfidenceCount }}
                    </span>
                    <v-chip size="small"
                            variant="tonal"
                            :color="forecastRiskSummary.lowConfidenceCount > 0 ? 'warning' : 'success'"
                            class="finance-tabular">
                        {{ tt('Low Confidence Count', { count: forecastRiskSummary.lowConfidenceCount }) }}
                    </v-chip>
                </div>
                <span v-else class="finance-summary-value finance-tabular text-medium-emphasis">—</span>
                <div v-if="currentForecast && currentForecast.avgBacktestMape !== null && currentForecast.avgBacktestMape !== undefined"
                     class="finance-summary-sub d-inline-flex align-center ga-1 mt-1 budget-forecast-mape-sub">
                    <span>{{ tt('Average Backtest MAPE') }}:</span>
                    <strong class="text-primary finance-tabular">{{ currentForecast.avgBacktestMape.toFixed(2) }}%</strong>
                    <v-icon :icon="mdiInformationOutline" size="13" />
                    <v-tooltip activator="parent" location="top">
                        {{ tt('Average Backtest MAPE Hint') }}
                    </v-tooltip>
                </div>
            </div>
        </div>

        <div class="budget-forecast-table-scroll">
            <v-table class="forecast-table table-striped" density="comfortable" :hover="!forecastLoading && displayForecasts.length > 0">
                <thead>
                <tr>
                    <th class="budget-forecast-col-category">{{ tt('Category') }}</th>
                    <th class="text-end">{{ tt('Historical Average') }}</th>
                    <th class="text-end">{{ tt('Current Spent') }}</th>
                    <th class="text-end">{{ tt('Projected Total') }}</th>
                    <th class="text-end">{{ tt('Budget') }}</th>
                    <th class="text-center">{{ tt('Trend') }}</th>
                    <th class="budget-forecast-col-status">{{ tt('Status') }}</th>
                </tr>
                </thead>

                <tbody v-if="forecastLoading && displayForecasts.length === 0">
                <tr :key="itemIdx" v-for="itemIdx in [1, 2, 3, 4, 5]">
                    <td class="px-4" colspan="7">
                        <v-skeleton-loader type="text" :loading="true"></v-skeleton-loader>
                    </td>
                </tr>
                </tbody>

                <tbody v-else-if="displayForecasts.length === 0">
                <tr class="budget-forecast-empty-row">
                    <td colspan="7" class="budget-forecast-empty-cell">
                        <v-empty-state
                            class="finance-empty-stage finance-empty-stage--table budget-forecast-empty-stage"
                            :icon="mdiChartTimelineVariant"
                            :headline="emptyStateHeadline"
                            :text="emptyStateSubtitle"
                        >
                            <template #media>
                                <v-icon class="finance-empty-stage__icon" :icon="mdiChartTimelineVariant" size="40" />
                            </template>
                            <template #headline>
                                <div class="finance-empty-stage__title">{{ emptyStateHeadline }}</div>
                            </template>
                            <template #text>
                                <div class="finance-empty-stage__subtitle">{{ emptyStateSubtitle }}</div>
                            </template>
                        </v-empty-state>
                    </td>
                </tr>
                </tbody>

                <tbody v-else>
                <tr v-for="forecast in displayForecasts" :key="`${forecast.categoryName}::${forecast.currency ?? 'unknown'}`" class="text-sm">
                    <td>
                        <div class="d-flex align-center flex-wrap ga-2">
                            <span class="font-weight-medium budget-forecast-category-name text-truncate" :title="forecast.categoryName">{{ forecast.categoryName }}</span>
                            <v-chip v-if="forecast.currency" size="x-small" variant="tonal" color="primary">
                                {{ forecast.currency }}
                            </v-chip>
                            <v-chip v-else size="x-small" variant="tonal" color="warning">
                                {{ tt('Unknown Currency') }}
                            </v-chip>
                            <v-chip v-if="forecast.complete === false && forecast.currency" size="x-small" variant="tonal" color="warning">
                                {{ tt('Incomplete') }}
                            </v-chip>
                        </div>
                        <div class="text-caption text-medium-emphasis" v-if="forecast.strategyExplanation">
                            {{ forecast.strategyExplanation }}
                        </div>
                        <div class="text-caption text-medium-emphasis finance-tabular" v-if="forecast.samplePeriods !== null && forecast.samplePeriods !== undefined">
                            {{ tt('Sample Periods') }}: {{ forecast.samplePeriods }}
                        </div>
                        <div class="text-caption text-warning finance-tabular" v-if="(forecast.unknownCount ?? 0) > 0">
                            {{ tt('Unknown Currency Records') }}: {{ forecast.unknownCount }}
                        </div>
                    </td>
                    <td class="text-end finance-tabular text-no-wrap">
                        {{ formatBudgetCurrencyAmount(forecast.historicalAverageCents, forecast.currency) }}
                    </td>
                    <td class="text-end finance-tabular font-weight-medium text-no-wrap">
                        {{ formatBudgetCurrencyAmount(forecast.currentSpentCents, forecast.currency) }}
                    </td>
                    <td class="text-end finance-tabular text-no-wrap"
                        :class="forecast.projectedOverBudget === true ? 'text-error font-weight-semibold' : undefined">
                        {{ formatBudgetCurrencyAmount(forecast.projectedTotalCents, forecast.currency) }}
                    </td>
                    <td class="text-end finance-tabular text-medium-emphasis text-no-wrap">
                        {{ formatBudgetCurrencyAmount(forecast.budgetAmountCents, forecast.currency) }}
                    </td>
                    <td class="text-center">
                        <v-icon v-if="forecast.trend === 'up'" :icon="mdiTrendingUp" color="error" size="20" aria-hidden="true" />
                        <v-icon v-else-if="forecast.trend === 'down'" :icon="mdiTrendingDown" color="success" size="20" aria-hidden="true" />
                        <v-icon v-else :icon="mdiTrendingNeutral" class="text-medium-emphasis" size="20" aria-hidden="true" />
                        <span class="d-sr-only">{{ getForecastTrendLabel(forecast.trend) }}</span>
                    </td>
                    <td>
                        <div class="d-flex flex-column align-start ga-1">
                            <v-chip v-if="forecast.projectedOverBudget === true" color="error" variant="tonal" size="small">
                                {{ tt('Over Budget') }}
                            </v-chip>
                            <v-chip v-else-if="forecast.projectedOverBudget === false" color="success" variant="tonal" size="small">
                                {{ tt('On Track') }}
                            </v-chip>
                            <v-chip v-else color="warning" variant="tonal" size="small">
                                {{ tt('Incomplete') }}
                            </v-chip>
                            <span class="text-caption text-medium-emphasis finance-tabular" v-if="forecast.backtestMape !== null && forecast.backtestMape !== undefined">
                                {{ tt('Backtest MAPE') }}: {{ forecast.backtestMape.toFixed(2) }}%
                                <v-icon class="ms-1" :icon="mdiInformationOutline" size="14" />
                                <v-tooltip activator="parent" location="top">
                                    {{ tt('Backtest MAPE Hint') }}
                                </v-tooltip>
                            </span>
                            <span class="text-caption" :class="getForecastConfidenceClass(forecast.confidence)" v-if="forecast.confidence">
                                {{ tt('Confidence') }}: {{ tt(getForecastConfidenceLabel(forecast.confidence)) }}
                                <v-icon class="ms-1" :icon="mdiInformationOutline" size="14" />
                                <v-tooltip activator="parent" location="top">
                                    {{ tt('Forecast Confidence Hint') }}
                                </v-tooltip>
                            </span>
                        </div>
                    </td>
                </tr>
                </tbody>
            </v-table>
        </div>
    </div>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import { useI18n } from '@/locales/helpers.ts';
import type { BudgetForecastItem, BudgetForecastResponse } from '@/models/budget.ts';
import { formatBudgetCurrencyAmount } from '@/views/base/budgets/currencyPresentation.ts';
import {
    mdiChartTimelineVariant,
    mdiInformationOutline,
    mdiTrendingDown,
    mdiTrendingNeutral,
    mdiTrendingUp
} from '@mdi/js';

const props = defineProps<{
    forecastLoading: boolean;
    currentForecast: BudgetForecastResponse | null;
    displayForecasts: BudgetForecastItem[];
    forecastMonthsHistory: number;
    forecastRiskSummary: {
        lowConfidenceCount: number;
        overBudgetCount: number;
    };
    hasActiveFilters?: boolean;
    formatAmount?: (amount: number) => string;
    getForecastConfidenceLabel: (confidence?: 'high' | 'medium' | 'low' | null) => string;
    getForecastConfidenceClass: (confidence?: 'high' | 'medium' | 'low' | null) => string;
}>();

const { tt } = useI18n();

const rawForecastCount = computed<number>(() => props.currentForecast?.forecasts?.length ?? 0);

const hasSummaryForecastTotal = computed<boolean>(() => {
    const forecast = props.currentForecast;
    return Boolean(
        forecast
        && forecast.currency
        && forecast.complete !== false
        && forecast.totalForecastCents !== null
        && forecast.totalForecastCents !== undefined
    );
});

const summaryForecastTotalText = computed<string>(() => {
    if (!hasSummaryForecastTotal.value || !props.currentForecast) {
        return '—';
    }
    return formatBudgetCurrencyAmount(props.currentForecast.totalForecastCents ?? null, props.currentForecast.currency);
});

const isFilteredEmpty = computed<boolean>(() => (
    props.displayForecasts.length === 0 && (Boolean(props.hasActiveFilters) || rawForecastCount.value > 0)
));

const emptyStateHeadline = computed<string>(() => (
    isFilteredEmpty.value ? tt('No results') : tt('No forecast data')
));

const emptyStateSubtitle = computed<string>(() => (
    isFilteredEmpty.value
        ? (rawForecastCount.value > 0
            ? tt('Filtered Forecast Count', { visible: props.displayForecasts.length, total: rawForecastCount.value })
            : `${tt('No forecast data')} · ${tt('Clear Forecast Filters')}`)
        : tt('Create budgets and wait for execution data')
));

function getForecastTrendLabel(trend?: string | null): string {
    if (trend === 'up') {
        return tt('Trend Increasing');
    }

    if (trend === 'down') {
        return tt('Trend Decreasing');
    }

    return tt('Trend Stable');
}
</script>

<style scoped>
.budget-forecast-panel {
    min-width: 0;
}

.budget-forecast-summary {
    border-top: 1px solid rgba(var(--v-theme-on-surface), 0.08);
}

.budget-forecast-period-value {
    font-size: 1rem;
    line-height: 1.4;
    white-space: normal;
}

.budget-forecast-strategy-value {
    font-size: 1.0625rem;
    line-height: 1.35;
    white-space: normal;
}

.budget-forecast-mape-sub {
    align-self: flex-start;
}

.budget-forecast-table-scroll {
    flex: 1 1 auto;
    display: flex;
    flex-direction: column;
    width: 100%;
    overflow-x: auto;
}

.budget-forecast-empty-row {
    background-color: transparent !important;
}

.budget-forecast-empty-cell {
    padding: 0 20px !important;
    border-bottom: none !important;
}

.budget-forecast-empty-stage {
    min-height: clamp(280px, calc(var(--finance-workspace-min-height, 560px) - 240px), 640px);
    padding: 36px 24px;
}

.budget-forecast-empty-stage :deep(.v-empty-state__media) {
    margin-bottom: 0;
}

.budget-forecast-empty-stage :deep(.v-empty-state__headline) {
    font-size: inherit;
    font-weight: inherit;
    line-height: inherit;
    color: inherit;
    margin-bottom: 0;
}

.budget-forecast-empty-stage :deep(.v-empty-state__text) {
    padding: 0;
    max-width: none !important;
}

.forecast-table thead th {
    font-size: 0.75rem;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: rgba(var(--v-theme-on-surface), 0.64);
    white-space: nowrap;
}

.forecast-table tbody td {
    padding-block: 14px;
    vertical-align: middle;
}

.forecast-table .text-sm {
    font-size: 0.875rem;
}

.budget-forecast-category-name {
    max-width: 240px;
}

.budget-forecast-col-category {
    min-width: 120px;
}

.budget-forecast-col-status {
    min-width: 116px;
}

@media (max-width: 1559px) {
    .forecast-table :deep(th),
    .forecast-table :deep(td) {
        padding-inline: 10px !important;
    }
}
</style>
