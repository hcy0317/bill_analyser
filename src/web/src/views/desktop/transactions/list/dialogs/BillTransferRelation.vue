<template>
    <section class="mt-3 text-body-2">
        <div class="text-caption text-medium-emphasis mb-2">{{ tt('Ledger transfer relation') }}</div>
        <div v-if="relation['kind'] === 'legacy_evidence'" class="text-medium-emphasis">{{ tt('Legacy ledger evidence') }}</div>
        <div v-if="relation['stale'] === true" class="text-medium-emphasis">{{ tt('Relation sources changed; review required') }}</div>
        <div v-for="(member, index) in members" :key="index" class="mb-1">{{ memberLine(member) }}</div>
        <div v-if="!members.length" class="text-medium-emphasis">{{ tt('Unknown') }}</div>
        <bill-transfer-settlement-details v-if="relation['schemaVersion'] === 4 && relation['kind'] === 'settlement'" :relation="relation" />
    </section>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import { useI18n } from '@/locales/helpers.ts';
import { useAccountsStore } from '@/stores/account.ts';
import BillTransferSettlementDetails from './BillTransferSettlementDetails.vue';

const props = defineProps<{ relation: Record<string, unknown> }>();
const { tt, formatAmountToLocalizedNumeralsWithCurrency } = useI18n();
const accounts = useAccountsStore();
const members = computed(() => (props.relation['schemaVersion'] === 1 || (props.relation['schemaVersion'] === 2 && props.relation['kind'] === 'allocation') || (props.relation['schemaVersion'] === 4 && props.relation['kind'] === 'settlement')) && Array.isArray(props.relation['members'])
    ? props.relation['members'].filter((member): member is Record<string, unknown> => !!member && typeof member === 'object' && !Array.isArray(member)) : []);

function memberLine(member: Record<string, unknown>): string {
    const role = member['fee'] === true ? tt('Separate fee bill') : member['role'] === 'outgoing' ? tt('Transfer Out') : member['role'] === 'incoming' ? tt('Transfer In') : tt('Unknown');
    const account = accounts.allAccountsMap[String(member['accountId'])]?.name || tt('Unknown');
    const amount = member['amountMinorUnits'];
    const currency = member['currency'];
    const formatted = typeof amount === 'number' && Number.isSafeInteger(amount) && typeof currency === 'string' && /^[A-Z]{3}$/.test(currency)
        ? formatAmountToLocalizedNumeralsWithCurrency(amount, currency) : tt('Unknown');
    return [role, account, formatted].join(' · ');
}
</script>
