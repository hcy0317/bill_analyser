import { computed, ref, watch, type ComputedRef } from 'vue';
import services from '@/lib/services.ts';
import { isParserAccountDefaultEntry, type ImportParserAccountDefault } from '@/lib/services/parserAccountDefaults.ts';

export function useMatchingParsers(accountId: ComputedRef<number | null>) {
    const registry = ref<ImportParserAccountDefault[]>([]);
    const selected = ref<string[]>([]);
    const status = ref<'loading' | 'ready' | 'load-error' | 'unknown' | 'saved'>('loading');
    const saving = ref(false);
    let generation = 0;

    const changes = computed(() => registry.value.flatMap(parser => {
        const wasSelected = parser.source_account_id === accountId.value;
        const isSelected = selected.value.includes(parser.parser_id);
        return wasSelected === isSelected ? [] : [{ parserId: parser.parser_id, sourceAccountId: isSelected ? accountId.value : null }];
    }));
    const ready = computed(() => status.value === 'ready' || status.value === 'saved');
    const canSave = computed(() => accountId.value !== null && ready.value && !saving.value && changes.value.length > 0);

    async function readRegistry(): Promise<ImportParserAccountDefault[]> {
        const { data } = await services.getImportParserAccountDefaults();
        const rows = data.result;
        if (data.success !== true || !Array.isArray(rows) || !rows.every(isParserAccountDefaultEntry)
            || new Set(rows.map(parser => parser.parser_id)).size !== rows.length) {
            throw new Error('Invalid parser registry');
        }
        return rows;
    }

    async function refresh(): Promise<void> {
        const id = accountId.value;
        const request = ++generation;
        registry.value = [];
        selected.value = [];
        status.value = 'loading';
        if (id === null) return;
        try {
            const rows = await readRegistry();
            if (request !== generation) return;
            registry.value = rows;
            selected.value = rows.filter(parser => parser.source_account_id === id).map(parser => parser.parser_id);
            status.value = 'ready';
        } catch {
            if (request === generation) status.value = 'load-error';
        }
    }

    async function save(): Promise<void> {
        if (!canSave.value) return;
        const pending = changes.value;
        const request = generation;
        saving.value = true;
        try {
            // Do not silently overwrite assignments that changed since the user saw them.
            const latest = await readRegistry();
            if (request !== generation) return;
            if (pending.some(change => latest.find(row => row.parser_id === change.parserId)?.source_account_id
                !== registry.value.find(row => row.parser_id === change.parserId)?.source_account_id)) {
                status.value = 'unknown';
                return;
            }
            for (const change of pending) {
                if (request !== generation) return;
                const { data } = await services.setImportParserAccountDefault(change);
                const saved = data.result;
                if (request !== generation) return;
                if (data.success !== true || !isParserAccountDefaultEntry(saved)
                    || saved.parser_id !== change.parserId || saved.source_account_id !== change.sourceAccountId) {
                    throw new Error('Unconfirmed parser default receipt');
                }
                registry.value = registry.value.map(row => row.parser_id === saved.parser_id ? saved : row);
            }
            status.value = 'saved';
        } catch {
            if (request === generation) status.value = 'unknown';
        } finally {
            saving.value = false;
        }
    }

    watch(accountId, () => { void refresh(); }, { immediate: true, flush: 'sync' });
    return { registry, selected, status, saving, ready, canSave, refresh, save };
}
