<template>
    <v-dialog
        :model-value="modelValue"
        :persistent="savingRowId !== null"
        max-width="640"
        scrollable
        @update:model-value="onVisibilityChange"
    >
        <v-card>
            <v-toolbar color="primary">
                <v-toolbar-title>{{ copy.title }}</v-toolbar-title>
            </v-toolbar>
            <v-card-text>
                <p class="text-body-2 mb-4">{{ copy.instructions }}</p>
                <v-select
                    data-testid="source-binding-source"
                    :model-value="selectedSource?.source_id ?? null"
                    :items="sourceOptions"
                    item-title="name"
                    item-value="id"
                    :label="tt('Select File')"
                    :loading="directoryLoading"
                    :disabled="directoryLoading || savingRowId !== null || !sourceOptions.length"
                    variant="outlined"
                    density="comfortable"
                    hide-details
                    class="mb-3"
                    @update:model-value="selectSource"
                />
                <v-select
                    data-testid="source-binding-account"
                    :model-value="selectedAccountId"
                    :items="validAccountOptions"
                    item-title="name"
                    item-value="id"
                    :label="tt('Select Account')"
                    :disabled="!selectedSource || savingRowId !== null || !validAccountOptions.length"
                    variant="outlined"
                    density="comfortable"
                    hide-details
                    @update:model-value="selectAccount"
                />
                <p v-if="!validAccountOptions.length" class="text-body-2 mt-2">{{ tt('No available account') }}</p>
                <v-alert v-if="directoryError" type="error" variant="tonal" density="compact" class="mt-3" role="alert">
                    {{ copy.directoryError }} {{ directoryError.detail }}
                </v-alert>
                <p v-else-if="!directoryLoading && !sourceOptions.length" class="text-body-2 mt-3">
                    {{ copy.noSources }}
                </p>
                <v-btn
                    data-testid="source-binding-refresh"
                    type="button"
                    variant="text"
                    size="small"
                    class="mt-1"
                    :disabled="directoryLoading || savingRowId !== null || !sessionId"
                    @click="refreshSources"
                >{{ copy.refreshSources }}</v-btn>
                <template v-if="selectedSource">
                    <v-divider class="my-3" />
                    <v-progress-linear v-if="pageLoading" indeterminate color="primary" :aria-label="copy.loadingRows" />
                    <v-alert v-if="pageError" type="error" variant="tonal" density="compact" class="mb-2" role="alert">
                        {{ copy.pageError }} {{ pageError.detail }}
                        <v-btn
                            data-testid="source-binding-page-refresh"
                            type="button"
                            variant="text"
                            size="small"
                            :disabled="pageLoading || savingRowId !== null"
                            @click="loadPage(page)"
                        >{{ tt('Refresh') }}</v-btn>
                    </v-alert>
                    <p v-else-if="!pageLoading && !rows.length" class="text-body-2 my-3">{{ copy.noRows }}</p>
                    <v-list v-if="displayRows.length" lines="two" density="compact" class="py-0">
                        <v-list-item
                            v-for="{ row, key, limitation, failure } in displayRows"
                            :key="key"
                            :data-testid="'source-binding-row-' + row.id"
                            class="px-0"
                        >
                            <v-list-item-title class="text-body-2 text-wrap">
                                {{ row.preview_date || '—' }} · {{ rowTypeLabel(row) }} · {{ rowAmountLabel(row) }}
                            </v-list-item-title>
                            <p class="text-body-2 text-break">{{ row.preview_counterparty || row.preview_description || '—' }}</p>
                            <p v-if="limitation" class="text-caption">{{ copy[limitation] }}</p>
                            <v-alert
                                v-if="failure"
                                :data-testid="'source-binding-row-error-' + row.id"
                                type="error"
                                variant="tonal"
                                density="compact"
                                class="my-2"
                                role="alert"
                            >
                                {{ copy[failure.reason] }} {{ failure.detail }}
                                <v-btn
                                    :data-testid="'source-binding-refresh-' + row.id"
                                    type="button"
                                    variant="text"
                                    size="small"
                                    :disabled="pageLoading || savingRowId !== null"
                                    @click="refreshRow(row.id)"
                                >{{ failure.reason === 'sourceConflict' ? copy.refreshSources : copy.refreshRow }}</v-btn>
                            </v-alert>
                            <template #append>
                                <v-btn
                                    :data-testid="'source-binding-bind-' + row.id"
                                    type="button"
                                    color="primary"
                                    variant="tonal"
                                    size="small"
                                    class="ms-3"
                                    :loading="savingRowId === row.id"
                                    :disabled="!canBind(row)"
                                    @click="bindRow(row)"
                                >{{ copy.bind }}</v-btn>
                            </template>
                        </v-list-item>
                    </v-list>
                    <div v-if="page > 1 || pageCount > 1" class="d-flex align-center justify-space-between mt-2">
                        <v-btn
                            data-testid="source-binding-prev"
                            type="button"
                            variant="text"
                            size="small"
                            :disabled="pageLoading || savingRowId !== null || page <= 1"
                            @click="loadPage(page - 1)"
                        >{{ copy.previousPage }}</v-btn>
                        <span class="text-caption" aria-live="polite">{{ page }} / {{ pageCount }}</span>
                        <v-btn
                            data-testid="source-binding-next"
                            type="button"
                            variant="text"
                            size="small"
                            :disabled="pageLoading || savingRowId !== null || page >= pageCount"
                            @click="loadPage(page + 1)"
                        >{{ copy.nextPage }}</v-btn>
                    </div>
                </template>
            </v-card-text>
            <v-card-actions class="px-4 pb-4">
                <v-spacer />
                <v-btn
                    data-testid="source-binding-close"
                    type="button"
                    variant="text"
                    :disabled="savingRowId !== null"
                    @click="onVisibilityChange(false)"
                >{{ tt('Close') }}</v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, shallowRef, watch } from 'vue';
import { TransactionType } from '@/core/transaction.ts';
import services from '@/lib/services.ts';
import { useI18n } from '@/locales/helpers.ts';
import type { ImportPreviewRecord, ImportPreviewSourceIdentity, ImportPreviewSourceSummary } from '@/models/import_preview.ts';
import { getImportPreviewTransactionTypeNumber } from '../importPreviewTransaction.ts';
import { PreviewPageRequestCoordinator } from './previewPageRequestCoordinator.ts';

const props = defineProps<{
    modelValue: boolean;
    sessionId: string | null;
    accountOptions: readonly { id: number; name: string }[];
}>();

const emit = defineEmits<{
    (event: 'update:modelValue', value: boolean): void;
    (event: 'bound', result: { sessionId: string; id: number; expectedRowVersion: number; row: ImportPreviewRecord }): void;
}>();

const { tt, getCurrentLanguageTag, formatAmountToLocalizedNumerals } = useI18n();
const english = {
    title: 'Bind an account by source',
    instructions: 'Choose a source file and an account, then bind each row individually. This only edits the import preview.',
    refreshSources: 'Refresh sources',
    refreshRow: 'Refresh row',
    bind: 'Bind account',
    noSources: 'No source files are available.',
    noRows: 'No rows for this source version. You can refresh the sources to check again.',
    loadingRows: 'Loading source rows',
    previousPage: 'Previous page',
    nextPage: 'Next page',
    directoryError: 'Could not load the source files.',
    pageError: 'Could not load the source rows.',
    sourceConflict: 'The source has changed or this row is no longer eligible. Refresh the sources and select the file again.',
    rowConflict: 'This row has changed. Refresh it before deciding whether to bind it.',
    writeError: 'Could not verify the binding. Refresh the row before binding again.',
    alreadyBound: 'Account already assigned',
    notEligible: 'This row cannot be bound by source',
};
const copy = computed(() => getCurrentLanguageTag() === 'zh-Hans' ? {
    title: '按来源绑定账户',
    instructions: '选择来源文件和账户，再逐行绑定。此操作只修改导入预览。',
    refreshSources: '刷新来源',
    refreshRow: '刷新此行',
    bind: '绑定账户',
    noSources: '没有可用的来源文件。',
    noRows: '此来源版本没有可显示的预览行，可刷新来源重新核对。',
    loadingRows: '正在加载来源预览行',
    previousPage: '上一页',
    nextPage: '下一页',
    directoryError: '无法加载来源文件。',
    pageError: '无法加载来源预览行。',
    sourceConflict: '来源已变更或此行已不符合绑定条件，请刷新来源后重新选择文件。',
    rowConflict: '此行已变更，请刷新后再决定是否绑定。',
    writeError: '无法核实绑定结果，请刷新此行后再决定是否绑定。',
    alreadyBound: '已归属账户',
    notEligible: '此行不支持按来源绑定',
} : english);

type RowFailureReason = 'sourceConflict' | 'rowConflict' | 'writeError';
interface RowFailure {
    reason: RowFailureReason;
    detail: string;
}

const PAGE_SIZE = 10;
const reads = new PreviewPageRequestCoordinator();
// A GET can be cancelled; an already submitted PUT is never cancelled or replayed by the panel.
let contextGeneration = 0;
const sources = shallowRef<ImportPreviewSourceSummary[]>([]);
const selectedSource = shallowRef<ImportPreviewSourceIdentity | null>(null);
const selectedAccountId = ref<number | null>(null);
const rows = shallowRef<ImportPreviewRecord[]>([]);
const rowFailures = shallowRef(new Map<number, RowFailure>());
const sourceNeedsRefresh = ref(false);
const directoryLoading = ref(false);
const pageLoading = ref(false);
const directoryError = shallowRef<{ detail: string } | null>(null);
const pageError = shallowRef<{ detail: string } | null>(null);
const savingRowId = ref<number | null>(null);
const page = ref(1);
const pageCount = ref(1);

const sourceOptions = computed(() => sources.value.map(source => ({
    id: source.source_id,
    name: source.filename + ' (#' + source.source_index + ')',
})));
const validAccountOptions = computed(() => props.accountOptions.filter(account => isPositiveSafeInteger(account.id)));
const displayRows = computed(() => rows.value.map((row, index) => ({
    row,
    key: isPositiveSafeInteger(row.id) ? row.id : 'invalid:' + index,
    limitation: rowEligibility(row),
    failure: rowFailures.value.get(row.id),
})));

function isPositiveSafeInteger(value: unknown): value is number {
    return typeof value === 'number' && Number.isSafeInteger(value) && value > 0;
}

function responseError(error: unknown) {
    const response = (error as { response?: { status?: number; data?: { code?: string; error?: string; message?: string } } })?.response;
    const detail = [response?.data?.error, response?.data?.message]
        .find(message => typeof message === 'string' && message.trim());
    return {
        status: response?.status,
        code: response?.data?.code,
        detail: detail?.trim() ?? (response?.status ? '(HTTP ' + response.status + ')' : ''),
    };
}

function clearSource(): void {
    contextGeneration += 1;
    reads.abort();
    selectedSource.value = null;
    selectedAccountId.value = null;
    rows.value = [];
    rowFailures.value = new Map();
    sourceNeedsRefresh.value = false;
    page.value = 1;
    pageCount.value = 1;
    pageError.value = null;
    pageLoading.value = false;
}

async function loadSources(sessionId: string): Promise<void> {
    clearSource();
    sources.value = [];
    directoryError.value = null;
    const handle = reads.begin(sessionId, { replaceActive: true });
    if (!handle) return;
    directoryLoading.value = true;
    try {
        const { data } = await services.getImportPreviewSources({ sessionId, abortSignal: handle.controller.signal });
        if (!reads.isCurrent(handle)) return;
        if (data.success !== true || !Array.isArray(data.result)) {
            directoryError.value = { detail: '' };
            return;
        }
        sources.value = data.result.filter(source => source
            && isPositiveSafeInteger(source.source_id)
            && isPositiveSafeInteger(source.source_version)
            && Number.isSafeInteger(source.source_index) && source.source_index >= 0
            && typeof source.filename === 'string');
    } catch (error) {
        if (reads.isCurrent(handle)) directoryError.value = { detail: responseError(error).detail };
    } finally {
        if (reads.isCurrent(handle)) {
            reads.finish(handle);
            directoryLoading.value = false;
        }
    }
}

function refreshSources(): void {
    if (props.modelValue && props.sessionId && !directoryLoading.value && savingRowId.value === null) {
        void loadSources(props.sessionId);
    }
}

function selectSource(id: unknown): void {
    if (!props.modelValue || !props.sessionId || directoryLoading.value || savingRowId.value !== null) return;
    const source = isPositiveSafeInteger(id) && sources.value.find(item => item.source_id === id);
    if (source && source.source_id === selectedSource.value?.source_id) return;
    clearSource();
    if (!source) return;
    selectedSource.value = { source_id: source.source_id, source_version: source.source_version };
    void loadPage(1);
}

function selectAccount(id: unknown): void {
    if (!props.modelValue || !selectedSource.value || savingRowId.value !== null) return;
    selectedAccountId.value = isPositiveSafeInteger(id) && validAccountOptions.value.some(account => account.id === id) ? id : null;
}

async function loadPage(targetPage: number, refreshRowId?: number): Promise<void> {
    const { modelValue, sessionId } = props;
    const source = selectedSource.value;
    if (!modelValue || !sessionId || !source || savingRowId.value !== null || !isPositiveSafeInteger(targetPage)) return;
    const handle = reads.begin([sessionId, source.source_id, source.source_version, targetPage].join(':'));
    if (!handle) return;
    pageLoading.value = true;
    pageError.value = null;
    page.value = targetPage;
    if (refreshRowId === undefined) rows.value = [];
    try {
        const { data } = await services.getImportPreviewPage({
            sessionId, source, page: targetPage, pageSize: PAGE_SIZE, abortSignal: handle.controller.signal,
        });
        if (!reads.isCurrent(handle)) return;
        const result = data.result;
        if (data.success !== true || !result || !Array.isArray(result.preview)
            || !result.preview.every(row => row && typeof row === 'object')
            || result.page !== targetPage || !isPositiveSafeInteger(result.page_size)
            || !Number.isSafeInteger(result.total) || result.total < 0) {
            pageError.value = { detail: '' };
            return;
        }
        rows.value = result.preview;
        pageCount.value = Math.max(1, Math.ceil(result.total / result.page_size));
        if (refreshRowId !== undefined) {
            const failures = new Map(rowFailures.value);
            failures.delete(refreshRowId);
            rowFailures.value = failures;
        }
    } catch (error) {
        if (reads.isCurrent(handle)) pageError.value = { detail: responseError(error).detail };
    } finally {
        if (reads.isCurrent(handle)) {
            reads.finish(handle);
            pageLoading.value = false;
        }
    }
}

function refreshRow(id: number): void {
    const failure = rowFailures.value.get(id);
    if (failure?.reason === 'sourceConflict') {
        refreshSources();
    } else if (failure) {
        void loadPage(page.value, id);
    }
}

function rowType(row: ImportPreviewRecord): TransactionType | undefined {
    return typeof row.preview_type === 'string' ? getImportPreviewTransactionTypeNumber(row.preview_type) : undefined;
}

function rowTypeLabel(row: ImportPreviewRecord): string {
    const type = rowType(row);
    if (type === TransactionType.Income) return tt('Income');
    if (type === TransactionType.Expense) return tt('Expense');
    if (type === TransactionType.Transfer) return tt('Transfer');
    if (type === TransactionType.Investment) return tt('Investment');
    return tt('Unknown');
}

function rowAmountLabel(row: ImportPreviewRecord): string {
    const amountCents = row.preview_amount_cents;
    return typeof amountCents === 'number' && Number.isSafeInteger(amountCents)
        ? formatAmountToLocalizedNumerals(amountCents)
        : '—';
}

function rowEligibility(row: ImportPreviewRecord): 'alreadyBound' | 'notEligible' | null {
    if (row.preview_source_account_id != null) return 'alreadyBound';
    if (row.preview_destination_account_id != null) return 'notEligible';
    const type = rowType(row);
    // Public rows normalize empty matching sections. The original feedback, when present, retains actual section presence.
    const { preview_matching_feedback: feedback } = row as ImportPreviewRecord & { preview_matching_feedback?: object | null };
    const annotationType = row.matching?.annotation?.type;
    if (!isPositiveSafeInteger(row.id) || !isPositiveSafeInteger(row.row_version)
        || (type !== TransactionType.Income && type !== TransactionType.Expense)
        || row.dedup_type !== 'remaining' || !Array.isArray(row.dedup_source_ids)
        || row.dedup_source_ids.length !== 1 || !isPositiveSafeInteger(row.dedup_source_ids[0])
        || (row.preview_destination_amount_cents ?? 0) !== 0
        || (feedback && typeof feedback === 'object'
            && ('transfer' in feedback || 'transfer_review' in feedback || 'reconciliation' in feedback))
        || annotationType === 'no_income_expenditure' || annotationType === 'transfer_account_direction') return 'notEligible';
    return null;
}

function canBind(row: ImportPreviewRecord): boolean {
    const accountId = selectedAccountId.value;
    return props.modelValue && !!props.sessionId && selectedSource.value !== null && !sourceNeedsRefresh.value
        && !pageLoading.value && pageError.value === null && savingRowId.value === null
        && isPositiveSafeInteger(accountId) && validAccountOptions.value.some(account => account.id === accountId)
        && !rowFailures.value.has(row.id) && rowEligibility(row) === null;
}

async function bindRow(row: ImportPreviewRecord): Promise<void> {
    const sessionId = props.sessionId;
    const source = selectedSource.value;
    const accountId = selectedAccountId.value;
    if (!sessionId || !source || accountId === null || !canBind(row) || !rows.value.includes(row)) return;
    const { id, row_version: expectedRowVersion } = row;
    const generation = contextGeneration;
    const isCurrent = () => generation === contextGeneration && props.modelValue && sessionId === props.sessionId;
    savingRowId.value = id;
    let failure: RowFailure | null = null;
    try {
        const { data } = await services.updateImportPreviewItem({
            sessionId,
            payload: { id, expectedRowVersion, expected_source: source, sourceAccountId: accountId },
        });
        if (!isCurrent()) return;
        const item = data.result?.previewItem;
        if (data.success === true && data.result?.updated === true && item?.id === id
            && isPositiveSafeInteger(item.row_version) && item.row_version > expectedRowVersion
            && item.preview_source_account_id === accountId) {
            rows.value = rows.value.map(current => current === row ? item : current);
            emit('bound', { sessionId, id, expectedRowVersion, row: item });
        } else {
            failure = { reason: 'writeError', detail: '' };
        }
    } catch (error) {
        if (!isCurrent()) return;
        const issue = responseError(error);
        const reason: RowFailureReason = issue.status === 409
            ? issue.code === 'IMPORT_PREVIEW_SOURCE_CONFLICT' ? 'sourceConflict' : 'rowConflict'
            : 'writeError';
        failure = { reason, detail: issue.detail };
    } finally {
        if (isCurrent() && failure) {
            rowFailures.value = new Map(rowFailures.value).set(id, failure);
            sourceNeedsRefresh.value ||= failure.reason === 'sourceConflict';
        }
        savingRowId.value = null;
    }
}

function onVisibilityChange(visible: boolean): void {
    if (!visible && savingRowId.value === null) emit('update:modelValue', false);
}

watch(() => [props.modelValue, props.sessionId] as const, ([visible, sessionId]) => {
    if (visible && sessionId) {
        void loadSources(sessionId);
    } else {
        clearSource();
        sources.value = [];
        directoryError.value = null;
        directoryLoading.value = false;
    }
}, { immediate: true, flush: 'sync' });

onBeforeUnmount(clearSource);
</script>
