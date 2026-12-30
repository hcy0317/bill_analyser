import { computed, ref, watch } from 'vue';
import services from '@/lib/services.ts';
import type { ImportPreviewDecisionResponse, ImportPreviewMetadata, ImportPreviewRecord } from '@/models/import_preview.ts';
import { IMPORT_PREVIEW_STATE_SIGNAL_FAMILIES } from '@/models/import_preview_state.ts';
import { buildImportPreviewSignalViewModelFromRecord } from '@/views/desktop/transactions/import/importPreviewSignalProjection.ts';
import { matchesImportPreviewSignalFilter, type ImportPreviewSignalViewModelOptions, type ImportPreviewVisibleSignalFilterValue } from '@/views/desktop/transactions/import/checkDataMatching.ts';
import type { MobileImportPreviewRow } from './types.ts';

interface PageOptions {
    sessionId: string;
    formatAmountWithCurrency: ImportPreviewSignalViewModelOptions['formatAmountWithCurrency'];
    hasHistoryRewrite: (row: MobileImportPreviewRow) => boolean;
    showToast: (message: string) => void;
    missingSession: () => void;
    showLoading: (loading: () => boolean) => void;
    hideLoading: () => void;
}

export function isRecordSelected(record: Pick<ImportPreviewRecord, 'preview_selected' | 'selected'>): boolean {
    return !!(record.preview_selected ?? record.selected);
}

function isCount(value: unknown): value is number {
    return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0;
}

// 中文说明：单行变更只作废信号计数；会话级 selected_total 按该行服务端选择变化修正后保留（total 行数不变），避免未访问页的已选数归零。
function retainSessionCounts(previous: ImportPreviewMetadata, selectedDelta: number): ImportPreviewMetadata {
    const counts: NonNullable<ImportPreviewMetadata['counts']> = {};
    const { selected_total: selectedTotal, total } = previous.counts ?? {};
    if (isCount(selectedTotal)) counts.selected_total = Math.max(0, selectedTotal + selectedDelta);
    if (isCount(total)) counts.total = total;
    return Object.keys(counts).length ? { counts } : {};
}

function selectionBatch(rows: MobileImportPreviewRow[], hasHistoryRewrite: PageOptions['hasHistoryRewrite']) {
    const summary = computed(() => {
        const selected: MobileImportPreviewRow[] = [];
        const dirty: MobileImportPreviewRow[] = [];
        let delta = 0;
        let historyCount = 0;
        for (const row of rows) {
            const checked = row.selected;
            if (checked) {
                selected.push(row);
                if (hasHistoryRewrite(row)) historyCount++;
            }
            if (checked !== isRecordSelected(row.record)) {
                dirty.push(row);
                delta += checked ? 1 : -1;
            }
        }
        return { selected, dirty, delta, historyCount };
    });
    return { rows, summary };
}

export function useMobilePreviewPages(options: PageOptions) {
    const rows = ref<MobileImportPreviewRow[]>([]);
    const cached = ref(new Map<number, MobileImportPreviewRow>());
    const detailRow = ref<MobileImportPreviewRow | null>(null);
    const loading = ref(false);
    const loadingError = ref<unknown | null>(null);
    const currentPage = ref(1);
    const total = ref(0);
    const sessionTotal = ref<number | null>(null);
    const pageSize = 200;
    const metadata = ref<ImportPreviewMetadata>({});
    const signalFilter = ref<ImportPreviewVisibleSignalFilterValue | null>(null);
    let generation = 0;
    const pageCount = computed(() => Math.max(1, Math.ceil(total.value / pageSize)));
    // 中文说明：metadata.counts.total 随筛选收窄，汇总栏分母取最近一次未筛选读取的会话总数，与会话级 selected_total 同口径。
    const sessionTotalCount = computed(() => sessionTotal.value ?? total.value);
    const trackedRows = computed(() => {
        const byId = new Map(cached.value);
        for (const row of rows.value) byId.set(row.id, row);
        return Array.from(byId.values());
    });
    // 按首次访问顺序分块。勾选只重算所在块，翻页时复用行引用和顺序均未变化的块。
    const batches = computed((previous?: ReturnType<typeof selectionBatch>[]) => {
        const tracked = trackedRows.value;
        const next: ReturnType<typeof selectionBatch>[] = [];
        for (let start = 0; start < tracked.length; start += pageSize) {
            const batch = tracked.slice(start, start + pageSize);
            const old = previous?.[next.length];
            next.push(old && old.rows.length === batch.length && batch.every((row, index) => row === old.rows[index])
                ? old : selectionBatch(batch, options.hasHistoryRewrite));
        }
        return next;
    });
    const selectedRows = computed(() => batches.value.flatMap(batch => batch.summary.value.selected));
    const dirtySelectionRows = computed(() => batches.value.flatMap(batch => batch.summary.value.dirty));
    const trackedSelectedCount = computed(() => batches.value.reduce((sum, batch) => sum + batch.summary.value.selected.length, 0));
    const selectedHistoryRewriteCount = computed(() => batches.value.reduce((sum, batch) => sum + batch.summary.value.historyCount, 0));
    const effectiveSelectedCount = computed(() => {
        const selectedTotal = metadata.value.counts?.selected_total;
        if (isCount(selectedTotal)) {
            const delta = batches.value.reduce((sum, batch) => sum + batch.summary.value.delta, 0);
            return Math.max(0, selectedTotal + delta);
        }
        return trackedSelectedCount.value;
    });
    const filteredRows = computed(() => rows.value.filter(row => matchesImportPreviewSignalFilter(row.signal, signalFilter.value)));
    const signalCounts = computed(() => Object.fromEntries(IMPORT_PREVIEW_STATE_SIGNAL_FAMILIES.map(family => {
        const count = metadata.value.counts?.signals?.[family];
        return [family, isCount(count) ? count : undefined];
    })));
    function normalizeRows(preview: ImportPreviewRecord[]): MobileImportPreviewRow[] {
        return preview.map(record => ({
            id: Number(record.id), record, selected: isRecordSelected(record), busy: false,
            signal: buildImportPreviewSignalViewModelFromRecord(record, { formatAmountWithCurrency: options.formatAmountWithCurrency })
        })).filter(row => Number.isSafeInteger(row.id) && row.id > 0);
    }
    function rememberRows() { rows.value.forEach(row => cached.value.set(row.id, row)); }
    function invalidateReads() { ++generation; loading.value = false; options.hideLoading(); }
    function rebindDetails() {
        if (detailRow.value) detailRow.value = rows.value.find(row => row.id === detailRow.value?.id) || cached.value.get(detailRow.value.id) || null;
    }
    function applySnapshot(current: MobileImportPreviewRow, preview: ImportPreviewRecord, preserveSelection = false): boolean {
        if (Number(preview.id) !== current.id || !Number.isSafeInteger(preview.row_version) || preview.row_version < 1
            || preview.row_version < (current.record.row_version || 0)) return false;
        current.record = preview;
        if (!preserveSelection) current.selected = isRecordSelected(preview);
        current.signal = buildImportPreviewSignalViewModelFromRecord(preview, { formatAmountWithCurrency: options.formatAmountWithCurrency });
        return true;
    }
    function applyRecord(row: MobileImportPreviewRow, preview: ImportPreviewRecord, preserveSelection = false): boolean {
        const current = rows.value.find(item => item.id === row.id) || cached.value.get(row.id) || row;
        const wasSelected = isRecordSelected(current.record);
        if (!applySnapshot(current, preview, preserveSelection)) return false;
        metadata.value = retainSessionCounts(metadata.value, Number(isRecordSelected(preview)) - Number(wasSelected));
        if (current !== row) Object.assign(row, current);
        cached.value.set(row.id, current);
        rebindDetails();
        return true;
    }
    function applyResult(result?: ImportPreviewDecisionResponse): void {
        if (!result) return;
        metadata.value = {};
        rememberRows();
        const removed = new Set(result.removedPreviewIds ?? result.removed ?? []);
        removed.forEach(id => cached.value.delete(id));
        if (removed.size) rows.value = rows.value.filter(row => !removed.has(row.id));
        const snapshots = result.upsertedPreviewItems ?? result.preview ?? (result.previewItem ? [result.previewItem] : []);
        for (const snapshot of snapshots) {
            const existing = cached.value.get(Number(snapshot.id));
            if (existing) applySnapshot(existing, snapshot);
            else {
                const row = normalizeRows([snapshot])[0];
                if (row) { cached.value.set(row.id, row); rows.value.push(row); }
            }
        }
        rebindDetails();
    }
    async function fetchPage(page: number, done?: () => void): Promise<void> {
        if (!options.sessionId) { options.missingSession(); done?.(); return; }
        rememberRows();
        const request = ++generation;
        const filtered = !!signalFilter.value;
        loading.value = true;
        options.showLoading(() => loading.value);
        try {
            const response = await services.getImportPreviewPage({ sessionId: options.sessionId, page, pageSize, ...(signalFilter.value ? { signal: signalFilter.value } : {}) });
            if (request !== generation) return;
            const data = response.data.result;
            let retainedNewerSnapshot = false;
            rows.value = normalizeRows(data?.preview || []).map(row => {
                const previous = cached.value.get(row.id);
                if (previous) {
                    if ((previous.record.row_version || 0) > (row.record.row_version || 0)) {
                        retainedNewerSnapshot = true;
                        return previous;
                    }
                    if (previous.selected !== isRecordSelected(previous.record)) row.selected = previous.selected;
                }
                cached.value.set(row.id, row);
                return row;
            });
            currentPage.value = page;
            total.value = Number.isSafeInteger(data?.total) && data.total >= 0 ? data.total : rows.value.length;
            if (!filtered) sessionTotal.value = total.value;
            metadata.value = retainedNewerSnapshot ? {} : data?.metadata || {};
            if (!signalFilter.value && data?.total === 0 && rows.value.length === 0) cached.value.clear();
            loadingError.value = null;
            rebindDetails();
        } catch (error) {
            if (request !== generation) return;
            if (trackedRows.value.length === 0) loadingError.value = error;
            options.showToast(error instanceof Error && error.message ? error.message : 'Failed to load import preview');
        } finally {
            if (request === generation) { loading.value = false; options.hideLoading(); }
            done?.();
        }
    }
    function clearSelectionCache(): void {
        cached.value.clear();
        rows.value.forEach(row => { row.selected = isRecordSelected(row.record); });
    }
    function reload(done?: () => void) { return fetchPage(currentPage.value, done); }
    function changePage(page: number) {
        if (!Number.isInteger(page) || page < 1 || page > pageCount.value) return Promise.resolve();
        return fetchPage(page);
    }
    watch(signalFilter, () => { void fetchPage(1); });
    return { rows, detailRow, loading, loadingError, currentPage, total, sessionTotalCount, pageCount, metadata, signalFilter, signalCounts,
        trackedRows, selectedRows, dirtySelectionRows, effectiveSelectedCount, trackedSelectedCount, selectedHistoryRewriteCount, filteredRows, normalizeRows,
        reload, changePage, invalidateReads, clearSelectionCache, applyRecord, applyResult };
}
