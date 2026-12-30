<template>
    <f7-page :ptr="!confirmRetryLocked" data-testid="mobile.import.preview.page" @ptr:refresh="reload">
        <f7-navbar>
            <f7-nav-left :back-link="tt('Back')"></f7-nav-left>
            <f7-nav-title :title="tt('Import Preview')"></f7-nav-title>
            <f7-nav-right>
                <f7-link
                    data-testid="mobile.import.preview.filter"
                    icon-f7="slider_horizontal_3"
                    :class="{ 'is-filter-active': signalFilter !== null }"
                    :aria-label="tt('Filter')"
                    :disabled="interactionsLocked"
                    @click="openFilterSheet"
                ></f7-link>
            </f7-nav-right>
        </f7-navbar>

        <f7-list strong inset dividers media-list class="margin-vertical skeleton-text" v-if="loading">
            <f7-list-item :title="tt('Import Preview')" subtitle="Loading" after="0.00"></f7-list-item>
            <f7-list-item :title="tt('Signals')" subtitle="Parser / Learning / History Rewrite"></f7-list-item>
        </f7-list>

        <template v-else>
            <f7-block
                v-if="confirmRetryLocked"
                role="status"
                data-testid="mobile.import.preview.pending-confirm-notice"
                class="import-preview-retry-notice"
            >
                {{ tt('Import result unknown. Retry the same confirmation.') }}
            </f7-block>

            <f7-block class="import-preview-summary" data-testid="mobile.import.preview.summary">
                <span>{{ tt('format.misc.selectedCount', { count: effectiveSelectedCount, totalCount: sessionTotalCount }) }}</span>
                <span class="import-preview-active-filter" v-if="activeSignalFilterLabel" data-testid="mobile.import.preview.active-filter">
                    <span>{{ tt(activeSignalFilterLabel) }}</span>
                    <f7-link :disabled="interactionsLocked" @click="selectSignalFilter(null)">{{ tt('Clear') }}</f7-link>
                </span>
                <span class="history-summary" v-if="selectedHistoryRewriteCount > 0">
                    {{ tt('History Rewrite') }} {{ selectedHistoryRewriteCount }}
                </span>
            </f7-block>

            <f7-block>
                <f7-button outline data-testid="mobile.import.preview.action.llm"
                    :disabled="interactionsLocked || trackedSelectedCount < 1"
                    :preloader="recommending" :loading="recommending" @click="recommendSelected">
                    {{ tt('Recommend selected rows with LLM') }}
                </f7-button>
            </f7-block>

            <f7-list strong inset dividers media-list class="margin-vertical" v-if="filteredRows.length > 0">
                <f7-list-item
                    v-for="row in filteredRows"
                    :key="row.id"
                    checkbox
                    :disabled="interactionsLocked"
                    :checked="row.selected"
                    :title="rowTitle(row)"
                    :subtitle="rowSubtitle(row, tt)"
                    :after="formatAmount(row)"
                    @change="toggleRowSelection(row, $event)"
                >
                    <template #footer>
                        <div class="import-preview-footer">
                            <span
                                v-for="chip in signalChips(row)"
                                :key="`${row.id}-${chip.label}`"
                                :class="['signal-chip', `signal-chip--${chip.tone}`]"
                                @click.stop="chip.historyBillId && openHistoryBillDetail(chip.historyBillId)"
                            >
                                {{ tt(chip.label) }}
                            </span>
                            <f7-link class="row-action-link" :disabled="interactionsLocked" @click.stop="openRowSheet(row)">{{ tt('Details') }}</f7-link>
                        </div>
                    </template>
                </f7-list-item>
            </f7-list>
            <f7-list strong inset dividers class="margin-vertical" v-else-if="signalFilter !== null" data-testid="mobile.import.preview.filtered-empty">
                <f7-list-item :title="tt('No results')">
                    <template #after>
                        <f7-link :disabled="interactionsLocked" @click="selectSignalFilter(null)">{{ tt('Clear All Filters') }}</f7-link>
                    </template>
                </f7-list-item>
            </f7-list>
            <f7-list strong inset dividers class="margin-vertical" v-else>
                <f7-list-item :title="tt('No data to import')"></f7-list-item>
            </f7-list>
            <f7-block class="display-flex justify-content-space-between" v-if="pageCount > 1">
                <f7-link :disabled="interactionsLocked || currentPage <= 1" @click="changePage(currentPage - 1)">{{ tt('Previous') }}</f7-link>
                <span>{{ currentPage }} / {{ pageCount }}</span>
                <f7-link :disabled="interactionsLocked || currentPage >= pageCount" @click="changePage(currentPage + 1)">{{ tt('Next') }}</f7-link>
            </f7-block>
        </template>

        <f7-toolbar bottom>
            <f7-link :disabled="interactionsLocked" @click="selectAllVisible">{{ tt('Select All') }}</f7-link>
            <f7-link :disabled="interactionsLocked" @click="selectNoneVisible">{{ tt('Select None') }}</f7-link>
            <f7-link data-testid="mobile.import.preview.action.confirm" :class="{ disabled: (!pendingConfirmation && effectiveSelectedCount < 1) || actionsBusy }" @click="confirmSelected">
                {{ tt(pendingConfirmation ? 'Retry' : 'Import') }}
            </f7-link>
        </f7-toolbar>

        <f7-sheet
            class="import-preview-filter-sheet"
            :opened="showFilterSheet && !confirmRetryLocked"
            swipe-to-close
            @sheet:closed="showFilterSheet = false"
        >
            <f7-page-content>
                <f7-block-title>{{ tt('Signals') }}</f7-block-title>
                <f7-list strong inset dividers class="margin-vertical">
                    <f7-list-item
                        radio
                        radio-icon="start"
                        :disabled="interactionsLocked"
                        :title="tt(option.title)"
                        :after="option.value && signalCounts[option.value] !== undefined ? String(signalCounts[option.value]) : ''"
                        :checked="signalFilter === option.value"
                        :key="String(option.value)"
                        v-for="option in signalFilterOptions"
                        @change="selectSignalFilter(option.value)"
                    ></f7-list-item>
                </f7-list>
            </f7-page-content>
        </f7-sheet>

        <f7-sheet
            class="import-preview-detail-sheet"
            :opened="!!detailRow"
            :swipe-to-close="!actionsBusy"
            :close-by-backdrop-click="!actionsBusy"
            @sheet:closed="detailRow = null; editingRow = null"
        >
            <f7-page-content v-if="detailRow">
                <f7-block-title>{{ rowTitle(detailRow) }}</f7-block-title>
                <f7-block><f7-link :disabled="actionsBusy" @click="detailRow = null; editingRow = null">{{ tt('Close') }}</f7-link></f7-block>
                <ImportPreviewEditor v-if="editingRow" :row="editingRow" :session-id="sessionId" :disabled="interactionsLocked"
                    @saved="editorSaved" @rebase="editorRebase" @busy="setEditingBusy" @closed="editingRow = null" />
                <f7-block v-else class="grid grid-cols-2 grid-gap">
                    <f7-button outline :disabled="interactionsLocked" @click="editingRow = detailRow">{{ tt('Edit') }}</f7-button>
                    <f7-button outline :disabled="interactionsLocked" @click="reclassify(detailRow)">{{ tt('Reclassify') }}</f7-button>
                </f7-block>
                <f7-list strong inset dividers class="margin-vertical">
                    <f7-list-item :title="tt('Counterparty')" :after="detailRow.record.preview_counterparty || '-'"></f7-list-item>
                    <f7-list-item :title="tt('Payment Method')" :after="detailRow.record.preview_payment_method || '-'"></f7-list-item>
                    <f7-list-item :title="tt('Description')" :footer="detailRow.record.preview_description || '-'"></f7-list-item>
                    <f7-list-item
                        v-for="line in detailLines(detailRow)"
                        :key="`${detailRow.id}-${line}`"
                        :title="line"
                    ></f7-list-item>
                </f7-list>

                <f7-block class="grid grid-cols-2 grid-gap" v-if="!editingRow && detailRow.signal.transferSuggestion?.actions.length">
                    <f7-button
                        outline
                        :preloader="detailRow.busy"
                        :loading="detailRow.busy"
                        :disabled="interactionsLocked"
                        v-for="action in detailRow.signal.transferSuggestion.actions"
                        :key="`transfer-${action.decision}`"
                        @click="reviewTransfer(detailRow, action.decision)"
                    >
                        {{ tt(action.labelKey) }}
                    </f7-button>
                </f7-block>
                <f7-block class="grid grid-cols-2 grid-gap" v-if="!editingRow && detailRow.signal.learning?.actions.length">
                    <f7-button
                        outline
                        :preloader="detailRow.busy"
                        :loading="detailRow.busy"
                        :disabled="interactionsLocked"
                        v-for="action in detailRow.signal.learning.actions"
                        :key="`learning-${action.decision}`"
                        @click="reviewLearning(detailRow, action.decision)"
                    >
                        {{ tt(action.labelKey) }}
                    </f7-button>
                </f7-block>
                <f7-block class="grid grid-cols-2 grid-gap" v-if="!editingRow && detailRow.signal.llm?.actions.length">
                    <f7-button
                        outline
                        :preloader="detailRow.busy"
                        :loading="detailRow.busy"
                        :disabled="interactionsLocked"
                        v-for="action in detailRow.signal.llm.actions"
                        :key="`llm-${action.decision}`"
                        @click="reviewLlm(detailRow, action.decision)"
                    >
                        {{ tt(action.labelKey) }}
                    </f7-button>
                </f7-block>
            </f7-page-content>
        </f7-sheet>
    </f7-page>
</template>

<script setup lang="ts">
import { computed, onMounted, onBeforeUnmount, ref, shallowRef } from 'vue';
import type { Router } from 'framework7/types';

import { useI18n } from '@/locales/helpers.ts';
import { hideLoading, showLoading, useI18nUIComponents } from '@/lib/ui/mobile.ts';
import services from '@/lib/services.ts';
import { invalidateImportCompletionStores } from '@/lib/importCompletionCache.ts';
import { formatImportLlmCounts, formatImportLlmError } from '@/lib/importLlmFeedback.ts';
import { buildReviewedImportConfirmCommand, buildImportPreviewHistoryRewriteOperationAcknowledgement, captureImportConfirmScope, formatImportConfirmConflictMessage, importConfirmHistoryDetails, isUncertainImportConfirmError, withImportPreviewRowVersion } from '@/lib/importConfirmReview.ts';
import type { ImportPreviewConfirmCommand, ImportPreviewPatchPayload } from '@/models/import_preview.ts';
import { rowSubtitle, formatAmount, signalChips, detailLines } from './import-preview/display.ts';
import { createMobileImportReview } from './import-preview/review.ts';
import { useMobilePreviewPages } from './import-preview/pages.ts';
import type { MobileImportPreviewRow } from './import-preview/types.ts';
import ImportPreviewEditor from './import-preview/ImportPreviewEditor.vue';
import {
    type ImportPreviewRecord
} from '@/views/desktop/transactions/import/importPreview.ts';
import {
    type ImportPreviewHistoryRewriteAcknowledgementOperation,
    type ImportPreviewVisibleSignalFilterValue
} from '@/views/desktop/transactions/import/checkDataMatching.ts';

const props = defineProps<{
    f7route: Router.Route;
    f7router: Router.Router;
}>();

type MobileSignalFilter = ImportPreviewVisibleSignalFilterValue | null;

const { tt, formatAmountToLocalizedNumeralsWithCurrency } = useI18n();
const { showAlert, showConfirm, showToast, routeBackOnError } = useI18nUIComponents();

const sessionId = String(props.f7route.query['sessionId'] || props.f7route.query['session_id'] || '').trim();
const confirming = ref(false);
const pendingConfirmation = shallowRef<ImportPreviewConfirmCommand | null>(null);
let previewActive = true;
const recommending = ref(false);
const selecting = ref(false);
const showFilterSheet = ref(false);
const editingRow = ref<MobileImportPreviewRow | null>(null);
const previewPages = useMobilePreviewPages({
    sessionId, formatAmountWithCurrency: formatAmountToLocalizedNumeralsWithCurrency, showToast,
    hasHistoryRewrite: row => !!historyOperation(row),
    showLoading, hideLoading, missingSession: () => { showAlert('Import session not found'); props.f7router.back(); }
});
const {
    rows, detailRow, loading, loadingError, currentPage, total, sessionTotalCount, pageCount, metadata, signalFilter, signalCounts,
    trackedRows, selectedRows, dirtySelectionRows, effectiveSelectedCount, trackedSelectedCount, selectedHistoryRewriteCount,
    filteredRows, invalidateReads, clearSelectionCache, applyRecord, applyResult
} = previewPages;
const actionsBusy = computed(() => loading.value || confirming.value || recommending.value || selecting.value || trackedRows.value.some(row => row.busy));
const confirmRetryLocked = computed(() => !!pendingConfirmation.value);
const interactionsLocked = computed(() => actionsBusy.value || confirmRetryLocked.value);

function reload(done?: () => void): Promise<void> {
    if (confirmRetryLocked.value) {
        done?.();
        return Promise.resolve();
    }
    return previewPages.reload(done);
}

function changePage(page: number): Promise<void> {
    if (interactionsLocked.value) return Promise.resolve();
    return previewPages.changePage(page);
}

function openFilterSheet(): void {
    if (!interactionsLocked.value) showFilterSheet.value = true;
}

function selectSignalFilter(value: MobileSignalFilter): void {
    if (interactionsLocked.value) return;
    signalFilter.value = value;
    showFilterSheet.value = false;
}

const signalFilterOptions: Array<{ title: string; value: MobileSignalFilter }> = [
    { title: 'All', value: null },
    { title: 'Parser', value: 'parser' },
    { title: 'Platform Duplicate', value: 'platform_duplicate' },
    { title: 'Transfer Match', value: 'transfer' },
    { title: 'History Rewrite', value: 'history' },
    { title: 'Learning Suggestion', value: 'learning' },
    { title: 'LLM Suggestion', value: 'llm' }
];

const activeSignalFilterLabel = computed<string | null>(() => (
    signalFilter.value === null
        ? null
        : (signalFilterOptions.find(option => option.value === signalFilter.value)?.title ?? null)
));

function rowTitle(row: MobileImportPreviewRow): string {
    return row.record.preview_counterparty || row.record.preview_payment_method || tt('Imported Transaction');
}

async function recommendSelected(): Promise<void> {
    if (interactionsLocked.value || !sessionId || selectedRows.value.length < 1) return;
    const previewIds = selectedRows.value.map(row => row.id);
    recommending.value = true;
    invalidateReads();
    try {
        const response = await services.llmPreviewRecommend({
            sessionId, actionScope: { kind: 'explicit_selected', preview_ids: previewIds }
        });
        const result = response.data?.result;
        let updated = false;
        for (const suggestion of result?.suggestions || []) {
            const preview = suggestion.preview as ImportPreviewRecord | undefined;
            const target = trackedRows.value.find(row => row.id === Number(suggestion.preview_id) && previewIds.includes(row.id));
            if (!target || !preview || Number(preview.id) !== target.id) continue;
            updated = applyRecord(target, preview, true) || updated;
        }
        if (updated) await reload();
        showToast(formatImportLlmCounts(result, tt) || tt('LLM preview recommendation completed, but no suggestions were generated'), 5000);
    } catch (error) {
        showToast(formatImportLlmError(error, tt) || tt('LLM preview recommendation failed'), 5000);
        const conflict = services.getImportPreviewRowVersionConflict(error);
        const target = conflict && trackedRows.value.find(row => row.id === Number(conflict.previewItem.id) && previewIds.includes(row.id));
        if (conflict && target) applyRecord(target, conflict.previewItem);
    } finally {
        recommending.value = false;
    }
}

function openHistoryBillDetail(historyBillId: number): void {
    if (historyBillId > 0) {
        props.f7router.navigate(`/transaction/detail?id=${encodeURIComponent(String(historyBillId))}`);
    }
}

function toggleRowSelection(row: MobileImportPreviewRow, event: Event): void {
    if (interactionsLocked.value) return;
    const target = rows.value.find(current => current.id === row.id) || row;
    target.selected = !!(event.target as HTMLInputElement | null)?.checked;
}

function isSelectionConflict(error: unknown): boolean {
    const response = (error as { response?: { status?: unknown; data?: { code?: unknown } } } | null)?.response;
    return response?.status === 409 || response?.data?.code === 'PREVIEW_SELECTION_CONFLICT';
}

async function applyVisibleSelection(action: 'select_all' | 'select_none'): Promise<void> {
    if (interactionsLocked.value) return;
    const nextSelected = action === 'select_all';
    if (total.value <= filteredRows.value.length || typeof services.applyImportPreviewSelectionAction !== 'function') {
        filteredRows.value.forEach(row => row.selected = nextSelected);
        return;
    }
    selecting.value = true;
    try {
        await services.applyImportPreviewSelectionAction({
            sessionId,
            selectionAction: action,
            filters: signalFilter.value ? { signal: signalFilter.value } : {},
            expectedSelectionHash: metadata.value.selection_hash,
            previewUpdates: buildPreviewUpdates()
        });
        clearSelectionCache();
        await reload();
    } catch (error) {
        showToast(error instanceof Error && error.message ? error.message : 'Failed to update selection');
        if (isSelectionConflict(error)) void reload();
    } finally {
        selecting.value = false;
    }
}

function selectAllVisible(): Promise<void> {
    return applyVisibleSelection('select_all');
}

function selectNoneVisible(): Promise<void> {
    return applyVisibleSelection('select_none');
}

function openRowSheet(row: MobileImportPreviewRow): void {
    if (interactionsLocked.value) return;
    detailRow.value = rows.value.find(current => current.id === row.id) || row;
}

function setEditingBusy(busy: boolean) {
    if (editingRow.value) editingRow.value.busy = busy;
    if (busy) invalidateReads();
}
function editorRebase(preview: ImportPreviewRecord) {
    if (editingRow.value) applyRecord(editingRow.value, preview);
}
function editorSaved(preview: ImportPreviewRecord) {
    editorRebase(preview);
    setEditingBusy(false);
    editingRow.value = null;
    void reload();
}

function historyOperation(row: MobileImportPreviewRow): ImportPreviewHistoryRewriteAcknowledgementOperation | null {
    const reconciliation = row.record.matching?.reconciliation;
    return buildImportPreviewHistoryRewriteOperationAcknowledgement(row.id, {
        reconciliationPlannedOperation: reconciliation?.planned_operation,
        reconciliationHistoryBillId: reconciliation?.history_bill_id,
        reconciliationHistoryBillVersion: reconciliation?.history_bill_version,
        reconciliationOperationId: reconciliation?.operation_id,
        reconciliationAcknowledgementToken: reconciliation?.acknowledgement_token
    });
}
function buildPreviewUpdates(): ImportPreviewPatchPayload[] {
    return dirtySelectionRows.value.map(row => ({
        id: row.id,
        expected_row_version: withImportPreviewRowVersion({ sessionId }, row.record.row_version).rowVersion,
        selected: row.selected
    }));
}
async function confirmSelected(): Promise<void> {
    if (actionsBusy.value || (!pendingConfirmation.value && effectiveSelectedCount.value < 1)) return;
    confirming.value = true;
    try {
        let command = pendingConfirmation.value;
        let message = tt('Retry the same import confirmation');
        if (!command) {
            const previewUpdates = buildPreviewUpdates();
            const scope = captureImportConfirmScope({
                sessionId,
                previewUpdates,
                preserveUnpatchedSelection: true
            });
            const plan = (await services.prepareImportConfirmPlan(scope)).data.result;
            command = buildReviewedImportConfirmCommand(scope, plan);
            if (plan.selected_count < 1) {
                showToast('No data to import');
                return;
            }
            const details = importConfirmHistoryDetails(plan);
            message = tt('format.misc.confirmImportTransactions', { count: plan.selected_count });
            if (details.length) message += ' — ' + tt('History Rewrite') + ': ' + details.join('；');
        }
        if (!previewActive) return;
        const accepted = await new Promise<boolean>(resolve => {
            showConfirm(message, () => resolve(true), () => resolve(false));
        });
        if (accepted && previewActive) await confirmSelectedNow(command);
    } catch (error) {
        if (previewActive) showImportConfirmError(error);
    } finally {
        confirming.value = false;
    }
}

async function confirmSelectedNow(command: ImportPreviewConfirmCommand): Promise<void> {
    try {
        await services.confirmImportPreview(command);
        pendingConfirmation.value = null;
        invalidateImportCompletionStores();
        if (!previewActive) return;
        showToast('Import completed');
        props.f7router.back();
    } catch (error) {
        pendingConfirmation.value = isUncertainImportConfirmError(error) ? command : null;
        if (pendingConfirmation.value) {
            showFilterSheet.value = false;
            detailRow.value = null;
            editingRow.value = null;
        }
        if (!previewActive) return;
        if (pendingConfirmation.value) {
            showToast('Import result unknown. Retry the same confirmation.');
        } else {
            showImportConfirmError(error);
        }
    }
}

function showImportConfirmError(error: unknown): void {
    const conflict = services.getImportPreviewRowVersionConflict(error);
    const target = conflict && trackedRows.value.find(row => row.id === Number(conflict.previewItem.id));
    if (conflict && target) applyRecord(target, conflict.previewItem, true);
    const conflictMessage = formatImportConfirmConflictMessage(error, 'mobile');
    if (conflictMessage) {
        showToast(conflictMessage);
        void reload();
        return;
    }
    showToast(error instanceof Error ? error.message : 'Failed to confirm import preview');
}

const { reviewTransfer, reviewLearning, reviewLlm, reclassify } = createMobileImportReview({
    sessionId,
    blocked: () => interactionsLocked.value,
    invalidateReads,
    reload,
    showToast,
    applyConflict: (row, preview) => { applyRecord(row, preview); },
    applyResult
});

onBeforeUnmount(() => {
    previewActive = false;
    invalidateReads();
});

onMounted(() => {
    routeBackOnError(props.f7router, loadingError);
    void reload();
});
</script>

<style scoped src="./import-preview/ImportPreviewPage.scss"></style>
