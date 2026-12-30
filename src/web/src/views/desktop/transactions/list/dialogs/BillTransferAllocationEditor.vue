<template>
    <section class="mt-3">
        <v-btn variant="text" size="small" :disabled="disabled || working" @click="toggleOpen">{{ tt('Split or merge transfer') }}</v-btn>
        <div v-if="opened" class="mt-2">
            <div class="d-flex align-center justify-space-between ga-2 mb-3">
                <div class="text-caption text-medium-emphasis">{{ tt('Link existing cash movements without creating new transactions') }}</div>
                <v-btn variant="text" size="small" :loading="loading" :disabled="working || disabled" @click="load">{{ tt('Refresh') }}</v-btn>
            </div>
            <p v-if="error" role="status" class="text-body-2 text-medium-emphasis">{{ tt(error) }}</p>
            <v-switch v-model="settlementEnabled" :label="tt('Include fees or FX evidence')" :disabled="disabled || loading || working" hide-details class="mb-2" />
            <p v-if="context.candidatesTruncated || context.groupsTruncated" class="text-caption text-medium-emphasis">
                {{ tt('Only a bounded set of nearby records is shown; no match is selected automatically') }}
            </p>
            <div class="allocation-options">
                <div v-for="option in context.options" :key="transferAllocationOptionKey(option)" class="allocation-option py-2">
                    <div class="d-flex align-center min-w-0">
                        <v-checkbox-btn :model-value="!!selected[transferAllocationOptionKey(option)]"
                                        :aria-label="optionTitle(option)" :disabled="disabled || loading || working || !option.available"
                                        @update:model-value="toggle(option, !!$event)" />
                        <div class="min-w-0">
                            <div class="text-body-2">{{ optionTitle(option) }}</div>
                            <div class="text-caption text-medium-emphasis">{{ option.date }} · {{ option.description }}</div>
                            <div class="text-caption text-medium-emphasis">{{ tt('Remaining allocation amount') }}: {{ money(option.remainingMinorUnits, option.currency) }}</div>
                            <v-checkbox-btn v-if="settlementEnabled && option.transactionType === 3 && option.role === 'outgoing'"
                                            :model-value="!!asFees[transferAllocationOptionKey(option)]" :label="tt('Separate fee bill')"
                                            :disabled="disabled || loading || working || !selected[transferAllocationOptionKey(option)]" @update:model-value="toggleFee(option, !!$event)" />
                        </div>
                    </div>
                    <amount-input :model-value="amounts[transferAllocationOptionKey(option)] ?? 0" :currency="option.currency"
                                  :label="tt('Allocated amount')" variant="outlined" density="comfortable"
                                  :disabled="disabled || loading || working || !selected[transferAllocationOptionKey(option)]"
                                  @update:model-value="amounts[transferAllocationOptionKey(option)] = $event" />
                </div>
            </div>
            <p v-if="!loading && !context.options.length" class="text-body-2 text-medium-emphasis">{{ tt('No allocation evidence available') }}</p>
            <div v-if="settlementEnabled" class="mt-3">
                <p class="text-caption text-medium-emphasis">{{ tt('Included fees explain the original outgoing amount; separate fees reference existing expenses only') }}</p>
                <amount-input v-model="includedFeeMinorUnits" :currency="sourceCurrency" :label="tt('Fee already included in outgoing amount')"
                              variant="outlined" density="comfortable" :disabled="disabled || loading || working || !sourceCurrency" />
                <v-text-field v-model="feeSource" :label="tt('Fee statement or evidence')" variant="outlined" density="comfortable" :disabled="disabled || loading || working" />
                <template v-if="foreign">
                    <p class="text-caption text-medium-emphasis">{{ tt('Enter the historical statement rate; current market rates are not used') }}</p>
                    <v-text-field v-model="fxRate" :label="`${tt('Historical FX rate')} (${sourceCurrency} → ${targetCurrency})`" inputmode="decimal" variant="outlined" density="comfortable" :disabled="disabled || loading || working" />
                    <v-text-field v-model="fxSource" :label="tt('FX evidence source')" variant="outlined" density="comfortable" :disabled="disabled || loading || working" />
                    <v-text-field v-model="fxDate" type="date" :label="tt('FX evidence date')" variant="outlined" density="comfortable" :disabled="disabled || loading || working" />
                </template>
            </div>
            <div class="d-flex align-center flex-wrap ga-3 mt-3">
                <v-btn variant="outlined" :disabled="disabled || !canSubmit" :loading="working" @click="save">{{ tt('Confirm transfer allocation') }}</v-btn>
                <span class="text-caption text-medium-emphasis">{{ tt(settlementEnabled ? 'Review original amounts, fee evidence and historical FX rate' : 'Select balanced same-currency bills within their remaining amounts') }}</span>
            </div>
            <div v-for="group in context.groups" :key="String(group['groupId'])" class="mt-3">
                <v-divider class="mb-2" />
                <div class="d-flex align-center justify-space-between ga-2">
                    <span class="text-caption text-medium-emphasis">#{{ group['groupId'] }} · {{ tt(group['status'] === 'accepted' ? 'Allocation active' : group['status'] === 'rejected' ? 'Allocation cleared' : 'Unknown') }}</span>
                    <v-btn v-if="canRevokeTransferAllocation(group)" variant="text" size="small" :disabled="disabled || loading || working" @click="confirmClear(group)">{{ tt('Clear Pair') }}</v-btn>
                </div>
                <bill-transfer-relation :relation="group" />
            </div>
        </div>
        <confirm-dialog ref="confirmDialog" />
    </section>
</template>

<script setup lang="ts">
import { ref } from 'vue';
import AmountInput from '@/components/desktop/AmountInput.vue';
import ConfirmDialog from '@/components/desktop/ConfirmDialog.vue';
import BillTransferRelation from './BillTransferRelation.vue';
import { useI18n } from '@/locales/helpers.ts';
import { useAccountsStore } from '@/stores/account.ts';
import { canRevokeTransferAllocation, transferAllocationOptionKey, type TransferAllocationOption } from '@/models/transfer_allocations.ts';
import { useTransferAllocations } from './useTransferAllocations.ts';

const props = defineProps<{ billId: number; disabled?: boolean }>();
const emit = defineEmits<{ (event: 'updated'): void }>();
const { tt, formatAmountToLocalizedNumeralsWithCurrency: money } = useI18n();
const accounts = useAccountsStore();
const confirmDialog = ref<InstanceType<typeof ConfirmDialog>>();
const { context, opened, loading, working, error, selected, amounts, canSubmit, settlementEnabled, asFees, includedFeeMinorUnits, feeSource, fxRate, fxSource, fxDate, sourceCurrency, targetCurrency, foreign, load, toggle, toggleFee, save, clear } = useTransferAllocations(() => props.billId, () => emit('updated'));

function optionTitle(option: TransferAllocationOption): string {
    const role = tt(option.role === 'outgoing' ? 'Transfer Out' : 'Transfer In');
    return `#${option.billId} · ${role} · ${accounts.allAccountsMap[String(option.accountId)]?.name || tt('Unknown')} · ${option.currency}`;
}

async function toggleOpen(): Promise<void> {
    opened.value = !opened.value;
    if (opened.value) await load();
}

async function confirmClear(group: Record<string, unknown>): Promise<void> {
    const dialog = confirmDialog.value;
    if (!dialog) return;
    const billId = props.billId;
    const snapshot = { ...group };
    try { if (await dialog.open(tt(group['kind'] === 'settlement' ? 'Clear settlement confirmation' : 'Clear Pair Confirmation')) !== true) return; } catch { return; }
    if (props.billId === billId) await clear(snapshot);
}
</script>

<style scoped>
.allocation-options { max-height: 28rem; overflow-y: auto; }
.allocation-option { display: grid; grid-template-columns: minmax(0, 1fr) minmax(10rem, 14rem); gap: 1rem; }
@media (max-width: 600px) { .allocation-option { grid-template-columns: minmax(0, 1fr); } }
</style>
