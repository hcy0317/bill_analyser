import { computed, onScopeDispose, ref, watch } from 'vue';
import services from '@/lib/services.ts';
import { generateRandomUUID } from '@/lib/misc.ts';
import { buildTransferAllocationCommand, canRevokeTransferAllocation, normalizeTransferAllocationContext, transferAllocationOptionKey, type TransferAllocationOption } from '@/models/transfer_allocations.ts';
import { buildTransferSettlementCommand } from '@/models/transfer_settlements.ts';

export function useTransferAllocations(getBillId: () => number, updated: () => void, newOperationId: () => string = generateRandomUUID) {
    const context = ref(normalizeTransferAllocationContext(null));
    const opened = ref(false);
    const loading = ref(false);
    const working = ref(false);
    const error = ref('');
    const selected = ref<Record<string, boolean>>({});
    const amounts = ref<Record<string, number>>({});
    const settlementEnabled = ref(false), asFees = ref<Record<string, boolean>>({});
    const includedFeeMinorUnits = ref(0), feeSource = ref(''), fxRate = ref(''), fxSource = ref(''), fxDate = ref('');
    let generation = 0;
    let loadSequence = 0;
    let pending: { signature: string; operationId: string } | null = null;
    const choices = computed(() => context.value.options
        .filter(option => selected.value[transferAllocationOptionKey(option)])
        .map(option => ({ option, amountMinorUnits: amounts.value[transferAllocationOptionKey(option)] ?? 0, fee: !!asFees.value[transferAllocationOptionKey(option)] })));
    const sourceCurrency = computed(() => choices.value.find(item => !item.fee && item.option.role === 'outgoing')?.option.currency || '');
    const targetCurrency = computed(() => choices.value.find(item => !item.fee && item.option.role === 'incoming')?.option.currency || '');
    const foreign = computed(() => !!sourceCurrency.value && !!targetCurrency.value && sourceCurrency.value !== targetCurrency.value);
    const draft = computed(() => settlementEnabled.value
        ? buildTransferSettlementCommand('preview', getBillId(), choices.value, {
            includedFeeMinorUnits: includedFeeMinorUnits.value, feeSource: feeSource.value,
            ...(foreign.value ? { fx: { rate: fxRate.value.trim(), source: fxSource.value, effectiveDate: fxDate.value } } : {})
        }) : buildTransferAllocationCommand('preview', getBillId(), choices.value));
    const canSubmit = computed(() => !!draft.value && !loading.value && !working.value);

    function resetDraft(): void { selected.value = {}; amounts.value = {}; asFees.value = {}; includedFeeMinorUnits.value = 0; feeSource.value = ''; fxRate.value = ''; fxSource.value = ''; fxDate.value = ''; pending = null; }
    watch(settlementEnabled, resetDraft, { flush: 'sync' });
    watch(() => `${sourceCurrency.value}:${targetCurrency.value}`, () => { fxRate.value = ''; fxSource.value = ''; fxDate.value = ''; }, { flush: 'sync' });

    async function load(): Promise<void> {
        const owner = generation;
        const sequence = ++loadSequence;
        const billId = getBillId();
        resetDraft(); error.value = '';
        if (!Number.isSafeInteger(billId) || billId <= 0) { context.value = normalizeTransferAllocationContext(null); return; }
        loading.value = true;
        try {
            const response = await services.getTransferAllocationContext({ billId });
            if (owner !== generation || sequence !== loadSequence) return;
            if (!response.data.success) throw new Error('allocation load failed');
            context.value = normalizeTransferAllocationContext(response.data.result);
        } catch {
            if (owner === generation && sequence === loadSequence) {
                context.value = normalizeTransferAllocationContext(null);
                error.value = 'Unable to load transfer allocations';
            }
        } finally {
            if (owner === generation && sequence === loadSequence) loading.value = false;
        }
    }

    function toggle(option: TransferAllocationOption, enabled: boolean): void {
        if (working.value || loading.value || !option.available) return;
        const key = transferAllocationOptionKey(option);
        if (enabled) {
            for (const other of context.value.options) {
                if (!settlementEnabled.value && other.billId === option.billId) selected.value[transferAllocationOptionKey(other)] = false;
            }
            amounts.value[key] = option.remainingMinorUnits;
        }
        selected.value[key] = enabled;
    }

    function toggleFee(option: TransferAllocationOption, enabled: boolean): void {
        if (!settlementEnabled.value || working.value || loading.value || !selected.value[transferAllocationOptionKey(option)] || option.transactionType !== 3 || option.role !== 'outgoing') return;
        asFees.value[transferAllocationOptionKey(option)] = enabled;
    }

    async function mutationError(cause: unknown, owner: number): Promise<void> {
        if (owner !== generation) return;
        if ((cause as { response?: { status?: number } })?.response?.status === 409) {
            await load();
            if (owner === generation) error.value = 'Transfer allocation changed; review the refreshed evidence';
        } else if (settlementEnabled.value && (cause as { response?: { status?: number } })?.response?.status === 400) {
            error.value = 'Review original amounts, fee evidence and historical FX rate';
        } else {
            error.value = 'Transfer allocation failed; retry or refresh to check its status';
        }
    }

    async function save(): Promise<void> {
        if (working.value || loading.value) return;
        const command = draft.value;
        if (!command) { error.value = settlementEnabled.value ? 'Review original amounts, fee evidence and historical FX rate' : 'Select balanced same-currency bills within their remaining amounts'; return; }
        const owner = generation;
        working.value = true; error.value = '';
        try {
            const signature = JSON.stringify({ members: command.members, settlement: command.settlement });
            if (!pending || pending.signature !== signature) pending = { signature, operationId: newOperationId() };
            const response = await services.acceptTransferAllocation({ ...command, operationId: pending.operationId });
            if (owner !== generation) return;
            if (!response.data.success) throw new Error('allocation failed');
            resetDraft(); updated(); await load();
        } catch (cause) {
            await mutationError(cause, owner);
        } finally {
            if (owner === generation) working.value = false;
        }
    }

    async function clear(group: Record<string, unknown>): Promise<void> {
        if (working.value || loading.value || !canRevokeTransferAllocation(group)) return;
        const owner = generation;
        const groupId = Number(group['groupId']);
        const expectedGroupVersion = Number(group['groupVersion']);
        working.value = true; error.value = '';
        try {
            const response = await services.revokeTransferAllocation({ groupId, expectedGroupVersion });
            if (owner !== generation) return;
            if (!response.data.success) throw new Error('allocation clear failed');
            updated(); await load();
        } catch (cause) {
            await mutationError(cause, owner);
        } finally {
            if (owner === generation) working.value = false;
        }
    }

    watch(getBillId, () => {
        generation++; loadSequence++; resetDraft(); context.value = normalizeTransferAllocationContext(null);
        settlementEnabled.value = false;
        loading.value = false; working.value = false; opened.value = false; error.value = '';
    }, { flush: 'sync' });
    onScopeDispose(() => { generation++; loadSequence++; });
    return { context, opened, loading, working, error, selected, amounts, draft, canSubmit, settlementEnabled, asFees, includedFeeMinorUnits, feeSource, fxRate, fxSource, fxDate, sourceCurrency, targetCurrency, foreign, load, toggle, toggleFee, save, clear };
}
