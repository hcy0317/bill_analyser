<template>
    <div v-if="value && !value.complete" class="budget-actual-breakdown" data-testid="budget-actual-breakdown">
        <small>{{ tt('Actual spending by currency') }}</small>
        <ul>
            <li v-for="bucket in value.currencies" :key="bucket.currency">
                {{ formatBudgetCurrencyAmount(bucket.amountCents, bucket.currency) }}
            </li>
            <li v-if="value.unknownCount > 0">{{ tt('Unknown currency') }}: {{ value.unknownCount }}</li>
        </ul>
        <small>{{ tt(value.reason === 'budget_currency_unknown' ? 'Budget currency is not set' : 'Execution metrics are unavailable for this scope') }}</small>
    </div>
</template>
<script setup lang="ts">
import { useI18n } from '@/locales/helpers.ts';
import type { BudgetActualBreakdown } from '@/models/budget_currency.ts';
import { formatBudgetCurrencyAmount } from '@/views/base/budgets/currencyPresentation.ts';

defineProps<{ value?: BudgetActualBreakdown }>();
const { tt } = useI18n();
</script>
<style scoped>
.budget-actual-breakdown { margin-block: 4px; }
.budget-actual-breakdown ul { margin-block: 2px; padding-inline-start: 1.25rem; }
</style>
