<template>
    <div
        class="budget-history-legend"
        :class="{
            'budget-history-legend--secondary': historicalBudgetLevel === 'secondary',
            'budget-history-legend--sidebar': sidebar
        }"
    >
        <div
            v-for="group in legendGroups"
            :key="group.primaryKey"
            class="budget-history-legend-group"
            :class="{
                'budget-history-legend-group--clustered': historicalBudgetLevel === 'secondary',
                'budget-history-legend-group--sidebar': sidebar
            }"
        >
            <button
                type="button"
                class="budget-history-legend-item budget-history-legend-item--primary"
                :class="{
                    'is-active': group.state === 'all',
                    'is-inactive': group.state === 'none',
                    'is-partial': group.state === 'partial'
                }"
                :aria-pressed="group.state !== 'none'"
                :aria-label="group.primaryLabel"
                :title="group.primaryLabel"
                @click="$emit('togglePrimary', group.primaryKey)"
            >
                <span class="budget-history-legend-swatch" :style="{ backgroundColor: group.color }"></span>
                <span class="budget-history-legend-label">{{ group.primaryLabel }}</span>
                <span v-if="historicalBudgetLevel === 'secondary'" class="budget-history-legend-count finance-tabular">
                    {{ group.secondaryItems.filter(item => item.selected).length }}/{{ group.secondaryItems.length }}
                </span>
            </button>

            <div v-if="historicalBudgetLevel === 'secondary' && group.secondaryItems.length > 0" class="budget-history-legend-secondary-list">
                <button
                    v-for="item in group.secondaryItems"
                    :key="item.key"
                    type="button"
                    class="budget-history-legend-item budget-history-legend-item--secondary"
                    :class="{
                        'is-active': item.selected,
                        'is-inactive': !item.selected
                    }"
                    :aria-pressed="item.selected"
                    :aria-label="item.label"
                    :title="item.label"
                    @click="$emit('toggleSecondary', item.key)"
                >
                    <span class="budget-history-legend-swatch budget-history-legend-swatch--secondary" :style="{ backgroundColor: item.color }"></span>
                    <span class="budget-history-legend-label">{{ item.label }}</span>
                </button>
            </div>
        </div>
    </div>
</template>

<script setup lang="ts">
import type { HistoricalLegendGroup } from '../historyPolarChart.ts';
import type { HistoricalBudgetLevel } from '../budgetPageTypes.ts';

defineProps<{
    legendGroups: HistoricalLegendGroup[];
    historicalBudgetLevel: HistoricalBudgetLevel;
    sidebar?: boolean;
}>();

defineEmits<{
    (e: 'togglePrimary', primaryKey: string): void;
    (e: 'toggleSecondary', secondaryKey: string): void;
}>();
</script>

<style scoped>
.budget-history-legend {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    min-width: 0;
}

.budget-history-legend--secondary {
    align-items: stretch;
    gap: 10px;
}

.budget-history-legend--sidebar {
    flex-direction: column;
    flex-wrap: nowrap;
    align-items: stretch;
    gap: 8px;
}

.budget-history-legend-group {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    max-width: 100%;
}

.budget-history-legend-group--clustered {
    flex-wrap: wrap;
    align-items: center;
    padding: 8px 10px;
    border-radius: 6px;
    border: 1px solid rgba(var(--v-theme-on-surface), 0.08);
    background-color: rgb(var(--v-theme-surface));
}

.budget-history-legend-group--sidebar {
    width: 100%;
    flex-direction: column;
    align-items: stretch;
    gap: 6px;
}

.budget-history-legend-group--sidebar.budget-history-legend-group--clustered {
    padding: 9px 11px;
    gap: 8px;
}

.budget-history-legend-secondary-list {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    min-width: 0;
    max-width: 100%;
}

.budget-history-legend-group--sidebar .budget-history-legend-secondary-list {
    padding-inline-start: 16px;
}

.budget-history-legend-item {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    border: 1px solid rgba(var(--v-theme-on-surface), 0.1);
    border-radius: 6px;
    background-color: rgb(var(--v-theme-surface));
    color: rgba(var(--v-theme-on-surface), 0.88);
    cursor: pointer;
    padding: 6px 11px;
    font-size: 0.8125rem;
    line-height: 1.25;
    transition: border-color 0.16s ease, background-color 0.16s ease, opacity 0.16s ease;
    min-width: 0;
    max-width: 100%;
    text-align: left;
}

.budget-history-legend-item:hover {
    border-color: rgba(var(--v-theme-primary), 0.36);
    background-color: rgba(var(--v-theme-primary), 0.055);
}

.budget-history-legend-item:focus-visible {
    outline: 2px solid rgb(var(--v-theme-primary));
    outline-offset: 2px;
}

.budget-history-legend-item--primary {
    font-weight: 600;
    border-color: rgba(var(--v-theme-on-surface), 0.08);
    background-color: rgb(var(--v-theme-surface));
}

.budget-history-legend-group--sidebar > .budget-history-legend-item--primary {
    width: 100%;
    justify-content: flex-start;
    padding: 8px 11px;
}

.budget-history-legend-group--sidebar.budget-history-legend-group--clustered > .budget-history-legend-item--primary {
    border-color: transparent;
    background-color: transparent;
    padding: 3px 4px;
}

.budget-history-legend-group--sidebar.budget-history-legend-group--clustered > .budget-history-legend-item--primary:hover {
    background-color: rgba(var(--v-theme-primary), 0.06);
}

.budget-history-legend-item--secondary {
    padding: 3px 9px;
    border-radius: 6px;
    font-size: 0.75rem;
    font-weight: 500;
    border-color: rgba(var(--v-theme-on-surface), 0.08);
    background-color: rgba(var(--v-theme-on-surface), 0.035);
}

.budget-history-legend-item--primary.is-partial {
    border-style: dashed;
    border-color: rgba(var(--v-theme-primary), 0.45);
    background-color: rgba(var(--v-theme-primary), 0.04);
}

.budget-history-legend-item.is-inactive {
    opacity: 0.45;
    border-color: rgba(var(--v-theme-on-surface), 0.07);
    background-color: transparent;
}

.budget-history-legend-item.is-inactive .budget-history-legend-label {
    text-decoration: line-through;
}

.budget-history-legend-swatch {
    width: 9px;
    height: 9px;
    border-radius: 999px;
    flex-shrink: 0;
}

.budget-history-legend-swatch--secondary {
    width: 7px;
    height: 7px;
}

.budget-history-legend-label {
    min-width: 0;
    flex: 1 1 auto;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    line-height: 1.25;
}

.budget-history-legend-count {
    margin-inline-start: auto;
    color: rgba(var(--v-theme-on-surface), 0.68);
    background-color: rgba(var(--v-theme-on-surface), 0.07);
    border-radius: 999px;
    padding: 1px 7px;
    font-size: 0.7rem;
    font-weight: 600;
    flex-shrink: 0;
}
</style>
