<template>
    <f7-page class="finance-mobile" ptr data-testid="mobile.action-center.page" @ptr:refresh="refresh" @page:afterin="load">
        <f7-navbar>
            <f7-nav-left :back-link="tt('Back')" />
            <f7-nav-title :title="tt('Action Center')" />
        </f7-navbar>


        <f7-block strong inset class="action-center-overview">
            <div class="action-center-overview-label">{{ tt('Pending Actions') }}</div>
            <div class="action-center-count" data-testid="action-center.pending-count">{{ sourcesLoaded && !loading && !hasSourceErrors ? summary.total : '—' }}</div>
            <div v-if="loading || !sourcesLoaded" role="status"><f7-preloader :size="18" /> {{ tt('Loading') }}</div>
            <div v-else-if="hasSourceErrors" role="status" class="action-center-error">{{ tt('Failed to load action center') }}</div>
            <f7-button outline :disabled="loading || detecting" :preloader="loading" @click="load">{{ tt('Refresh') }}</f7-button>
        </f7-block>

        <f7-list strong inset dividers class="action-center-controls">
            <f7-list-item
                link="#"
                :title="tt('Analysis Range')"
                :after="tt('Month count', { count: months })"
                @click="showMonthSelection = true"
            >
                <list-item-selection-popup
                    v-model="months"
                    v-model:show="showMonthSelection"
                    value-type="item"
                    key-field="value"
                    value-field="value"
                    title-field="title"
                    :title="tt('Analysis Range')"
                    :items="monthOptions"
                />
            </f7-list-item>
        </f7-list>

        <f7-block v-if="error" strong inset class="action-center-error" role="alert">{{ tt(error) }}</f7-block>

        <f7-block v-if="detectResult" strong inset class="action-center-notice" role="status">
            {{ tt('Recurring detection result', {
                detected: detectResult.detected,
                created: detectResult.created,
                updated: detectResult.updated
            }) }}
        </f7-block>

        <f7-block v-if="sourcesLoaded && !loading && !hasSourceErrors && !summary.hasWork" strong inset class="action-center-empty text-align-center">
            <f7-icon f7="checkmark_circle" color="green" size="28" />
            <p>{{ tt('No pending analysis or import actions') }}</p>
        </f7-block>

        <f7-block-title v-if="writeRecoveryItems.length || writeRecoveryError">{{ tt('Unconfirmed Write Receipts') }}</f7-block-title>
        <f7-block v-if="writeRecoveryError"><p role="status">{{ tt(writeRecoveryError) }}</p><f7-button :disabled="loading" @click="load">{{ tt('Retry') }}</f7-button></f7-block>
        <f7-list v-if="writeRecoveryItems.length" strong inset dividers media-list data-testid="action-center.write-recovery">
            <f7-list-item
                v-for="item in writeRecoveryItems"
                :key="item.key"
                :title="tt(resolveWriteOperationResourceLabel(item.path))"
                :subtitle="`${item.method} ${item.path} · ${formatWriteState(item)}`"
                :text="tt(writeRecoveryStateHint(item.state))"
            >
                <template #media><f7-icon f7="exclamationmark_shield" /></template>
                <template #footer>
                    <div class="action-center-mobile-actions">
                        <f7-button outline @click="inspectWriteRecovery(item)">
                            {{ tt('View Records') }}
                        </f7-button>
                        <f7-button
                            v-if="item.state === 'unverified'"
                            fill
                            :disabled="loading"
                            @click="load"
                        >
                            {{ tt('Retry') }}
                        </f7-button>
                        <f7-button
                            v-else
                            fill
                            :preloader="reviewingWriteKey === item.key"
                            :disabled="loading || reviewingWriteKey !== null"
                            @click="confirmWriteRecovery(item.key)"
                        >
                            {{ tt('Mark Reviewed') }}
                        </f7-button>
                    </div>
                </template>
            </f7-list-item>
        </f7-list>

        <f7-block-title v-if="importActions.length || importError">{{ tt('Unfinished import session found') }}</f7-block-title>
        <f7-block v-if="importError"><p role="status">{{ tt(importError) }}</p><f7-button :disabled="loading" @click="load">{{ tt('Retry') }}</f7-button></f7-block>
        <f7-list v-if="importActions.length" strong inset dividers media-list data-testid="action-center.imports">
            <f7-list-item v-for="action in importActions" :key="action.key" link="#" :title="action.createdAt"
                          :subtitle="`${tt('Transactions')}: ${action.previewCount}`" :after="tt('Review')" @click="reviewImport(action)" />
        </f7-list>
        <div class="action-center-section-heading">
            <f7-block-title>{{ tt('Anomaly Insights') }} · {{ sourcesLoaded && !loading && !anomalyError ? summary.anomalyCount : '—' }}</f7-block-title>
            <f7-button
                v-if="dismissedAnomalyCount > 0"
                small
                data-testid="action-center.anomalies.restore-dismissed"
                @click="restoreDismissedAnomalies"
            >
                {{ tt('Restore dismissed ({count})', { count: dismissedAnomalyCount }) }}
            </f7-button>
        </div>
        <f7-block v-if="anomalyError"><p role="status">{{ tt(anomalyError) }}</p><f7-button :disabled="loading" @click="load">{{ tt('Retry') }}</f7-button></f7-block>
        <f7-list v-if="visibleAnomalies.length" strong inset dividers media-list>
            <f7-list-item
                v-for="anomaly in visibleAnomalies"
                :key="anomaly.key"
                :title="tt(anomalyTitle(anomaly.type))"
                :subtitle="anomalyContext(anomaly)"
                :text="anomalyDetails(anomaly)"
            >
                <template #media>
                    <f7-icon :f7="anomalyIcon(anomaly.type)" />
                </template>
                <template #footer>
                    <div class="action-center-mobile-actions">
                        <f7-button
                            outline
                            small
                            data-testid="action-center.anomalies.review"
                            @click="reviewAnomaly(anomaly)"
                        >
                            {{ tt('Review') }}
                        </f7-button>
                        <f7-button
                            small
                            data-testid="action-center.anomalies.dismiss"
                            @click="dismissAnomaly(anomaly.key)"
                        >
                            {{ tt('Dismiss') }}
                        </f7-button>
                    </div>
                </template>
            </f7-list-item>
        </f7-list>
        <f7-block v-else-if="sourcesLoaded && !loading && !anomalyError && summary.hasWork" strong inset class="action-center-empty">
            {{ tt('No anomalies detected') }}
        </f7-block>

        <f7-block-title>{{ tt('Recurring Suggestions') }}</f7-block-title>
        <f7-block strong inset class="action-center-recurring-controls">
            <f7-button fill :preloader="detecting" :disabled="loading || detecting || mutatingSuggestionId !== null" @click="detectRecurring">{{ tt('Discover Patterns') }}</f7-button>
            <f7-segmented strong>
                <f7-button :text="`${tt('Pending')} (${sourcesLoaded && !loading && !pendingError ? pendingTotal : '—'})`" :active="recurringView === 'pending'" @click="recurringView = 'pending'" />
                <f7-button :text="`${tt('Review History')} (${historyTotal ?? '—'})`" :active="recurringView === 'history'" @click="recurringView = 'history'" />
            </f7-segmented>
        </f7-block>
        <f7-list v-if="recurringView === 'pending' && recurringSuggestions.length" strong inset dividers media-list>
            <f7-list-item
                v-for="suggestion in recurringSuggestions"
                :key="suggestion.id"
                :title="suggestion.name || suggestion.counterparty"
                :subtitle="suggestion.counterparty || suggestion.description"
                :text="recurringDetails(suggestion)"
            >
                <template #media><f7-icon f7="calendar_badge_clock" /></template>
                <template #footer>
                    <div class="action-center-mobile-actions">
                        <f7-button
                            fill
                            :preloader="mutatingSuggestionId === suggestion.id"
                            :disabled="loading || pendingLoading || detecting || mutatingSuggestionId !== null"
                            @click="acceptRecurring(suggestion.id)"
                        >
                            {{ tt('Accept') }}
                        </f7-button>
                        <f7-button
                            outline
                            :disabled="loading || pendingLoading || detecting || mutatingSuggestionId !== null"
                            @click="rejectRecurring(suggestion.id)"
                        >
                            {{ tt('Ignore') }}
                        </f7-button>
                    </div>
                </template>
            </f7-list-item>
        </f7-list>
        <f7-block v-else-if="recurringView === 'pending' && sourcesLoaded && !loading && !pendingLoading && !pendingError && summary.hasWork" strong inset class="action-center-empty">
            {{ tt('No pending recurring suggestions') }}
        </f7-block>
        <f7-block v-if="recurringView === 'pending' && pendingLoading && !recurringSuggestions.length" role="status"><f7-preloader :size="18" /> {{ tt('Loading') }}</f7-block>
        <f7-block v-if="recurringView === 'pending' && pendingError"><p role="status">{{ tt(pendingError) }}</p><f7-button :disabled="loading" @click="load">{{ tt('Retry') }}</f7-button></f7-block>
        <f7-list v-if="recurringView === 'history' && recurringHistory.length" strong inset dividers media-list>
            <f7-list-item
                v-for="suggestion in recurringHistory"
                :key="suggestion.id"
                :title="suggestion.name || suggestion.counterparty"
                :subtitle="suggestion.counterparty || suggestion.description"
                :text="recurringDetails(suggestion)"
                :after="recurringStatusLabel(suggestion)"
            >
                <template #media><f7-icon f7="clock_arrow_circlepath" /></template>
            </f7-list-item>
        </f7-list>
        <f7-block v-else-if="recurringView === 'history' && historyLoaded && !historyLoading && !historyError" strong inset class="action-center-empty">
            {{ tt('No recurring suggestion history') }}
        </f7-block>

        <f7-block v-if="recurringView === 'pending' && pendingHasMore">
            <f7-button :preloader="pendingLoading" :disabled="loading || pendingLoading || mutatingSuggestionId !== null"
                       @click="loadMorePending">{{ tt('Load More') }}</f7-button>
        </f7-block>
        <f7-block v-if="recurringView === 'history' && historyLoading" role="status"><f7-preloader :size="18" /> {{ tt('Loading') }}</f7-block>
        <f7-block v-if="recurringView === 'history' && !historyLoading">
            <p v-if="historyError" role="status">{{ tt(historyError) }}</p>
            <f7-button v-if="historyHasMore || !historyLoaded || historyError"
                       :preloader="historyLoading" :disabled="historyLoading" @click="loadHistory">
                {{ tt(historyError ? 'Retry' : 'Load More') }}
            </f7-button>
        </f7-block>
        <occurrence-panel />
    </f7-page>
</template>

<script setup lang="ts">
import OccurrencePanel from '@/views/mobile/templates/OccurrencePanel.vue';
import { computed, ref, watch } from 'vue';
import type { Router } from 'framework7/types';

import { useI18n } from '@/locales/helpers.ts';
import type { RecurringSuggestion } from '@/models/recurring_suggestion.ts';
import {
    buildAnomalyActionTarget,
    writeRecoveryStateHint,
    writeRecoveryStateLabel,
    type ActionCenterAnomaly,
    type ActionCenterAnomalyType
} from '@/views/base/action-center/actionCenterModel.ts';
import { useActionCenter } from '@/views/base/action-center/useActionCenter.ts';
import type { ImportAction } from '@/views/base/action-center/actionCenterModel.ts';
import {
    resolveWriteOperationResourceLabel,
    resolveWriteOperationTarget,
    type WriteRecoveryItem
} from '@/lib/writeRecovery.ts';

const props = defineProps<{ f7router: Router.Router }>();
const { tt, formatAmountToLocalizedNumerals } = useI18n();
const showMonthSelection = ref(false);
const recurringView = ref<'pending' | 'history'>('pending');
const monthOptions = computed(() => [3, 6, 12].map(value => ({
    value,
    title: tt('Month count', { count: value })
})));
const {
    months,
    loading,
    detecting,
    mutatingSuggestionId,
    error,
    detectResult,
    visibleAnomalies,
    dismissedAnomalyCount,
    dismissAnomaly,
    restoreDismissedAnomalies,
    recurringSuggestions,
    recurringHistory,
    importActions, writeRecoveryItems, reviewingWriteKey,
    anomalyError, pendingError, importError, writeRecoveryError, sourcesLoaded, hasSourceErrors,
    pendingTotal, pendingHasMore, pendingLoading,
    historyLoaded, historyLoading, historyError, historyTotal, historyHasMore,
    loadMorePending, loadHistory,
    summary,
    load,
    detectRecurring,
    acceptRecurring,
    rejectRecurring,
    confirmWriteRecovery
} = useActionCenter(recurringView);

function anomalyTitle(type: ActionCenterAnomalyType): string {
    if (type === 'large_transaction') return 'Large Transaction';
    if (type === 'duplicate_charge') return 'Possible Duplicate';
    return 'Category Spike';
}

function anomalyIcon(type: ActionCenterAnomalyType): string {
    if (type === 'large_transaction') return 'exclamationmark_circle';
    if (type === 'duplicate_charge') return 'doc_on_doc';
    return 'chart_bar_alt_fill';
}

function anomalyContext(anomaly: ActionCenterAnomaly): string {
    return anomaly.counterparty || anomaly.description || anomaly.category || tt('Transaction');
}

function formatAmount(value: number): string {
    return formatAmountToLocalizedNumerals(value);
}

function anomalyDetails(anomaly: ActionCenterAnomaly): string {
    return [anomaly.occurredOn, anomaly.amountCents ? formatAmount(anomaly.amountCents) : '']
        .filter(Boolean)
        .join(' · ');
}

function recurringDetails(suggestion: RecurringSuggestion): string {
    const amount = formatAmount(suggestion.amountCents);
    const confidence = `${tt('Confidence')} ${Math.round(suggestion.confidenceScore * 100)}%`;
    const nextDate = suggestion.suggestedNextDate
        ? `${tt('Next Date')}: ${suggestion.suggestedNextDate}`
        : '';
    return [amount, confidence, nextDate].filter(Boolean).join(' · ');
}

function recurringStatusLabel(suggestion: RecurringSuggestion): string {
    if (suggestion.status === 'accepted') return tt('Accepted');
    if (suggestion.status === 'rejected') return tt('Rejected');
    return '';
}

function reviewAnomaly(anomaly: ActionCenterAnomaly): void {
    props.f7router.navigate(buildAnomalyActionTarget(anomaly, 'mobile') as string);
}

function reviewImport(action: ImportAction): void {
    props.f7router.navigate(`/transaction/import/preview?sessionId=${encodeURIComponent(action.sessionId)}`);
}

function formatWriteState(item: WriteRecoveryItem): string {
    const label = writeRecoveryStateLabel(item);
    return label.params ? tt(label.key, label.params) : tt(label.key);
}

function inspectWriteRecovery(item: WriteRecoveryItem): void {
    props.f7router.navigate(resolveWriteOperationTarget(item.path, 'mobile') as string);
}

async function refresh(done?: () => void): Promise<void> {
    await load();
    done?.();
}

watch(months, () => load());
</script>

<style scoped>
.action-center-error {
    color: var(--f7-color-red);
}

.action-center-notice {
    color: var(--f7-color-blue);
}

.action-center-controls :deep(.item-title) {
    flex-shrink: 0;
}

.action-center-controls :deep(.item-after) {
    min-width: 0;
}

.action-center-overview {
    display: grid;
    gap: 8px;
}

.action-center-count {
    font-size: 32px;
    font-weight: 600;
    line-height: 1.15;
}

.action-center-overview-label {
    color: var(--f7-list-item-subtitle-text-color);
}

.action-center-recurring-controls {
    display: grid;
    gap: 12px;
}

.action-center-recurring-controls :deep(.segmented) {
    width: 100%;
}

.action-center-recurring-controls :deep(.segmented .button) {
    white-space: normal;
    line-height: 1.2;
}

.action-center-empty {
    overflow-wrap: anywhere;
}

.action-center-section-heading {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-inline-end: 16px;
}

.action-center-mobile-actions {
    display: flex;
    gap: 8px;
    margin-top: 10px;
}

.action-center-mobile-actions .button {
    flex: 1 1 0;
}

</style>
