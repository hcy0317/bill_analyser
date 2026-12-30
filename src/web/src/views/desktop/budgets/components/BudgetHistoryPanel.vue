<template>
    <v-card-text class="finance-workspace-panel budget-history-body">
        <div v-if="loading && (!isHistoricalHistoryReady || historicalLegendGroups.length === 0)" class="py-10 flex-grow-1 d-flex flex-column align-center justify-center budget-history-loading-placeholder">
            <v-progress-linear indeterminate color="primary" class="budget-history-loading-bar mb-2" />
            <span class="text-caption text-medium-emphasis">{{ tt('Loading') }}...</span>
        </div>

        <div v-else-if="canShowHistoricalBudgetPanel" class="budget-history-panel">
            <div v-if="visibleHistoricalBudgetGroups.length > 0"
                 class="finance-summary-row finance-summary-row--bordered budget-history-summary">
                <div class="finance-summary-cell">
                    <span class="finance-summary-label">{{ tt('Periods') }}</span>
                    <span class="finance-summary-value finance-tabular">{{ historicalSummary.periodCount }}</span>
                    <span class="finance-summary-sub finance-tabular">{{ tt('Items') }}: {{ historicalSummary.totalItemCount }}</span>
                </div>

                <div class="finance-summary-cell">
                    <span class="finance-summary-label">{{ tt('Total Budget') }}</span>
                    <span class="finance-summary-value finance-tabular">
                        {{ formatAmount(historicalSummary.totalBudgetCents / 100) }}
                    </span>
                    <span class="finance-summary-sub finance-tabular">
                        {{ tt('Remaining Budget') }}:
                        <span :class="{ 'text-error': historicalSummary.remainingCents < 0 }">
                            {{ formatAmount(historicalSummary.remainingCents / 100) }}
                        </span>
                    </span>
                </div>

                <div class="finance-summary-cell">
                    <span class="finance-summary-label">{{ tt('Total Spent') }}</span>
                    <span class="finance-summary-value finance-tabular"
                          :class="historicalSummary.executionRate !== null && historicalSummary.executionRate >= 100 ? 'text-error' : 'text-expense'">
                        {{ formatAmount(historicalSummary.totalSpentCents / 100) }}
                    </span>
                    <span class="finance-summary-sub">{{ tt('Historical Summary') }}</span>
                </div>

                <div class="finance-summary-cell">
                    <span class="finance-summary-label">{{ tt('Average Execution Rate') }}</span>
                    <span class="finance-summary-value finance-tabular"
                          :class="historicalSummary.executionRate !== null ? getExecutionRateColorClass(historicalSummary.executionRate) : undefined">
                        {{ historicalSummary.executionRate !== null ? `${historicalSummary.executionRate.toFixed(1)}%` : '—' }}
                    </span>
                    <span class="finance-summary-sub finance-tabular">
                        {{ historicalSummary.executionRate !== null ? `${formatAmount(historicalSummary.totalSpentCents / 100)} / ${formatAmount(historicalSummary.totalBudgetCents / 100)}` : tt('Historical Summary') }}
                    </span>
                </div>

                <v-progress-linear
                    v-if="historicalSummary.executionRate !== null"
                    class="budget-history-summary-progress"
                    :model-value="Math.min(historicalSummary.executionRate, 100)"
                    :color="getProgressColorByRate(historicalSummary.executionRate)"
                    :height="3"
                />
            </div>

            <section class="budget-history-stage-section">
                <div class="budget-history-stage-header">
                    <div class="d-flex align-center flex-wrap ga-2">
                        <span class="text-subtitle-1 font-weight-medium">{{ tt('Historical Summary') }}</span>
                        <v-chip v-if="selectedHistoricalPeriodKey"
                                size="small"
                                color="primary"
                                variant="tonal"
                                closable
                                @click:close="$emit('clearSelectedPeriod')">
                            {{ selectedHistoricalPeriodKey }}
                        </v-chip>
                    </div>
                </div>

                <v-row align="center" class="budget-history-stage">
                    <v-col cols="12" :lg="historicalLegendGroups.length > 0 ? 7 : 12" class="budget-history-stage__chart">
                        <div class="budget-history-chart-shell">
                            <v-chart
                                v-if="historicalChartModel.primaryBands.length > 0"
                                :key="historicalChartRenderKey"
                                ref="historicalChartRef"
                                autoresize
                                class="budget-history-chart"
                                :option="historicalChartOptions"
                                :update-options="historicalChartUpdateOptions"
                            />

                            <div v-else class="d-flex align-center justify-center budget-history-chart budget-history-empty-state">
                                <span class="text-medium-emphasis">{{ tt('All categories hidden') }}</span>
                            </div>
                        </div>
                    </v-col>

                    <v-col v-if="historicalLegendGroups.length > 0" cols="12" lg="5" class="budget-history-stage__legend">
                        <div class="budget-history-legend-panel">
                            <div class="budget-history-legend-panel__header">
                                <span class="budget-history-legend-panel__title">{{ tt('Filter Categories') }}</span>
                                <span class="budget-history-legend-panel__count finance-tabular">
                                    {{ selectedLegendGroupCount }}/{{ historicalLegendGroups.length }}
                                </span>
                            </div>
                            <div class="budget-history-legend-panel__body">
                                <budget-history-legend
                                    :legend-groups="historicalLegendGroups"
                                    :historical-budget-level="historicalBudgetLevel"
                                    sidebar
                                    @toggle-primary="$emit('toggleHistoricalPrimaryLegend', $event)"
                                    @toggle-secondary="$emit('toggleHistoricalSecondaryLegend', $event)"
                                />
                            </div>
                        </div>
                    </v-col>
                </v-row>
            </section>

            <budget-history-period-groups
                :historical-budget-groups="historicalBudgetGroups"
                :visible-historical-budget-groups="visibleHistoricalBudgetGroups"
                :selected-historical-period-key="selectedHistoricalPeriodKey"
                :are-all-historical-groups-expanded="areAllHistoricalGroupsExpanded"
                :historical-expanded-group-keys="historicalExpandedGroupKeys"
                :is-dark-mode="isDarkMode"
                :format-amount="formatAmount"
                :get-execution-rate-color-class="getExecutionRateColorClass"
                :get-execution-rate-text-class="getExecutionRateTextClass"
                :get-progress-color-by-rate="getProgressColorByRate"
                :is-historical-primary-collapsed="isHistoricalPrimaryCollapsed"
                @update:historical-expanded-group-keys="$emit('update:historicalExpandedGroupKeys', $event)"
                @clear-selected-period="$emit('clearSelectedPeriod')"
                @toggle-all-historical-groups="$emit('toggleAllHistoricalGroups')"
                @toggle-historical-period-focus="$emit('toggleHistoricalPeriodFocus', $event)"
                @toggle-historical-primary-legend="$emit('toggleHistoricalPrimaryLegend', $event)"
                @toggle-historical-secondary-legend="$emit('toggleHistoricalSecondaryLegend', $event)"
                @toggle-historical-primary-collapse="(groupKey, row) => $emit('toggleHistoricalPrimaryCollapse', groupKey, row)"
            />
        </div>

        <div v-else class="finance-workspace-panel budget-history-empty-panel">
            <div class="finance-summary-row finance-summary-row--bordered budget-history-summary">
                <div class="finance-summary-cell">
                    <span class="finance-summary-label">{{ tt('Periods') }}</span>
                    <span class="finance-summary-value finance-tabular text-medium-emphasis">—</span>
                    <span class="finance-summary-sub">{{ tt('Historical Summary') }}</span>
                </div>

                <div class="finance-summary-cell">
                    <span class="finance-summary-label">{{ tt('Total Budget') }}</span>
                    <span class="finance-summary-value finance-tabular text-medium-emphasis">—</span>
                    <span class="finance-summary-sub">{{ tt('Remaining Budget') }}: —</span>
                </div>

                <div class="finance-summary-cell">
                    <span class="finance-summary-label">{{ tt('Total Spent') }}</span>
                    <span class="finance-summary-value finance-tabular text-medium-emphasis">—</span>
                    <span class="finance-summary-sub">{{ tt('Historical Summary') }}</span>
                </div>

                <div class="finance-summary-cell">
                    <span class="finance-summary-label">{{ tt('Average Execution Rate') }}</span>
                    <span class="finance-summary-value finance-tabular text-medium-emphasis">—</span>
                    <span class="finance-summary-sub">{{ tt('Historical Summary') }}</span>
                </div>
            </div>

            <div class="finance-empty-stage budget-history-empty-stage">
                <v-icon class="finance-empty-stage__icon" :icon="mdiChartBoxOutline" size="40" />
                <div class="finance-empty-stage__title">{{ emptyStateTitle }}</div>
                <div class="finance-empty-stage__subtitle">{{ emptyStateSubtitle }}</div>
            </div>
        </div>
    </v-card-text>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue';
import { useI18n } from '@/locales/helpers.ts';
import type {
    HistoricalBudgetCategoryRow,
    HistoricalBudgetPeriodGroup
} from '../historyGrouping.ts';
import type {
    HistoricalLegendGroup,
    HistoricalPolarChartModel
} from '../historyPolarChart.ts';
import type { HistoricalBudgetLevel } from '../budgetPageTypes.ts';
import BudgetHistoryLegend from './BudgetHistoryLegend.vue';
import BudgetHistoryPeriodGroups from './BudgetHistoryPeriodGroups.vue';
import { mdiChartBoxOutline } from '@mdi/js';

interface ResizableChartComponent {
    resize?: () => void;
    chart?: {
        resize?: () => void;
    };
}

const props = defineProps<{
    loading: boolean;
    hasActiveFilters?: boolean;
    isHistoricalHistoryReady: boolean;
    canShowHistoricalBudgetPanel: boolean;
    historicalChartModel: HistoricalPolarChartModel;
    historicalChartRenderKey: string;
    historicalChartOptions: unknown;
    historicalChartUpdateOptions: Record<string, unknown>;
    historicalLegendGroups: HistoricalLegendGroup[];
    historicalBudgetLevel: HistoricalBudgetLevel;
    historicalBudgetGroups: HistoricalBudgetPeriodGroup[];
    visibleHistoricalBudgetGroups: HistoricalBudgetPeriodGroup[];
    selectedHistoricalPeriodKey: string | null;
    areAllHistoricalGroupsExpanded: boolean;
    historicalExpandedGroupKeys: string[];
    isDarkMode: boolean;
    formatAmount: (amount: number) => string;
    getExecutionRateColorClass: (rate: number) => string;
    getExecutionRateTextClass: (rate: number) => string;
    getProgressColorByRate: (rate: number) => string;
    isHistoricalPrimaryCollapsed: (groupKey: string, row: HistoricalBudgetCategoryRow) => boolean;
}>();

defineEmits<{
    (e: 'update:historicalExpandedGroupKeys', keys: string[]): void;
    (e: 'clearSelectedPeriod'): void;
    (e: 'toggleAllHistoricalGroups'): void;
    (e: 'toggleHistoricalPeriodFocus', groupKey: string): void;
    (e: 'toggleHistoricalPrimaryLegend', primaryKey: string): void;
    (e: 'toggleHistoricalSecondaryLegend', secondaryKey: string): void;
    (e: 'toggleHistoricalPrimaryCollapse', groupKey: string, row: HistoricalBudgetCategoryRow): void;
}>();

const historicalChartRef = ref<ResizableChartComponent | null>(null);
const { tt } = useI18n();

const historicalSummary = computed(() => {
    const groups = props.visibleHistoricalBudgetGroups;
    let totalBudgetCents = 0;
    let totalSpentCents = 0;
    let totalItemCount = 0;

    for (const group of groups) {
        totalBudgetCents += group.totalBudgetCents;
        totalSpentCents += group.totalSpentCents;
        totalItemCount += group.itemCount;
    }

    const executionRate = totalBudgetCents > 0
        ? (totalSpentCents / totalBudgetCents) * 100
        : null;

    return {
        periodCount: groups.length,
        totalBudgetCents,
        totalSpentCents,
        remainingCents: totalBudgetCents - totalSpentCents,
        totalItemCount,
        executionRate
    };
});

const selectedLegendGroupCount = computed(() =>
    props.historicalLegendGroups.filter(group => group.state !== 'none').length
);

const emptyStateTitle = computed<string>(() => (
    props.hasActiveFilters ? tt('No results') : tt('No historical budget data')
));

const emptyStateSubtitle = computed<string>(() => (
    props.hasActiveFilters
        ? `${tt('Active Filters')} · ${tt('No historical budget data')}`
        : tt('Create budgets and wait for execution data')
));

function resize(): void {
    const chartComponent = historicalChartRef.value;
    chartComponent?.resize?.();
    chartComponent?.chart?.resize?.();
}

defineExpose({ resize });
</script>

<style scoped>
.budget-history-body {
    padding: 16px 20px 20px;
}

.budget-history-panel {
    background-color: transparent;
    min-width: 0;
}

.budget-history-summary {
    overflow: hidden;
    margin-bottom: 20px;
}

.budget-history-summary-progress {
    grid-column: 1 / -1;
}

.budget-history-summary-progress :deep(.v-progress-linear__background) {
    background-color: rgba(var(--v-theme-on-surface), 0.08) !important;
    opacity: 1 !important;
}

.budget-history-stage-section {
    padding-bottom: 24px;
    margin-bottom: 24px;
    border-bottom: 1px solid rgba(var(--v-theme-on-surface), 0.08);
    min-width: 0;
}

.budget-history-stage-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px;
    margin-bottom: 12px;
}

.budget-history-stage {
    min-width: 0;
}

.budget-history-stage__chart,
.budget-history-stage__legend {
    min-width: 0;
}

.budget-history-chart-shell {
    position: relative;
    min-width: 0;
}

.budget-history-chart {
    width: 100%;
    height: clamp(320px, 46vh, 430px);
}

.budget-history-legend-panel {
    display: flex;
    flex-direction: column;
    border-radius: 6px;
    border: 1px solid rgba(var(--v-theme-on-surface), 0.08);
    background: rgb(var(--v-theme-surface));
    padding: 14px 16px 16px;
    min-width: 0;
}

.budget-history-legend-panel__header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-bottom: 10px;
    margin-bottom: 10px;
    border-bottom: 1px solid rgba(var(--v-theme-on-surface), 0.08);
}

.budget-history-legend-panel__title {
    font-size: 0.8125rem;
    font-weight: 500;
    letter-spacing: 0.01em;
    color: rgba(var(--v-theme-on-surface), 0.78);
}

.budget-history-legend-panel__count {
    font-size: 0.75rem;
    font-weight: 500;
    color: rgba(var(--v-theme-on-surface), 0.62);
}

.budget-history-legend-panel__body {
    max-height: 356px;
    overflow-y: auto;
    padding-inline-end: 2px;
    min-width: 0;
}

.budget-history-empty-panel {
    min-width: 0;
}

.budget-history-empty-stage {
    min-height: clamp(320px, 46vh, 430px);
}

.budget-history-loading-placeholder {
    min-height: clamp(320px, 46vh, 430px);
}

.budget-history-loading-bar {
    max-width: 480px;
}

@media (max-width: 1279px) {
    .budget-history-legend-panel__body {
        max-height: none;
    }
}

@media (max-width: 599px) {
    .budget-history-body {
        padding: 16px;
    }

    .budget-history-chart {
        height: 350px;
    }
}
</style>
