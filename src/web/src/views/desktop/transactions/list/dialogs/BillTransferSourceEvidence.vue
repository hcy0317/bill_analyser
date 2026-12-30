<template>
    <section class="mt-3">
        <div class="text-caption text-medium-emphasis mb-2">{{ tt('Original Transfer Sources') }}</div>
        <div v-if="props.evidence.sourceState === 'unknown'" class="text-body-2 text-medium-emphasis">
            {{ tt('Original transfer sources are unavailable for this record') }}
        </div>
        <div v-for="(source, index) in props.evidence.sources" :key="`source-${index}`" class="text-body-2 mb-1">
            {{ sourceLine(source) }}
        </div>
    </section>
</template>

<script setup lang="ts">
import { useI18n } from '@/locales/helpers.ts';
import { useAccountsStore } from '@/stores/account.ts';
import type { BillTransferSourceEvidence, BillTransferSource } from '@/models/transfer_source_evidence.ts';

const props = defineProps<{ evidence: BillTransferSourceEvidence }>();
const { tt, formatAmountToLocalizedNumeralsWithCurrency } = useI18n();
const accountsStore = useAccountsStore();

function sourceLine(source: BillTransferSource): string {
    const role = source.role === 'outgoing' ? tt('Transfer Out') : source.role === 'incoming' ? tt('Transfer In') : tt('Unknown');
    const account = source.accountName || accountsStore.allAccountsMap[source.sourceAccountId]?.name || tt('Unknown');
    const amount = source.amountCents !== null && source.currency
        ? formatAmountToLocalizedNumeralsWithCurrency(source.amountCents, source.currency) : tt('Unknown');
    return [role, account, source.date, amount, source.parserId, source.description].filter(Boolean).join(' · ');
}
</script>
