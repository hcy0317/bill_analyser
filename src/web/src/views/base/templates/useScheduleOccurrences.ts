import { ref, getCurrentScope, onScopeDispose } from 'vue';
import services from '@/lib/services.ts';
import type { ScheduleOccurrence, OccurrenceChange, OccurrenceDiscovery } from '@/models/schedule_occurrence.ts';

interface OccurrenceDraft { id: number; version: number; amountText: string; expectedDate: string; comment: string }

export function useScheduleOccurrences() {
    const items = ref<ScheduleOccurrence[]>([]);
    const status = ref('active');
    const busy = ref(false);
    const error = ref('');
    const hasMore = ref(false);
    const discovery = ref<OccurrenceDiscovery | null>(null);
    const nextTemplateId = ref(0);
    const draft = ref<OccurrenceDraft | null>(null);
    let offset = 0;
    let disposed = false;
    let refreshPending = false;
    if (getCurrentScope()) onScopeDispose(() => { disposed = true; });

    async function read(append = false): Promise<void> {
        const response = await services.getScheduleOccurrences(status.value, append ? offset : 0);
        if (!response.data.success || !Array.isArray(response.data.result)) throw new Error('Unable to load scheduled occurrences');
        if (disposed) return;
        const page = response.data.result;
        items.value = [...new Map((append ? [...items.value, ...page] : page).map(item => [item.id, item])).values()];
        offset = (append ? offset : 0) + page.length;
        hasMore.value = page.length === 50;
        const current = draft.value && items.value.find(item => item.id === draft.value?.id);
        if (draft.value && current) draft.value.version = current.version;
    }

    async function run(action: () => Promise<void>): Promise<void> {
        if (busy.value || disposed) return;
        busy.value = true; error.value = '';
        try { await action(); }
        catch { if (!disposed) error.value = 'Unable to update scheduled occurrences. Refresh and review before retrying.'; }
        finally {
            if (!disposed) {
                busy.value = false;
                if (refreshPending) { refreshPending = false; await load(); }
            }
        }
    }

    async function load(append = false): Promise<void> {
        if (disposed) return;
        if (busy.value) { refreshPending ||= !append; return; }
        await run(() => read(append));
    }
    async function discover(): Promise<void> {
        await run(async () => {
            const response = await services.discoverScheduleOccurrences(nextTemplateId.value);
            if (!response.data.success || !response.data.result) throw new Error('Discovery failed');
            if (disposed) return;
            discovery.value = response.data.result;
            nextTemplateId.value = response.data.result.nextTemplateId ?? 0;
            await read();
        });
    }
    function edit(item: ScheduleOccurrence, format: (value: number) => string): void {
        if (busy.value || disposed) return;
        draft.value = { id: item.id, version: item.version, amountText: format(item.amountCents), expectedDate: item.expectedDate, comment: item.comment };
    }
    async function update(id: number, change: OccurrenceChange): Promise<void> {
        await run(async () => {
            const response = await services.updateScheduleOccurrence(id, change);
            if (!response.data.success || response.data.result?.id !== id) throw new Error('Update failed');
            if (disposed) return;
            draft.value = null;
            await read();
        });
    }
    async function changeStatus(item: ScheduleOccurrence, status: ScheduleOccurrence['status']): Promise<void> {
        await update(item.id, { expectedVersion: item.version, status });
    }
    async function saveDraft(parse: (value: string) => number): Promise<void> {
        if (!draft.value || busy.value || disposed) return;
        const amountCents = parse(draft.value.amountText);
        if (!Number.isSafeInteger(amountCents) || amountCents < 0 || !/^\d{4}-\d{2}-\d{2}$/.test(draft.value.expectedDate)) {
            error.value = 'Invalid occurrence amount or date'; return;
        }
        await update(draft.value.id, { expectedVersion: draft.value.version, amountCents, expectedDate: draft.value.expectedDate, comment: draft.value.comment });
    }
    return { items, status, busy, error, hasMore, discovery, nextTemplateId, draft, load, discover, edit, changeStatus, saveDraft };
}
