<template>
    <div class="finance-workspace-panel budget-list-panel">
        <v-table v-if="loading && filteredBudgets.length === 0" class="budget-table table-striped" density="comfortable" :hover="false">
            <tbody>
            <tr :key="itemIdx" v-for="itemIdx in [1, 2, 3, 4, 5]">
                <td class="px-0" colspan="4">
                    <v-skeleton-loader type="text" :loading="true"></v-skeleton-loader>
                </td>
            </tr>
            </tbody>
        </v-table>

        <div v-else-if="filteredBudgets.length === 0" class="budget-list-empty-wrap">
            <div class="finance-empty-stage">
                <v-icon class="finance-empty-stage__icon" :icon="mdiWalletOutline" size="40" />
                <div class="finance-empty-stage__title">{{ emptyStateTitle }}</div>
                <div class="finance-empty-stage__subtitle">{{ emptyStateSubtitle }}</div>
            </div>
        </div>

        <v-table v-else class="budget-table table-striped" density="comfortable" :hover="!loading">
            <tbody>
        <template v-for="(group, gIdx) in groupedBudgets" :key="group.category">
            <tr class="budget-group-header budget-list-row"
                :class="{ 'budget-group-last-row': gIdx < groupedBudgets.length - 1 && (group.isCollapsed || !groupHasExpandedRows(group)) }"
                @click="$emit('toggleCategoryCollapse', group.category)"
                tabindex="0">
                <td colspan="4" class="pa-0">
                    <div class="budget-item budget-primary d-flex px-4 py-3"
                         :class="{ 'bg-grey-lighten-4': !isDarkMode, 'bg-grey-darken-3': isDarkMode }">
                        <v-icon
                            :icon="group.isCollapsed ? mdiChevronRight : mdiChevronDown"
                            size="20"
                            class="me-2 text-grey flex-shrink-0"
                        />
                        <item-icon
                            class="me-3 flex-shrink-0"
                            icon-type="category"
                            :icon-id="group.categoryIcon"
                            :color="group.categoryColor"
                            :size="36"
                        />
                        <div class="d-flex flex-column flex-grow-1 min-width-0">
                            <div class="d-flex align-center justify-space-between ga-2 mb-1">
                                <div class="d-flex align-center flex-grow-1 min-width-0">
                                    <span class="budget-category-name text-body-1 font-weight-bold text-truncate" :title="group.category">
                                        {{ group.category }}
                                    </span>
                                    <span class="budget-percent finance-tabular text-no-wrap text-body-2 ms-2"
                                          :class="getExecutionRateTextClass(getGroupExecutionRate(group))">
                                        {{ getGroupExecutionRateText(group) }}
                                    </span>
                                </div>
                                <div class="budget-row-actions d-flex align-center">
                                    <v-btn v-if="group.primaryBudgets.length === 0"
                                           density="compact" color="default" variant="text" size="x-small"
                                           :icon="mdiPlusCircleOutline"
                                           :aria-label="tt('Add Primary Budget')"
                                           :disabled="loading || updating"
                                           @click.stop="$emit('addPrimaryBudget', group)">
                                        <v-icon :icon="mdiPlusCircleOutline" size="16" />
                                        <v-tooltip activator="parent">{{ tt('Add Primary Budget') }}</v-tooltip>
                                    </v-btn>
                                    <v-btn v-if="group.primaryBudgets.length === 1"
                                           density="compact" color="default" variant="text" size="x-small"
                                           :icon="mdiPencilOutline"
                                           :aria-label="tt('Edit')"
                                           :disabled="loading || updating"
                                           @click.stop="$emit('edit', getPrimaryBudgetForHeader(group)!)">
                                        <v-icon :icon="mdiPencilOutline" size="16" />
                                        <v-tooltip activator="parent">{{ tt('Edit') }}</v-tooltip>
                                    </v-btn>
                                    <v-btn v-if="group.primaryBudgets.length === 1"
                                           density="compact" color="default" variant="text" size="x-small"
                                           :icon="mdiDeleteOutline"
                                           :aria-label="tt('Delete')"
                                           :loading="budgetRemoving[getPrimaryBudgetForHeader(group)!.id]"
                                           :disabled="loading || updating"
                                           @click.stop="$emit('remove', getPrimaryBudgetForHeader(group)!)">
                                        <template #loader>
                                            <v-progress-circular indeterminate size="14" width="2"/>
                                        </template>
                                        <v-icon :icon="mdiDeleteOutline" size="16" />
                                        <v-tooltip activator="parent">{{ tt('Delete') }}</v-tooltip>
                                    </v-btn>
                                </div>
                                <div class="budget-amounts d-flex align-center justify-end ms-auto" style="min-width: 150px;">
                                    <span class="budget-spent text-body-2">
                                        {{ formatBudgetCurrencyAmount(group.totalSpentCents, group.currency) }}
                                    </span>
                                    <span class="budget-separator text-body-2 text-medium-emphasis mx-1">/</span>
                                    <span class="budget-total text-body-2 text-medium-emphasis">
                                        {{ formatBudgetCurrencyAmount(group.totalAmountCents, group.currency) }}
                                    </span>
                                </div>
                            </div>
                            <div class="budget-progress-container cursor-pointer"
                                 @click.stop="$emit('navigateToTransactions', group.category, getPrimaryBudgetForHeader(group))"
                                 :title="tt('Click to view transactions')">
                                <v-progress-linear
                                    v-if="getGroupExecutionRate(group) !== null"
                                    :model-value="Math.min(getGroupExecutionRate(group) ?? 0, 100)"
                                    :color="getGroupProgressColor(group)"
                                    bg-color="on-surface"
                                    :bg-opacity="0.12"
                                    :height="6"
                                    rounded
                                />
                            </div>
                            <budget-actual-breakdown v-if="group.primaryBudgets.length === 1" :value="getPrimaryBudgetForHeader(group)?.actualBreakdown" />
                            <budget-planned-breakdown v-if="group.primaryBudgets.length === 1" :value="getPrimaryBudgetForHeader(group)?.plannedBreakdown" schedule-link="#/schedule/list" />
                        </div>
                    </div>
                </td>
            </tr>

            <template v-if="!group.isCollapsed">
                <tr v-for="(budget, pIdx) in expandedRows(group)" :key="budget.id"
                    class="budget-list-row budget-sub-row budget-primary-row"
                    :class="{ 'budget-group-last-row': gIdx < groupedBudgets.length - 1 && pIdx === expandedRows(group).length - 1 }"
                    @dblclick="$emit('edit', budget)" tabindex="0"
                    @keydown.delete="$emit('remove', budget)" @keydown.enter="$emit('edit', budget)">
                    <td colspan="4" class="pa-0">
                        <div class="budget-item budget-secondary d-flex px-4 py-2"
                             style="padding-left: 56px !important;">
                            <item-icon
                                class="me-3 flex-shrink-0"
                                icon-type="category"
                                :icon-id="getBudgetCategoryIcon(budget, group)"
                                :color="getBudgetCategoryColor(budget, group)"
                                :size="28"
                            />
                            <div class="d-flex flex-column flex-grow-1 min-width-0">
                                <div class="d-flex align-center justify-space-between ga-2 mb-1">
                                    <div class="d-flex align-center flex-grow-1 min-width-0">
                                        <span class="budget-category-name text-body-2 font-weight-medium text-truncate" :title="budget.subCategory || budget.name || group.category">
                                            {{ budget.subCategory || budget.name || group.category }}
                                        </span>
                                        <span class="budget-percent finance-tabular text-no-wrap text-body-2 ms-2"
                                              :class="getExecutionRateTextClass(budget.executionRate)">
                                            {{ budget.executionRateText }}
                                        </span>
                                        <v-icon v-if="budget.alertTriggered && !budget.isOverBudget"
                                                :icon="mdiAlertCircle" color="warning" class="ms-1 flex-shrink-0" size="14" />
                                        <v-icon v-if="budget.isOverBudget"
                                                :icon="mdiAlertOctagon" color="error" class="ms-1 flex-shrink-0" size="14" />
                                    </div>
                                    <div class="budget-row-actions d-flex align-center">
                                        <v-btn density="compact" color="default" variant="text" size="x-small"
                                               :icon="mdiPencilOutline"
                                               :aria-label="tt('Edit')"
                                               :disabled="loading || updating"
                                               @click.stop="$emit('edit', budget)">
                                            <v-icon :icon="mdiPencilOutline" size="16" />
                                            <v-tooltip activator="parent">{{ tt('Edit') }}</v-tooltip>
                                        </v-btn>
                                        <v-btn density="compact" color="default" variant="text" size="x-small"
                                               :icon="mdiDeleteOutline"
                                               :aria-label="tt('Delete')"
                                               :loading="budgetRemoving[budget.id]"
                                               :disabled="loading || updating"
                                               @click.stop="$emit('remove', budget)">
                                            <template #loader>
                                                <v-progress-circular indeterminate size="14" width="2"/>
                                            </template>
                                            <v-icon :icon="mdiDeleteOutline" size="16" />
                                            <v-tooltip activator="parent">{{ tt('Delete') }}</v-tooltip>
                                        </v-btn>
                                    </div>
                                    <div class="budget-amounts d-flex align-center justify-end ms-auto" style="min-width: 150px;">
                                        <span class="budget-spent text-body-2"
                                              :class="{ 'text-error font-weight-bold': budget.isOverBudget }">
                                            {{ formatBudgetCurrencyAmount(budget.spentAmountCents, budget.currency) }}
                                        </span>
                                        <span class="budget-separator text-body-2 text-medium-emphasis mx-1">/</span>
                                        <span class="budget-total text-body-2 text-medium-emphasis">
                                            {{ formatBudgetCurrencyAmount(budget.amountCents, budget.currency) }}
                                        </span>
                                    </div>
                                </div>
                                <div class="budget-progress-container cursor-pointer"
                                     @click.stop="$emit('navigateToTransactions', budget.category, budget)"
                                     :title="tt('Click to view transactions')">
                                    <v-progress-linear
                                        v-if="budget.executionRate !== null"
                                        :model-value="Math.min(budget.executionRate, 100)"
                                        :color="getBudgetProgressColor(budget)"
                                        bg-color="on-surface"
                                        :bg-opacity="0.12"
                                        :height="6"
                                        rounded
                                    />
                                </div>
                                <budget-actual-breakdown :value="budget.actualBreakdown" />
                                <budget-planned-breakdown :value="budget.plannedBreakdown" schedule-link="#/schedule/list" />
                            </div>
                        </div>
                    </td>
                </tr>
            </template>
        </template>
            </tbody>
        </v-table>
    </div>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import ItemIcon from '@/components/desktop/ItemIcon.vue';
import BudgetPlannedBreakdown from '@/components/common/BudgetPlannedBreakdown.vue';
import BudgetActualBreakdown from '@/components/common/BudgetActualBreakdown.vue';
import { formatBudgetCurrencyAmount } from '@/views/base/budgets/currencyPresentation.ts';
import { useI18n } from '@/locales/helpers.ts';
import type { Budget } from '@/models/budget.ts';
import type { BudgetGroup } from '../budgetPageTypes.ts';
import {
    mdiAlertCircle,
    mdiAlertOctagon,
    mdiChevronDown,
    mdiChevronRight,
    mdiDeleteOutline,
    mdiPencilOutline,
    mdiPlusCircleOutline,
    mdiWalletOutline
} from '@mdi/js';

const props = defineProps<{
    loading: boolean;
    updating: boolean;
    isDarkMode: boolean;
    hasActiveFilters?: boolean;
    filteredBudgets: Budget[];
    groupedBudgets: BudgetGroup[];
    budgetRemoving: Record<string, boolean>;
    groupHasExpandedRows: (group: BudgetGroup) => boolean;
    getPrimaryBudgetForHeader: (group: BudgetGroup) => Budget | null;
    getExpandedPrimaryBudgets: (group: BudgetGroup) => Budget[];
    getBudgetCategoryIcon: (budget: Budget, group: BudgetGroup) => string;
    getBudgetCategoryColor: (budget: Budget, group: BudgetGroup) => string;
    getGroupExecutionRate: (group: BudgetGroup) => number | null;
    getGroupExecutionRateText: (group: BudgetGroup) => string;
    getExecutionRateTextClass: (rate: number | null) => string;
    getGroupProgressColor: (group: BudgetGroup) => string;
    getBudgetProgressColor: (budget: Budget) => string;
}>();

function expandedRows(group: BudgetGroup): Budget[] {
    return [...props.getExpandedPrimaryBudgets(group), ...group.subBudgets];
}

defineEmits<{
    (e: 'toggleCategoryCollapse', category: string): void;
    (e: 'addPrimaryBudget', group: BudgetGroup): void;
    (e: 'edit', budget: Budget): void;
    (e: 'remove', budget: Budget): void;
    (e: 'navigateToTransactions', category: string, budget: Budget | null): void;
}>();

const { tt } = useI18n();

const emptyStateTitle = computed<string>(() => (
    props.hasActiveFilters ? tt('No results') : tt('No budgets found')
));

const emptyStateSubtitle = computed<string>(() => (
    props.hasActiveFilters
        ? `${tt('Active Filters')} · ${tt('No budgets found')}`
        : tt('Create budgets and wait for execution data')
));
</script>

<style scoped>
.budget-list-panel {
    min-width: 0;
}

.budget-list-empty-wrap {
    flex: 1 1 auto;
    display: flex;
    flex-direction: column;
    padding: 16px 20px 20px;
}

.cursor-pointer {
    cursor: pointer;
}

.budget-list-row {
    cursor: pointer;
    transition: background-color 0.2s ease;
}

.budget-list-row:hover {
    background-color: rgba(var(--v-theme-primary), 0.04);
}

.budget-list-row:focus-visible {
    outline: 2px solid rgb(var(--v-theme-primary));
    outline-offset: -2px;
    background-color: rgba(var(--v-theme-primary), 0.08);
}

.min-width-0 {
    min-width: 0;
}

.budget-item {
    width: 100%;
}

.budget-category-name {
    color: rgba(var(--v-theme-on-surface), 0.87);
}

.budget-percent {
    font-size: 0.875rem;
}

.budget-amounts {
    flex-shrink: 0;
    font-family: 'Roboto Mono', 'Consolas', monospace;
    text-align: right;
}

.budget-spent {
    color: rgba(var(--v-theme-on-surface), 0.87);
}

.budget-progress-container {
    width: 100%;
}

.budget-progress-container :deep(.v-progress-linear) {
    transition: all 0.3s ease;
}

.budget-list-row:hover .budget-row-actions,
.budget-list-row:focus-within .budget-row-actions {
    opacity: 1;
}

.budget-row-actions {
    opacity: 0;
    transition: opacity 0.2s ease;
}

.budget-table {
    background-color: rgb(var(--v-theme-surface)) !important;
}

.budget-table:deep(tbody tr) {
    background-color: transparent !important;
}

.budget-table:deep(tbody tr td) {
    border-bottom: none !important;
}

.budget-primary,
.budget-secondary {
    background-color: rgb(var(--v-theme-surface)) !important;
}

.budget-group-last-row td {
    position: relative;
}

.budget-group-last-row td::after {
    content: '';
    position: absolute;
    left: 32px;
    right: 32px;
    bottom: 0;
    height: 1px;
    background-color: rgba(var(--v-theme-on-surface), 0.15);
}

.text-orange {
    color: rgb(226, 182, 10) !important;
}
</style>
