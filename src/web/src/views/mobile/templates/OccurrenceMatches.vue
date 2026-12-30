<template>
    <section data-testid="occurrence-matches">
        <f7-block-title>{{ tt('Actual Bill Allocations') }}</f7-block-title>
        <f7-block>
            <p>{{ tt('Allocate existing bills only. Linking or unlinking never creates or deletes a transaction.') }}</p>
            <f7-button :disabled="busy" @click="refresh">{{ tt('Refresh') }}</f7-button>
            <f7-button :disabled="busy" @click="emit('close')">{{ tt('Close') }}</f7-button>
            <f7-preloader v-if="busy" :aria-label="tt('Loading')" />
            <p v-if="error" role="alert">{{ tt(error) }}</p>
            <template v-if="report">
                <p>{{ tt('Net Allocated') }}: {{ money(report.amounts.matchedAmountCents) }} {{ currency || '—' }}</p>
                <p>{{ tt('Remaining Planned') }}: {{ money(report.amounts.remainingAmountCents) }} · {{ tt('Overpayment') }}: {{ money(report.amounts.overpaymentCents) }}</p>
                <p v-if="report.amounts.remainingAmountCents === null">{{ tt('Occurrence Requires Review') }}</p>
            </template>
        </f7-block>
        <template v-if="report">
            <f7-list strong inset>
                <f7-list-item v-for="match in report.matches" :key="match.id" :title="`#${match.billIdentity} ${match.billSnapshot.description || ''}`">
                    <template #footer>
                        <div>{{ tt(match.effect === 'payment' ? 'Payment Allocation' : 'Refund Allocation') }} · {{ money(match.amountCents) }} · {{ tt(evidenceLabels[match.evidenceState]) }}</div>
                        <f7-button v-if="match.active" :disabled="busy" @click="askUnlink(match)">{{ tt('Unlink Allocation') }}</f7-button>
                    </template>
                </f7-list-item>
            </f7-list>
            <f7-block>
                <f7-button v-if="report.hasMoreMatches" :disabled="busy" @click="loadMoreMatches">{{ tt('More Allocations') }}</f7-button>
                <div v-if="pendingUnlink" role="group" :aria-label="tt('Unlink Allocation')">
                    <p>{{ tt('Unlink this allocation? The actual bill will be kept.') }} #{{ pendingUnlink.billIdentity }}</p>
                    <f7-button :disabled="busy" @click="unlink">{{ tt('Confirm Unlink') }}</f7-button>
                    <f7-button :disabled="busy" @click="pendingUnlink = null">{{ tt('Cancel') }}</f7-button>
                </div>
            </f7-block>
            <f7-block-title>{{ tt('Select Actual Bill') }}</f7-block-title>
            <f7-block>{{ tt('Nearby bills cover 31 days either side. Search by bill ID for earlier or later transactions.') }}</f7-block>
            <f7-list strong inset>
                <f7-list-input type="text" v-model:value="billIdText" :label="tt('Bill ID')" inputmode="numeric" :disabled="busy" />
                <f7-list-input type="select" v-model:value="effect" :label="tt('Allocation Effect')" :disabled="busy">
                    <option value="payment">{{ tt('Payment Allocation') }}</option>
                    <option value="refund">{{ tt('Refund Allocation') }}</option>
                </f7-list-input>
            </f7-list>
            <f7-block>
                <f7-button :disabled="busy" @click="lookupBill">{{ tt('Search') }}</f7-button>
                <p v-if="!busy && !bills.length">{{ tt('No eligible actual bills found') }}</p>
            </f7-block>
            <f7-list strong inset>
                <f7-list-item v-for="bill in bills" :key="bill.id" :title="`#${bill.id} ${bill.description || ''}`">
                    <template #footer>
                        <div>{{ bill.date }} · {{ tt('Available to Allocate') }}: {{ money(bill.availableAmountCents) }} {{ bill.currency || '—' }}</div>
                        <f7-button :disabled="busy || bill.alreadyLinked || !(effect === 'payment' ? bill.paymentEligible : bill.refundEligible)" @click="selectBill(bill, formatAmountToLocalizedNumerals)">{{ tt('Select') }}</f7-button>
                    </template>
                </f7-list-item>
            </f7-list>
            <f7-block v-if="billsHaveMore"><f7-button :disabled="busy" @click="loadMoreBills">{{ tt('More Actual Bills') }}</f7-button></f7-block>
            <template v-if="selectedBill">
                <f7-block-title>{{ tt('Selected Bill') }}: #{{ selectedBill.id }}</f7-block-title>
                <f7-list strong inset><f7-list-input type="text" v-model:value="amountText" :label="tt('Allocation Amount')" inputmode="decimal" :disabled="busy" /></f7-list>
                <f7-block><f7-button fill :disabled="busy" @click="link(parseAmountFromLocalizedNumerals)">{{ tt('Link Actual Bill') }}</f7-button></f7-block>
            </template>
        </template>
    </section>
</template>
<script setup lang="ts">
import { watch } from 'vue';
import { useI18n } from '@/locales/helpers.ts';
import { useOccurrenceMatches } from '@/views/base/templates/useOccurrenceMatches.ts';
const props = defineProps<{ occurrenceId: number; currency?: string | null }>();
const emit = defineEmits<{ changed: []; close: [] }>();
const { tt, formatAmountToLocalizedNumerals, parseAmountFromLocalizedNumerals } = useI18n();
const { report, bills, billsHaveMore, busy, error, selectedBill, amountText, effect, billIdText, pendingUnlink,
    open, refresh, loadMoreMatches, loadMoreBills, lookupBill, selectBill, link, askUnlink, unlink } = useOccurrenceMatches(() => emit('changed'));
const money = (value: number | null | undefined) => typeof value === 'number' ? formatAmountToLocalizedNumerals(value) : '—';
const evidenceLabels = { valid: 'Valid Allocation', stale: 'Occurrence Requires Review', deleted: 'Actual Bill Deleted', revoked: 'Allocation Revoked' };
watch(() => props.occurrenceId, id => open(id), { immediate: true });
</script>
