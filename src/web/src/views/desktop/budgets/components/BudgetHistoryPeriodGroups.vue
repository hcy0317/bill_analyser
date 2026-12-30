<template>
    <div v-if="historicalBudgetGroups.length > 0 || selectedHistoricalPeriodKey" class="budget-history-groups-section">
        <div class="finance-subbar budget-history-groups-toolbar">
            <div class="finance-subbar__group">
                <span class="text-subtitle-1 font-weight-medium">{{ tt('Historical Budgets') }}</span>
                <v-chip size="x-small" variant="outlined" color="default" class="finance-tabular">
                    {{ visibleHistoricalBudgetGroups.length }}
                </v-chip>
            </div>
            <div class="finance-subbar__group">
                <v-chip v-if="selectedHistoricalPeriodKey"
                        size="small"
                        color="primary"
                        variant="tonal"
                        closable
                        @click:close="$emit('clearSelectedPeriod')">
                    {{ selectedHistoricalPeriodKey }}
                </v-chip>
                <v-btn density="compact" color="default" variant="outlined" size="small" @click="$emit('toggleAllHistoricalGroups')">
                    {{ areAllHistoricalGroupsExpanded ? tt('Collapse All') : tt('Expand All') }}
                </v-btn>
            </div>
        </div>

        <v-expansion-panels v-model="expandedGroupKeysModel" multiple variant="accordion" class="budget-history-period-panels">
            <v-expansion-panel
                v-for="group in visibleHistoricalBudgetGroups"
                :key="group.key"
                :value="group.key"
                class="budget-history-period-panel"
            >
                <v-expansion-panel-title class="budget-history-period-title">
                    <div class="budget-history-period-header">
                        <div class="budget-history-period-identity">
                            <span class="text-subtitle-2 font-weight-semibold budget-history-period-label">{{ group.label }}</span>
                            <span class="budget-history-period-date finance-tabular">{{ group.startDate }} — {{ group.endDate }}</span>
                            <v-btn density="compact"
                                   :color="selectedHistoricalPeriodKey === group.key ? 'primary' : 'default'"
                                   :variant="selectedHistoricalPeriodKey === group.key ? 'tonal' : 'text'"
                                   size="x-small"
                                   class="budget-history-focus-btn"
                                   :disabled="historicalBudgetGroups.length <= 1"
                                   @click.stop="$emit('toggleHistoricalPeriodFocus', group.key)">
                                {{ selectedHistoricalPeriodKey === group.key ? tt('Clear Selection') : tt('Filter by Period') }}
                            </v-btn>
                        </div>
                        <div class="budget-history-period-metrics finance-tabular">
                            <span class="budget-history-period-metric">
                                <span class="budget-history-period-metric-label">{{ tt('Items') }}</span>
                                <span class="budget-history-period-metric-value">{{ group.itemCount }}</span>
                            </span>
                            <span class="budget-history-period-metric">
                                <span class="budget-history-period-metric-label">{{ tt('Budget') }}</span>
                                <span class="budget-history-period-metric-value">{{ formatAmount(group.totalBudgetCents / 100) }}</span>
                            </span>
                            <span class="budget-history-period-metric">
                                <span class="budget-history-period-metric-label">{{ tt('Spent') }}</span>
                                <span class="budget-history-period-metric-value">{{ formatAmount(group.totalSpentCents / 100) }}</span>
                            </span>
                            <v-chip size="small"
                                    variant="tonal"
                                    :color="getProgressColorByRate(group.totalExecutionRate)"
                                    class="budget-history-period-rate-chip finance-tabular font-weight-semibold">
                                <span :class="getExecutionRateColorClass(group.totalExecutionRate)">
                                    {{ group.totalExecutionRate.toFixed(1) }}%
                                </span>
                            </v-chip>
                        </div>
                    </div>
                </v-expansion-panel-title>
                <v-expansion-panel-text class="budget-history-period-body">
                    <v-table density="comfortable" class="budget-table budget-history-period-table" :hover="false">
                        <tbody>
                        <template v-for="row in group.rows" :key="row.key">
                            <tr class="budget-list-row budget-history-row">
                                <td class="pa-0">
                                    <div class="budget-item budget-primary d-flex align-center px-4 py-3">
                                        <button
                                            type="button"
                                            class="budget-history-row-icon-button me-3"
                                            :aria-label="tt('Filter Categories')"
                                            @click.stop="$emit('toggleHistoricalPrimaryLegend', row.primaryCategory)"
                                        >
                                            <item-icon
                                                v-if="row.primaryIcon"
                                                icon-type="category"
                                                :icon-id="row.primaryIcon"
                                                :color="row.primaryIconColor"
                                                :size="34"
                                            />
                                            <span v-else class="budget-history-row-swatch" :style="{ backgroundColor: row.primaryColor }"></span>
                                            <v-tooltip activator="parent">{{ tt('Filter Categories') }}</v-tooltip>
                                        </button>
                                        <div class="d-flex flex-column flex-grow-1 budget-row-content">
                                            <div class="d-flex align-center justify-space-between ga-3 mb-2">
                                                <div class="d-flex align-center flex-grow-1 budget-row-title-wrap">
                                                    <v-btn v-if="row.childRows.length > 0"
                                                           density="compact"
                                                           color="default"
                                                           variant="text"
                                                           size="24"
                                                           class="budget-history-primary-toggle me-1"
                                                           :icon="true"
                                                           @click.stop="$emit('toggleHistoricalPrimaryCollapse', group.key, row)">
                                                        <v-icon :icon="isHistoricalPrimaryCollapsed(group.key, row) ? mdiChevronRight : mdiChevronDown" size="18" />
                                                        <v-tooltip activator="parent">
                                                            {{ isHistoricalPrimaryCollapsed(group.key, row) ? tt('Expand All') : tt('Collapse All') }}
                                                        </v-tooltip>
                                                    </v-btn>
                                                    <span class="budget-category-name text-body-1 font-weight-semibold text-truncate">
                                                        {{ row.displayCategory }}
                                                    </span>
                                                    <span class="budget-percent finance-tabular text-body-2 ms-2"
                                                          :class="getExecutionRateTextClass(row.executionRate)">
                                                        {{ row.executionRate.toFixed(1) }}%
                                                    </span>
                                                </div>
                                                <div class="budget-amounts finance-tabular d-flex align-center justify-end ms-auto">
                                                    <span class="budget-spent text-body-2 font-weight-medium">
                                                        {{ formatAmount(row.spentAmountCents / 100) }}
                                                    </span>
                                                    <span class="budget-separator text-body-2 text-medium-emphasis mx-1">/</span>
                                                    <span class="budget-total text-body-2 text-medium-emphasis">
                                                        {{ formatAmount(row.budgetAmountCents / 100) }}
                                                    </span>
                                                </div>
                                            </div>
                                            <div class="budget-progress-container">
                                                <v-progress-linear
                                                    class="budget-history-progress"
                                                    :model-value="Math.min(row.executionRate, 100)"
                                                    :color="getProgressColorByRate(row.executionRate)"
                                                    :height="5"
                                                    rounded
                                                />
                                            </div>
                                        </div>
                                    </div>
                                </td>
                            </tr>

                            <tr v-for="child in (isHistoricalPrimaryCollapsed(group.key, row) ? [] : row.childRows)"
                                :key="child.key"
                                class="budget-list-row budget-sub-row budget-history-row">
                                <td class="pa-0">
                                    <div class="budget-item budget-secondary d-flex align-center pe-4 py-2">
                                        <button
                                            type="button"
                                            class="budget-history-row-icon-button budget-history-row-icon-button--secondary me-3"
                                            :aria-label="tt('Filter Categories')"
                                            @click.stop="$emit('toggleHistoricalSecondaryLegend', child.key)"
                                        >
                                            <item-icon
                                                v-if="child.secondaryIcon"
                                                icon-type="category"
                                                :icon-id="child.secondaryIcon"
                                                :color="child.secondaryIconColor"
                                                :size="26"
                                            />
                                            <span v-else class="budget-history-row-swatch budget-history-row-swatch--secondary" :style="{ backgroundColor: child.color }"></span>
                                            <v-tooltip activator="parent">{{ tt('Filter Categories') }}</v-tooltip>
                                        </button>
                                        <div class="d-flex flex-column flex-grow-1 budget-row-content">
                                            <div class="d-flex align-center justify-space-between ga-3 mb-1">
                                                <div class="d-flex align-center flex-grow-1 budget-row-title-wrap">
                                                    <span class="budget-category-name text-body-2 font-weight-medium text-truncate">
                                                        {{ child.displayCategory }}
                                                    </span>
                                                    <span class="budget-percent finance-tabular text-caption ms-2"
                                                          :class="getExecutionRateTextClass(child.executionRate)">
                                                        {{ child.executionRate.toFixed(1) }}%
                                                    </span>
                                                </div>
                                                <div class="budget-amounts finance-tabular d-flex align-center justify-end ms-auto">
                                                    <span class="budget-spent text-body-2">
                                                        {{ formatAmount(child.spentAmountCents / 100) }}
                                                    </span>
                                                    <span class="budget-separator text-body-2 text-medium-emphasis mx-1">/</span>
                                                    <span class="budget-total text-body-2 text-medium-emphasis">
                                                        {{ formatAmount(child.budgetAmountCents / 100) }}
                                                    </span>
                                                </div>
                                            </div>
                                            <div class="budget-progress-container">
                                                <v-progress-linear
                                                    class="budget-history-progress"
                                                    :model-value="Math.min(child.executionRate, 100)"
                                                    :color="getProgressColorByRate(child.executionRate)"
                                                    :height="4"
                                                    rounded
                                                />
                                            </div>
                                        </div>
                                    </div>
                                </td>
                            </tr>
                        </template>
                        </tbody>
                    </v-table>
                </v-expansion-panel-text>
            </v-expansion-panel>
        </v-expansion-panels>
    </div>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import ItemIcon from '@/components/desktop/ItemIcon.vue';
import { useI18n } from '@/locales/helpers.ts';
import type {
    HistoricalBudgetCategoryRow,
    HistoricalBudgetPeriodGroup
} from '../historyGrouping.ts';
import { mdiChevronDown, mdiChevronRight } from '@mdi/js';

const props = defineProps<{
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

const emit = defineEmits<{
    (e: 'clearSelectedPeriod'): void;
    (e: 'toggleAllHistoricalGroups'): void;
    (e: 'toggleHistoricalPeriodFocus', groupKey: string): void;
    (e: 'toggleHistoricalPrimaryLegend', primaryKey: string): void;
    (e: 'toggleHistoricalSecondaryLegend', secondaryKey: string): void;
    (e: 'toggleHistoricalPrimaryCollapse', groupKey: string, row: HistoricalBudgetCategoryRow): void;
    (e: 'update:historicalExpandedGroupKeys', keys: string[]): void;
}>();

const expandedGroupKeysModel = computed({
    get: () => props.historicalExpandedGroupKeys,
    set: (value: string[]) => emit('update:historicalExpandedGroupKeys', value)
});

const { tt } = useI18n();
</script>

<style scoped>
.budget-history-groups-section {
    min-width: 0;
}

.budget-history-period-panels {
    display: flex;
    flex-direction: column;
    gap: 10px;
}

.budget-history-period-panel {
    border: 1px solid rgba(var(--v-theme-on-surface), 0.08);
    border-radius: 6px !important;
    background-color: rgb(var(--v-theme-surface));
    box-shadow: none !important;
    overflow: hidden;
}

.budget-history-period-panel::after {
    border: 0 !important;
}

.budget-history-period-panel :deep(.v-expansion-panel__shadow) {
    box-shadow: none;
}

.budget-history-period-title {
    min-height: 54px;
    padding: 12px 18px;
    background-color: rgba(var(--v-theme-on-surface), 0.018);
    transition: background-color 0.16s ease;
}

.budget-history-period-title:hover {
    background-color: rgba(var(--v-theme-on-surface), 0.032);
}

.budget-history-period-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 8px 16px;
    width: 100%;
    min-width: 0;
    padding-inline-end: 8px;
}

.budget-history-period-identity {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px 10px;
    min-width: 0;
}

.budget-history-period-label {
    color: rgba(var(--v-theme-on-surface), 0.92);
}

.budget-history-period-date {
    display: inline-flex;
    align-items: center;
    padding: 2px 8px;
    border-radius: 6px;
    background-color: rgba(var(--v-theme-on-surface), 0.048);
    color: rgba(var(--v-theme-on-surface), 0.64);
    font-size: 0.75rem;
    line-height: 1.4;
}

.budget-history-focus-btn {
    border-radius: 6px;
    text-transform: none;
    letter-spacing: normal;
}

.budget-history-period-metrics {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px 16px;
    margin-inline-start: auto;
}

.budget-history-period-metric {
    display: inline-flex;
    align-items: baseline;
    gap: 5px;
    font-size: 0.8125rem;
    white-space: nowrap;
}

.budget-history-period-metric-label {
    color: rgba(var(--v-theme-on-surface), 0.56);
    font-size: 0.75rem;
}

.budget-history-period-metric-value {
    color: rgba(var(--v-theme-on-surface), 0.88);
    font-weight: 500;
}

.budget-history-period-body :deep(.v-expansion-panel-text__wrapper) {
    padding: 0;
    border-top: 1px solid rgba(var(--v-theme-on-surface), 0.065);
}

.budget-list-row {
    transition: background-color 0.16s ease;
}

.budget-list-row:hover .budget-primary,
.budget-list-row:hover .budget-secondary {
    background-color: rgba(var(--v-theme-primary), 0.04) !important;
}

.budget-item {
    width: 100%;
    min-width: 0;
}

.budget-primary {
    background-color: rgba(var(--v-theme-on-surface), 0.018);
    border-bottom: 1px solid rgba(var(--v-theme-on-surface), 0.055);
}

.budget-secondary {
    padding-inline-start: 52px;
    background-color: rgb(var(--v-theme-surface));
    border-bottom: 1px solid rgba(var(--v-theme-on-surface), 0.045);
    position: relative;
}

.budget-secondary::before {
    content: '';
    position: absolute;
    inset-inline-start: 32px;
    top: 4px;
    bottom: 4px;
    width: 2px;
    border-radius: 2px;
    background-color: rgba(var(--v-theme-primary), 0.18);
}

.budget-row-content {
    min-width: 0;
}

.budget-row-title-wrap {
    min-width: 0;
}

.budget-category-name {
    color: rgba(var(--v-theme-on-surface), 0.9);
}

.budget-percent {
    font-weight: 600;
    flex-shrink: 0;
}

.budget-amounts {
    flex-shrink: 0;
    text-align: right;
    white-space: nowrap;
}

.budget-spent {
    color: rgba(var(--v-theme-on-surface), 0.9);
}

.budget-progress-container {
    width: 100%;
}

.budget-history-progress :deep(.v-progress-linear__background) {
    background-color: rgba(var(--v-theme-on-surface), 0.09) !important;
    opacity: 1 !important;
}

.budget-progress-container :deep(.v-progress-linear) {
    transition: all 0.25s ease;
}

.budget-table {
    background-color: rgb(var(--v-theme-surface)) !important;
}

.budget-table:deep(tbody tr),
.budget-table:deep(tbody tr td) {
    background-color: transparent !important;
    border-bottom: none !important;
}

.budget-history-row-icon-button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 34px;
    height: 34px;
    flex-shrink: 0;
    border: 0;
    border-radius: 50%;
    background-color: transparent;
    cursor: pointer;
    padding: 0;
    transition: background-color 0.16s ease;
}

.budget-history-row-icon-button--secondary {
    width: 26px;
    height: 26px;
}

.budget-history-row-icon-button:hover {
    background-color: rgba(var(--v-theme-primary), 0.1);
}

.budget-history-row-swatch {
    width: 22px;
    height: 22px;
    border-radius: 50%;
    background-color: currentColor;
}

.budget-history-row-swatch--secondary {
    width: 16px;
    height: 16px;
}

.budget-history-primary-toggle {
    flex-shrink: 0;
}

.text-orange {
    color: rgb(226, 182, 10) !important;
}

@media (max-width: 599px) {
    .budget-history-period-metrics {
        margin-inline-start: 0;
        width: 100%;
    }

    .budget-secondary {
        padding-inline-start: 28px;
    }

    .budget-secondary::before {
        inset-inline-start: 16px;
    }
}
</style>
