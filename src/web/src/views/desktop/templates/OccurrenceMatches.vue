<template>
    <v-card variant="outlined" class="occurrence-matches-panel mt-4" data-testid="occurrence-matches">
        <v-card-title class="occurrence-matches-header">
            <span class="text-subtitle-1 font-weight-medium">{{ tt('Actual Bill Allocations') }}</span>
            <div class="d-flex align-center ga-1">
                <v-btn variant="text" color="default" size="small" :prepend-icon="mdiRefresh" :disabled="busy" @click="refresh">
                    {{ tt('Refresh') }}
                </v-btn>
                <v-btn variant="text" color="default" size="small" :disabled="busy" @click="emit('close')">
                    {{ tt('Close') }}
                </v-btn>
            </div>
        </v-card-title>
        <v-divider />
        <v-card-text class="occurrence-matches-body">
            <p class="text-caption text-medium-emphasis mb-3">
                {{ tt('Allocate existing bills only. Linking or unlinking never creates or deletes a transaction.') }}
            </p>
            <v-progress-linear v-if="busy" indeterminate color="primary" class="mb-3" :aria-label="tt('Loading')" />
            <div v-if="error" role="alert" class="finance-notice finance-notice--error mb-3">
                <span>{{ tt(error) }}</span>
            </div>
            <template v-if="report">
                <div class="finance-summary-row finance-summary-row--bordered occurrence-matches-summary">
                    <div class="finance-summary-cell">
                        <span class="finance-summary-label">{{ tt('Net Allocated') }}: </span>
                        <span class="finance-summary-value finance-tabular">
                            {{ money(report.amounts.matchedAmountCents) }} {{ currency || '—' }}
                        </span>
                    </div>
                    <div class="finance-summary-cell">
                        <span class="finance-summary-label">{{ tt('Remaining Planned') }}: </span>
                        <span
                            class="finance-summary-value finance-tabular"
                            :class="report.amounts.remainingAmountCents === 0 ? 'text-success' : 'text-primary'"
                        >
                            {{ money(report.amounts.remainingAmountCents) }} {{ currency || '—' }}
                        </span>
                    </div>
                    <div class="finance-summary-cell">
                        <span class="finance-summary-label">{{ tt('Overpayment') }}: </span>
                        <span
                            class="finance-summary-value finance-tabular"
                            :class="(report.amounts.overpaymentCents ?? 0) > 0 ? 'text-warning' : ''"
                        >
                            {{ money(report.amounts.overpaymentCents) }} {{ currency || '—' }}
                        </span>
                    </div>
                </div>
                <div v-if="report.amounts.remainingAmountCents === null" role="status" class="finance-notice finance-notice--warning mb-4">
                    <span>{{ tt('Occurrence Requires Review') }}</span>
                </div>

                <div class="occurrence-matches-split">
                    <section class="occurrence-matches-pane">
                        <div class="d-flex align-center justify-space-between ga-2 mb-2">
                            <h3 class="text-subtitle-2 font-weight-medium mb-0">{{ tt('Net Allocated') }}</h3>
                            <v-chip size="x-small" variant="outlined" color="default" class="finance-tabular">
                                {{ report.matches.length }}
                            </v-chip>
                        </div>
                        <v-list v-if="report.matches.length" class="occurrence-matches-list pa-0 bg-transparent">
                            <v-list-item v-for="match in report.matches" :key="match.id" class="occurrence-match-row">
                                <div class="d-flex flex-wrap align-center justify-space-between ga-2">
                                    <div class="occurrence-match-copy">
                                        <div class="text-body-2 font-weight-medium">
                                            #{{ match.billIdentity }} {{ match.billSnapshot.description || '' }}
                                        </div>
                                        <div class="text-caption text-medium-emphasis d-flex flex-wrap align-center ga-2 mt-1 finance-tabular">
                                            <v-chip size="x-small" variant="outlined" :color="match.effect === 'payment' ? 'primary' : 'info'">
                                                {{ tt(match.effect === 'payment' ? 'Payment Allocation' : 'Refund Allocation') }}
                                            </v-chip>
                                            <span class="font-weight-medium">{{ money(match.amountCents) }}</span>
                                            <v-chip size="x-small" variant="outlined" :color="evidenceColor(match.evidenceState)">
                                                {{ tt(evidenceLabels[match.evidenceState]) }}
                                            </v-chip>
                                        </div>
                                    </div>
                                    <v-btn v-if="match.active" size="small" variant="text" color="error" :disabled="busy" @click="askUnlink(match)">
                                        {{ tt('Unlink Allocation') }}
                                    </v-btn>
                                </div>
                            </v-list-item>
                        </v-list>
                        <p v-else class="finance-empty-caption py-3">
                            {{ tt('No occurrences in this view') }}
                        </p>
                        <v-btn v-if="report.hasMoreMatches" variant="text" color="default" size="small" class="mt-2" :disabled="busy" @click="loadMoreMatches">
                            {{ tt('More Allocations') }}
                        </v-btn>
                        <div v-if="pendingUnlink" role="group" :aria-label="tt('Unlink Allocation')" class="finance-notice finance-notice--warning mt-3">
                            <span>{{ tt('Unlink this allocation? The actual bill will be kept.') }} #{{ pendingUnlink.billIdentity }}</span>
                            <div class="d-flex flex-wrap ga-2">
                                <v-btn variant="outlined" color="warning" size="small" :disabled="busy" @click="unlink">{{ tt('Confirm Unlink') }}</v-btn>
                                <v-btn variant="text" color="default" size="small" :disabled="busy" @click="pendingUnlink = null">{{ tt('Cancel') }}</v-btn>
                            </div>
                        </div>
                    </section>

                    <section class="occurrence-matches-pane">
                        <h3 class="text-subtitle-2 font-weight-medium mb-1">{{ tt('Select Actual Bill') }}</h3>
                        <p class="text-caption text-medium-emphasis mb-3">
                            {{ tt('Nearby bills cover 31 days either side. Search by bill ID for earlier or later transactions.') }}
                        </p>
                        <div class="occurrence-match-search-bar mb-3">
                            <v-text-field
                                v-model="billIdText"
                                :label="tt('Bill ID')"
                                inputmode="numeric"
                                variant="outlined"
                                density="compact"
                                hide-details
                                :disabled="busy"
                            />
                            <v-btn variant="outlined" color="default" size="small" :disabled="busy" @click="lookupBill">{{ tt('Search') }}</v-btn>
                            <v-select
                                v-model="effect"
                                :items="effects"
                                :label="tt('Allocation Effect')"
                                variant="outlined"
                                density="compact"
                                hide-details
                                :disabled="busy"
                            />
                        </div>
                        <p v-if="!busy && !bills.length" class="finance-empty-caption py-3">
                            {{ tt('No eligible actual bills found') }}
                        </p>
                        <v-list v-if="bills.length" class="occurrence-matches-list pa-0 bg-transparent">
                            <v-list-item v-for="bill in bills" :key="bill.id" class="occurrence-match-row">
                                <div class="d-flex flex-wrap align-center justify-space-between ga-2">
                                    <div class="occurrence-match-copy">
                                        <div class="text-body-2 font-weight-medium">#{{ bill.id }} {{ bill.description || '' }}</div>
                                        <div class="text-caption text-medium-emphasis finance-tabular mt-1">
                                            {{ bill.date }} · {{ tt('Available to Allocate') }}: {{ money(bill.availableAmountCents) }} {{ bill.currency || '—' }}
                                        </div>
                                    </div>
                                    <v-btn
                                        size="small"
                                        variant="outlined"
                                        color="default"
                                        :disabled="busy || bill.alreadyLinked || !(effect === 'payment' ? bill.paymentEligible : bill.refundEligible)"
                                        @click="selectBill(bill, formatAmountToLocalizedNumerals)"
                                    >
                                        {{ tt('Select') }}
                                    </v-btn>
                                </div>
                            </v-list-item>
                        </v-list>
                        <v-btn v-if="billsHaveMore" variant="text" color="default" size="small" class="mt-2" :disabled="busy" @click="loadMoreBills">
                            {{ tt('More Actual Bills') }}
                        </v-btn>
                        <div v-if="selectedBill" class="occurrence-editor-card mt-3">
                            <div class="d-flex align-center justify-space-between ga-2 mb-3">
                                <span class="text-subtitle-2 font-weight-medium finance-tabular">
                                    {{ tt('Selected Bill') }}: #{{ selectedBill.id }}
                                </span>
                                <v-btn variant="text" color="default" size="small" :disabled="busy" @click="selectedBill = null">
                                    {{ tt('Cancel') }}
                                </v-btn>
                            </div>
                            <div class="occurrence-match-link-row">
                                <v-text-field
                                    v-model="amountText"
                                    :label="tt('Allocation Amount')"
                                    inputmode="decimal"
                                    variant="outlined"
                                    density="compact"
                                    hide-details
                                    :disabled="busy"
                                />
                                <v-btn color="primary" variant="outlined" size="small" :disabled="busy" @click="link(parseAmountFromLocalizedNumerals)">
                                    {{ tt('Link Actual Bill') }}
                                </v-btn>
                            </div>
                        </div>
                    </section>
                </div>
            </template>
        </v-card-text>
    </v-card>
</template>

<script setup lang="ts">
import { computed, watch } from 'vue';
import { mdiRefresh } from '@mdi/js';
import { useI18n } from '@/locales/helpers.ts';
import { useOccurrenceMatches } from '@/views/base/templates/useOccurrenceMatches.ts';
import type { OccurrenceMatch } from '@/models/schedule_occurrence.ts';

const props = defineProps<{ occurrenceId: number; currency?: string | null }>();
const emit = defineEmits<{ changed: []; close: [] }>();
const { tt, formatAmountToLocalizedNumerals, parseAmountFromLocalizedNumerals } = useI18n();
const {
    report,
    bills,
    billsHaveMore,
    busy,
    error,
    selectedBill,
    amountText,
    effect,
    billIdText,
    pendingUnlink,
    open,
    refresh,
    loadMoreMatches,
    loadMoreBills,
    lookupBill,
    selectBill,
    link,
    askUnlink,
    unlink
} = useOccurrenceMatches(() => emit('changed'));

const money = (value: number | null | undefined): string => (
    typeof value === 'number' ? formatAmountToLocalizedNumerals(value) : '—'
);

const evidenceLabels: Record<OccurrenceMatch['evidenceState'], string> = {
    valid: 'Valid Allocation',
    stale: 'Occurrence Requires Review',
    deleted: 'Actual Bill Deleted',
    revoked: 'Allocation Revoked'
};

function evidenceColor(state: OccurrenceMatch['evidenceState']): string {
    if (state === 'valid') return 'success';
    if (state === 'stale') return 'warning';
    if (state === 'deleted') return 'error';
    return 'default';
}

const effects = computed(() => [
    { value: 'payment', title: tt('Payment Allocation') },
    { value: 'refund', title: tt('Refund Allocation') }
]);

watch(() => props.occurrenceId, id => open(id), { immediate: true });
</script>

<style scoped>
.occurrence-matches-panel {
    border-color: rgba(var(--v-theme-on-surface), 0.12) !important;
}

.occurrence-matches-header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px 12px;
    padding: 12px 16px;
    white-space: normal;
}

.occurrence-matches-summary {
    grid-template-columns: repeat(3, minmax(0, 1fr));
}

.occurrence-matches-summary .finance-summary-cell {
    padding: 12px 16px;
}

.occurrence-matches-summary .finance-summary-value {
    font-size: 1.0625rem;
}

.occurrence-matches-panel :deep(.v-list-item__content) {
    min-width: 0;
    width: 100%;
}

.occurrence-matches-body {
    padding: 14px 16px 16px;
}

.occurrence-matches-split {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: 18px 22px;
    align-items: start;
}

.occurrence-matches-pane {
    min-width: 0;
}

.occurrence-match-row {
    padding: 10px 0;
    border-bottom: 1px solid rgba(var(--v-theme-on-surface), 0.08);
}

.occurrence-match-row:last-child {
    border-bottom: 0;
}

.occurrence-match-copy {
    min-width: 0;
    overflow-wrap: anywhere;
}

.occurrence-match-search-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
}

.occurrence-match-search-bar > :first-child {
    flex: 1 1 110px;
    min-width: 0;
}

.occurrence-match-search-bar > :last-child {
    flex: 1 1 140px;
    min-width: 0;
}

.occurrence-match-link-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: 10px;
}

@media (max-width: 599px) {
    .occurrence-matches-summary {
        grid-template-columns: 1fr;
    }

    .occurrence-matches-split,
    .occurrence-match-link-row {
        grid-template-columns: 1fr;
    }
}
</style>
