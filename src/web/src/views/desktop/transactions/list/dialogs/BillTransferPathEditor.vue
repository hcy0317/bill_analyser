<template>
    <section class="mt-3">
        <v-btn variant="text" size="small" :disabled="disabled || working" @click="toggleOpen">{{ tt('Cash transfer path') }}</v-btn>
        <div v-if="opened" class="mt-2">
            <p class="text-caption text-medium-emphasis">{{ tt('Select actual transfer steps in order; intermediate accounts remain visible') }}</p>
            <p v-if="error" role="status" class="text-body-2 text-medium-emphasis">{{ tt(error) }}</p>
            <div class="d-flex flex-wrap align-center ga-2">
                <v-text-field v-model="lookupId" :label="tt('Transaction ID')" variant="outlined" density="comfortable" hide-details :disabled="disabled || working || loading" @keydown.enter="lookup()" />
                <v-btn variant="outlined" :disabled="disabled || working || loading" @click="lookup()">{{ tt('Search') }}</v-btn>
                <v-btn variant="text" :disabled="disabled || working" :loading="loading" @click="load">{{ tt('Refresh') }}</v-btn>
            </div>
            <p v-if="context.groupsTruncated || context.candidatesTruncated" class="text-caption text-medium-emphasis">{{ tt('Only a bounded set of nearby records is shown; no match is selected automatically') }}</p>
            <div v-for="option in context.options" :key="transferPathKey(option)" class="mt-3">
                <div class="d-flex align-center justify-space-between ga-2">
                    <span class="text-body-2">{{ tt(option.kind === 'bill' ? 'Transaction' : 'Transfer relation') }} #{{ option.id }}</span>
                    <v-btn variant="outlined" size="small" :disabled="disabled || working || loading || hops.length >= 20 || hops.some(hop => transferPathKey(hop) === transferPathKey(option))" @click="add(option)">{{ tt('Add step') }}</v-btn>
                </div>
                <div v-for="(member, index) in option.expectedEvidence.members" :key="index" class="text-caption text-medium-emphasis">
                    #{{ member.billId }} · {{ accountName(member.accountId) }} · {{ money(member.amountMinorUnits, member.currency) }} · {{ date(member.occurredAt) }}
                    <span v-if="member['fee']"> · {{ tt('Separate fee bill') }}</span>
                </div>
            </div>
            <p v-if="!loading && !context.options.length" class="text-caption text-medium-emphasis">{{ tt('No confirmed transfer step available') }}</p>
            <details v-if="context.neighbors.length" class="mt-3">
                <summary>{{ tt('Nearby transactions') }}</summary>
                <div v-for="neighbor in context.neighbors" :key="neighbor.billId" class="mt-1">
                    <v-btn variant="text" size="small" :disabled="disabled || working || loading" @click="lookup(neighbor.billId)">#{{ neighbor.billId }} · {{ neighbor.date }} · {{ neighbor.description }}</v-btn>
                </div>
            </details>
            <ol class="pl-5 mt-3">
                <li v-for="(hop, index) in hops" :key="transferPathKey(hop)" class="mb-2">
                    <span>{{ tt(hop.kind === 'bill' ? 'Transaction' : 'Transfer relation') }} #{{ hop.id }}</span>
                    <v-btn variant="text" size="small" :disabled="disabled || working || loading" @click="remove(index)">{{ tt('Remove') }}</v-btn>
                    <div v-for="(member, memberIndex) in hop.expectedEvidence.members" :key="memberIndex" class="text-caption text-medium-emphasis">{{ accountName(member.accountId) }} · {{ money(member.amountMinorUnits, member.currency) }} · {{ date(member.occurredAt) }}<span v-if="member['fee']"> · {{ tt('Separate fee bill') }}</span></div>
                </li>
            </ol>
            <v-btn variant="outlined" :disabled="disabled || !canSubmit" :loading="working" @click="save">{{ tt('Confirm cash path') }}</v-btn>
            <div v-for="path in paths" :key="String(path['groupId'])" class="mt-4">
                <v-divider class="mb-2" />
                <div class="d-flex justify-space-between align-center ga-2">
                    <span class="text-caption">#{{ path['groupId'] }} · {{ tt(path['status'] === 'accepted' ? 'Path active' : path['status'] === 'rejected' ? 'Path cleared' : 'Unknown') }}</span>
                    <v-btn v-if="canRevokeTransferPath(path)" variant="text" size="small" :disabled="disabled || loading || working" @click="confirmClear(path)">{{ tt('Clear cash path') }}</v-btn>
                </div>
                <p v-if="path['stale']" class="text-caption text-medium-emphasis">{{ tt('Relation sources changed; review required') }}</p>
                <ol class="pl-5">
                    <li v-for="(hop, index) in savedHops(path)" :key="index" class="my-2">
                        <div v-for="(member, memberIndex) in hop.legs" :key="memberIndex" class="text-body-2">#{{ member.billId }} · {{ accountName(member.accountId) }} · {{ tt(member.role === 'outgoing' ? 'Transfer Out' : 'Transfer In') }} · {{ money(member.amountMinorUnits, member.currency) }} · {{ date(member.occurredAt) }}</div>
                        <template v-if="hop.settlement">
                            <p class="text-caption text-medium-emphasis">{{ tt('Fee already included in outgoing amount') }} · {{ money(hop.settlement.includedFeeMinorUnits, hop.legs.find(leg => leg.role === 'outgoing')!.currency) }} · {{ hop.settlement.feeSource }}</p>
                            <p v-if="hop.settlement.fx" class="text-caption text-medium-emphasis">{{ tt('Historical FX rate') }} · {{ hop.settlement.fx.rate }} · {{ hop.settlement.fx.source }} · {{ hop.settlement.fx.effectiveDate }}</p>
                            <div v-for="fee in hop.fees" :key="fee.billId" class="text-body-2">{{ tt('Separate fee bill') }} #{{ fee.billId }} · {{ accountName(fee.accountId) }} · {{ money(fee.amountMinorUnits, fee.currency) }} · {{ date(fee.occurredAt) }}</div>
                            <p class="text-caption text-medium-emphasis">{{ tt('Separate fees remain independent evidence and are not attributed to path receipts') }}</p>
                        </template>
                    </li>
                </ol>
                <p class="text-caption text-medium-emphasis">{{ tt('Unlinked path amount is not an account balance') }}</p>
                <div v-for="account in residuals(path)" :key="account.accountId" class="text-body-2">{{ accountName(account.accountId) }} · {{ money(account.unlinkedMinorUnits, account.currency || String(path['currency'])) }}</div>
                <details class="mt-2">
                    <summary>{{ tt('Original Transfer Sources') }}</summary>
                    <div v-for="source in sourceRows(path)" :key="source.billId" class="mt-2">
                        <span class="text-caption">#{{ source.billId }}</span>
                        <bill-transfer-source-evidence :evidence="source.evidence" />
                    </div>
                </details>
            </div>
        </div>
        <confirm-dialog ref="confirmDialog" />
    </section>
</template>

<script setup lang="ts">
import { ref } from 'vue';
import ConfirmDialog from '@/components/desktop/ConfirmDialog.vue';
import BillTransferSourceEvidence from './BillTransferSourceEvidence.vue';
import { normalizeTransferSourceEvidence, type BillTransferSourceEvidence as SourceEvidence } from '@/models/transfer_source_evidence.ts';
import { useI18n } from '@/locales/helpers.ts';
import { useAccountsStore } from '@/stores/account.ts';
import { canRevokeTransferPath, transferPathKey, type TransferPathMember } from '@/models/transfer_paths.ts';
import { useTransferPaths } from './useTransferPaths.ts';
import type { TransferSettlementEvidence } from '@/models/transfer_settlements.ts';

const props = defineProps<{ billId: number; disabled?: boolean }>();
const emit = defineEmits<{ (event: 'updated'): void }>();
const { tt, formatAmountToLocalizedNumeralsWithCurrency: money } = useI18n();
const accounts = useAccountsStore();
const confirmDialog = ref<InstanceType<typeof ConfirmDialog>>();
const { context, paths, hops, opened, loading, working, error, lookupId, canSubmit, lookup, load, add, remove, save, clear } = useTransferPaths(() => props.billId, () => emit('updated'));
const accountName = (id: number): string => accounts.allAccountsMap[String(id)]?.name || tt('Unknown');
const date = (time: number): string => Number.isSafeInteger(time) ? new Date(time / 1000).toLocaleString() : tt('Unknown');
type SavedHop = { legs: TransferPathMember[]; fees?: TransferPathMember[]; settlement?: TransferSettlementEvidence };
function savedHops(path: Record<string, unknown>): SavedHop[] {
    const projection = path['projection'] as { hops?: SavedHop[] } | undefined;
    return Array.isArray(projection?.hops) ? projection.hops : [];
}
function residuals(path: Record<string, unknown>): { accountId: number; currency?: string; unlinkedMinorUnits: number }[] {
    const projection = path['projection'] as { accounts?: { accountId: number; currency?: string; unlinkedMinorUnits: number }[] } | undefined;
    return Array.isArray(projection?.accounts) ? projection.accounts : [];
}
function sourceRows(path: Record<string, unknown>): { billId: number; evidence: SourceEvidence }[] {
    const rows = new Map<number, SourceEvidence>();
    for (const member of Array.isArray(path['members']) ? path['members'] as Record<string, unknown>[] : []) {
        if (typeof member?.['billId'] !== 'number' || !Number.isSafeInteger(member['billId'])) continue;
        rows.set(member['billId'], normalizeTransferSourceEvidence(member['sourceEvidence']) || { sourceState: 'unknown', sources: [] });
    }
    return [...rows].map(([billId, evidence]) => ({ billId, evidence }));
}
async function toggleOpen(): Promise<void> { opened.value = !opened.value; if (opened.value) await load(); }
async function confirmClear(path: Record<string, unknown>): Promise<void> {
    const dialog = confirmDialog.value;
    if (!dialog) return;
    const snapshot = { ...path }, bill = props.billId;
    try { if (await dialog.open(tt('Clear cash path confirmation')) !== true) return; } catch { return; }
    if (bill === props.billId) await clear(snapshot);
}
</script>
