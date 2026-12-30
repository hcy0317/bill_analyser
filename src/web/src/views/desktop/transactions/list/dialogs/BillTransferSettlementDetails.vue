<template>
    <div class="mt-2 text-body-2">
        <div>{{ tt('Original transfer amounts') }}: {{ amount(settlement['sourceAmountMinorUnits'], settlement['sourceCurrency']) }} → {{ amount(settlement['targetAmountMinorUnits'], settlement['targetCurrency']) }}</div>
        <div>{{ tt('Fee already included in outgoing amount') }}: {{ amount(settlement['includedFeeMinorUnits'], settlement['sourceCurrency']) }}</div>
        <div v-if="settlement['feeSource']" class="text-caption text-medium-emphasis">{{ tt('Fee statement or evidence') }}: {{ settlement['feeSource'] }}</div>
        <div v-if="fx['rate']" class="text-caption text-medium-emphasis">
            {{ tt('Historical FX rate') }}: {{ fx['rate'] }} · {{ fx['effectiveDate'] }} · {{ fx['source'] }}
        </div>
        <div v-for="[currency, value] in totals" :key="currency">{{ tt('Recorded outgoing total') }}: {{ amount(value, currency) }}</div>
        <p class="text-caption text-medium-emphasis mb-0">{{ tt('Included fees are not deducted again; different currencies remain separate') }}</p>
    </div>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import { useI18n } from '@/locales/helpers.ts';
const props = defineProps<{ relation: Record<string, unknown> }>();
const { tt, formatAmountToLocalizedNumeralsWithCurrency: money } = useI18n();
const record = (value: unknown): Record<string, unknown> => value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : {};
const settlement = computed(() => record(props.relation['settlement']));
const fx = computed(() => record(settlement.value['fx']));
const totals = computed(() => Object.entries(record(settlement.value['totalPaidByCurrency'])));
function amount(value: unknown, currency: unknown): string {
    return typeof value === 'number' && Number.isSafeInteger(value) && typeof currency === 'string' && /^[A-Z]{3}$/.test(currency) ? money(value, currency) : tt('Unknown');
}
</script>
