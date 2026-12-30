<template>
    <details v-if="value" class="budget-planned-breakdown" data-testid="budget-planned-breakdown" @click.stop @keydown.stop>
        <summary>
            {{ tt('Remaining Planned') }}:
            <span v-for="(group,index) in value.currencies" :key="index">{{ index ? ' · ' : '' }}{{ money(group.remainingAmountCents) }} {{ group.currency || '—' }}</span>
            <span v-if="!value.currencies.length">{{ value.complete ? tt('No remaining plans in this period') : '—' }}</span>
        </summary>
        <p>{{ tt('Plans and statistical forecasts are shown separately, never added together.') }}</p>
        <p>{{ tt('Rule projections are estimates, not transactions or confirmed occurrences.') }}</p>
        <p>{{ tt('Actual spending reflects gross outflows; refunds are not netted out.') }}</p>
        <p v-if="!value.complete">{{ tt(incompleteReasonKey) }}</p>
        <div>
            <p v-for="(source,index) in value.sources" :key="index">
                {{ source.name }} · {{ source.expectedDate || '—' }} · {{ money(source.remainingAmountCents) }} {{ source.currency || '—' }}
                <span>({{ tt(source.sourceKind === 'occurrence' ? 'Recorded Occurrence' : 'Rule Projection') }} #{{ source.occurrenceId ?? source.planId }})</span>
            </p>
        </div>
        <p v-if="value.hasMoreSources">{{ tt('Only the first 50 plan sources are shown. Review scheduled plans for details.') }}</p>
        <a :href="scheduleLink" @click="emit('reviewPlans', $event)">{{ tt('Review Scheduled Plans') }}</a>
    </details>
</template>
<script setup lang="ts">
import { computed } from 'vue';
import type { BudgetPlannedBreakdown } from '@/models/budget_planned.ts';
import { useI18n } from '@/locales/helpers.ts';
const props = defineProps<{ value?: BudgetPlannedBreakdown; scheduleLink: string }>();
const emit = defineEmits<{ reviewPlans: [event: MouseEvent] }>();
const { tt, formatAmountToLocalizedNumerals } = useI18n();
const money = (value: number | null) => value === null ? '—' : formatAmountToLocalizedNumerals(value);
const incompleteReasonKey = computed<string>(() => {
    if (props.value?.reason === 'bounded_period_required') {
        return 'Plan breakdown requires a bounded period';
    }
    if (props.value?.reason === 'source_limit_reached') {
        return 'Plan source limit reached; review scheduled plans for full breakdown';
    }
    return 'Plan amounts require review';
});
</script>
<style scoped>
.budget-planned-breakdown { margin-block-start: 0.75rem; font-size: 0.875rem; }
.budget-planned-breakdown summary { cursor: pointer; }
.budget-planned-breakdown p { margin-block: 0.5rem; }
</style>
