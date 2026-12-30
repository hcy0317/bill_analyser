import { computed, onScopeDispose, ref, watch } from 'vue';
import services from '@/lib/services.ts';
import { generateRandomUUID } from '@/lib/misc.ts';
import { buildTransferPathCommand, canRevokeTransferPath, normalizeTransferPathContext, transferPathKey, type TransferPathSelection } from '@/models/transfer_paths.ts';

export function useTransferPaths(getBillId: () => number, updated: () => void, newId: () => string = generateRandomUUID) {
    const context = ref(normalizeTransferPathContext(null));
    const paths = ref<Record<string, unknown>[]>([]);
    const hops = ref<TransferPathSelection[]>([]);
    const opened = ref(false), loading = ref(false), working = ref(false), error = ref('');
    const lookupId = ref('');
    let generation = 0, sequence = 0;
    let pending: { signature: string; id: string } | null = null;
    const canSubmit = computed(() => !working.value && !loading.value && !!buildTransferPathCommand('preview', getBillId(), hops.value));

    async function lookup(billId: number = Number(lookupId.value)): Promise<void> {
        if (!Number.isSafeInteger(billId) || billId <= 0) { error.value = 'Enter a valid transaction ID'; return; }
        const owner = generation, current = ++sequence;
        loading.value = true; error.value = '';
        try {
            const response = await services.getTransferPathContext({ billId });
            if (owner !== generation || current !== sequence) return;
            if (!response.data.success) throw new Error('path lookup failed');
            context.value = normalizeTransferPathContext(response.data.result);
            if (billId === getBillId()) paths.value = context.value.paths;
        } catch {
            if (owner === generation && current === sequence) { context.value = normalizeTransferPathContext(null); error.value = 'Unable to load transfer paths'; }
        } finally { if (owner === generation && current === sequence) loading.value = false; }
    }
    async function load(): Promise<void> {
        hops.value = []; pending = null;
        await lookup(getBillId());
    }
    function add(hop: TransferPathSelection): void {
        if (working.value || loading.value || hops.value.length >= 20 || hops.value.some(item => transferPathKey(item) === transferPathKey(hop))) return;
        hops.value.push(JSON.parse(JSON.stringify(hop)) as TransferPathSelection);
    }
    function remove(index: number): void { if (!working.value && !loading.value) hops.value.splice(index, 1); }
    async function failed(cause: unknown, owner: number): Promise<void> {
        if (owner !== generation) return;
        if ((cause as { response?: { status?: number } })?.response?.status === 409) {
            await load();
            if (owner === generation) error.value = 'Transfer path changed; review the refreshed evidence';
        } else error.value = 'Transfer path failed; retry or refresh to check its status';
    }
    async function save(): Promise<void> {
        if (working.value || loading.value) return;
        const command = buildTransferPathCommand('preview', getBillId(), hops.value);
        if (!command) { error.value = 'Select two or more connected transfer steps'; return; }
        const owner = generation;
        working.value = true; error.value = '';
        try {
            const signature = JSON.stringify(command.hops);
            if (!pending || pending.signature !== signature) pending = { signature, id: newId() };
            const response = await services.acceptTransferPath({ ...command, operationId: pending.id });
            if (owner !== generation) return;
            if (!response.data.success) throw new Error('path save failed');
            updated(); await load();
        } catch (cause) { await failed(cause, owner); }
        finally { if (owner === generation) working.value = false; }
    }
    async function clear(path: Record<string, unknown>): Promise<void> {
        if (working.value || loading.value || !canRevokeTransferPath(path)) return;
        const owner = generation;
        const groupId = Number(path['groupId']), expectedGroupVersion = Number(path['groupVersion']);
        working.value = true; error.value = '';
        try {
            const response = await services.revokeTransferPath({ groupId, expectedGroupVersion });
            if (owner !== generation) return;
            if (!response.data.success) throw new Error('path clear failed');
            updated(); await load();
        } catch (cause) { await failed(cause, owner); }
        finally { if (owner === generation) working.value = false; }
    }
    watch(getBillId, () => {
        generation++; sequence++; pending = null; hops.value = []; paths.value = []; context.value = normalizeTransferPathContext(null);
        opened.value = false; loading.value = false; working.value = false; error.value = ''; lookupId.value = '';
    }, { flush: 'sync' });
    onScopeDispose(() => { generation++; sequence++; });
    return { context, paths, hops, opened, loading, working, error, lookupId, canSubmit, lookup, load, add, remove, save, clear };
}
