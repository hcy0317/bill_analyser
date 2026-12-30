<template>
    <v-row class="match-height finance-workspace action-center" data-testid="desktop.action-center.page">
        <v-col cols="12" class="action-center-summary-col">
            <v-card class="action-center-summary-card">
                <v-card-title class="finance-page-header title-and-toolbar d-flex align-center flex-wrap ga-2">
                    <span>{{ tt('Action Center') }}</span>
                    <v-spacer />
                    <div class="action-center-toolbar-controls">
                        <v-select
                            v-model="months"
                            :items="monthOptions"
                            :label="tt('Analysis Range')"
                            variant="outlined"
                            density="compact"
                            hide-details
                            class="action-center-months"
                        />
                        <v-btn
                            variant="outlined"
                            color="default"
                            :loading="detecting"
                            :disabled="loading"
                            @click="detectRecurring"
                        >
                            <v-icon start :icon="mdiMagnifyScan" />
                            {{ tt('Discover Patterns') }}
                        </v-btn>
                        <v-btn
                            density="compact"
                            color="default"
                            variant="text"
                            size="24"
                            class="ms-1"
                            :icon="true"
                            :loading="loading"
                            :disabled="detecting"
                            :aria-label="tt('Refresh')"
                            @click="refreshAll"
                        >
                            <template #loader>
                                <v-progress-circular indeterminate size="20" />
                            </template>
                            <v-icon :icon="mdiRefresh" size="24" />
                            <v-tooltip activator="parent">{{ tt('Refresh') }}</v-tooltip>
                        </v-btn>
                    </div>
                </v-card-title>
                <v-progress-linear v-if="loading" indeterminate color="primary" height="2" />
                <v-divider />
                <div v-if="error || detectResult" class="action-center-notices">
                    <div v-if="error" role="alert" class="finance-notice finance-notice--error">
                        <span>{{ tt(error) }}</span>
                        <v-btn variant="text" color="default" size="small" @click="error = null">{{ tt('Close') }}</v-btn>
                    </div>
                    <div v-if="detectResult" role="status" class="finance-notice finance-notice--success">
                        <span>{{ tt('Recurring detection result', {
                            detected: detectResult.detected,
                            created: detectResult.created,
                            updated: detectResult.updated
                        }) }}</span>
                        <v-btn variant="text" color="default" size="small" @click="detectResult = null">{{ tt('Close') }}</v-btn>
                    </div>
                </div>
                <div class="finance-summary-row">
                    <div class="finance-summary-cell">
                        <span class="finance-summary-label">{{ tt('Pending Actions') }}</span>
                        <span
                            class="finance-summary-value finance-tabular"
                            :class="sourcesLoaded && !hasSourceErrors ? (totalPendingCount > 0 ? 'text-primary' : 'text-success') : ''"
                            data-testid="action-center.pending-count"
                        >
                            {{ sourcesLoaded && !hasSourceErrors ? totalPendingCount : '—' }}
                        </span>
                        <span v-if="sourcesLoaded && !writeRecoveryError && summary.writeRecoveryCount > 0" class="finance-summary-sub">
                            {{ tt('Write Receipts') }} {{ summary.writeRecoveryCount }}
                        </span>
                        <span v-if="sourcesLoaded && !importError && summary.importCount > 0" class="finance-summary-sub">
                            {{ tt('Import') }} {{ summary.importCount }}
                        </span>
                    </div>
                    <div class="finance-summary-cell">
                        <span class="finance-summary-label">{{ tt('Anomaly Insights') }}</span>
                        <span class="finance-summary-value finance-tabular">
                            {{ sourcesLoaded && !anomalyError ? summary.anomalyCount : '—' }}
                        </span>
                    </div>
                    <div class="finance-summary-cell">
                        <span class="finance-summary-label">{{ tt('Recurring Suggestions') }}</span>
                        <span class="finance-summary-value finance-tabular">
                            {{ sourcesLoaded && !pendingError ? summary.recurringCount : '—' }}
                        </span>
                    </div>
                    <div class="finance-summary-cell">
                        <span class="finance-summary-label">{{ tt('Due Occurrences') }}</span>
                        <span class="finance-summary-value finance-tabular">
                            {{ pendingOccurrenceCount !== null ? pendingOccurrenceCount : '—' }}
                        </span>
                    </div>
                </div>
                <div class="action-center-focus-bar" data-testid="action-center.focus">
                    <template v-if="writeRecoveryItems[0]">
                        <div class="action-center-focus-copy">
                            <div class="d-flex align-center flex-wrap ga-2">
                                <v-chip size="x-small" :color="writeRecoveryStateColor(writeRecoveryItems[0].state)" variant="outlined">
                                    {{ tt('Priority') }}
                                </v-chip>
                                <span class="text-body-2 font-weight-medium">{{ tt('Unconfirmed Write Receipts') }}</span>
                            </div>
                            <p class="text-caption text-medium-emphasis mt-1 mb-0">
                                {{ tt(resolveWriteOperationResourceLabel(writeRecoveryItems[0].path)) }} · {{ writeRecoveryItems[0].method }} {{ writeRecoveryItems[0].path }} · {{ formatWriteState(writeRecoveryItems[0]) }}
                            </p>
                        </div>
                        <div class="d-flex flex-wrap ga-2">
                            <v-btn variant="outlined" color="default" size="small" :append-icon="mdiArrowRight" @click="inspectWriteRecovery(writeRecoveryItems[0])">
                                {{ tt('View Records') }}
                            </v-btn>
                            <v-btn
                                v-if="writeRecoveryItems[0].state !== 'unverified'"
                                variant="outlined"
                                color="primary"
                                size="small"
                                :loading="reviewingWriteKey === writeRecoveryItems[0].key"
                                :disabled="loading || reviewingWriteKey !== null"
                                @click="confirmWriteRecovery(writeRecoveryItems[0].key)"
                            >
                                {{ tt('Mark Reviewed') }}
                            </v-btn>
                        </div>
                    </template>
                    <template v-else-if="priorityAnomaly">
                        <div class="action-center-focus-copy">
                            <div class="d-flex align-center flex-wrap ga-2">
                                <v-chip size="x-small" :color="severityColor(priorityAnomaly.severity)" variant="outlined">
                                    {{ tt('Priority') }}
                                </v-chip>
                                <span class="text-body-2 font-weight-medium">{{ tt(anomalyTitle(priorityAnomaly.type)) }}</span>
                            </div>
                            <p class="text-caption text-medium-emphasis mt-1 mb-0">
                                {{ anomalyContext(priorityAnomaly) }}
                                <span v-if="priorityAnomaly.amountCents" class="finance-tabular font-weight-medium"> · {{ formatAmount(priorityAnomaly.amountCents) }}</span>
                                <span v-if="priorityAnomaly.message"> · {{ priorityAnomaly.message }}</span>
                            </p>
                        </div>
                        <v-btn variant="outlined" color="default" size="small" :append-icon="mdiArrowRight" @click="reviewAnomaly(priorityAnomaly)">
                            {{ tt('Review') }}
                        </v-btn>
                    </template>
                    <template v-else-if="importActions[0]">
                        <div class="action-center-focus-copy">
                            <div class="d-flex align-center flex-wrap ga-2">
                                <v-chip size="x-small" color="warning" variant="outlined">{{ tt('Priority') }}</v-chip>
                                <span class="text-body-2 font-weight-medium">{{ tt('Unfinished import session found') }}</span>
                            </div>
                            <p class="text-caption text-medium-emphasis mt-1 mb-0 finance-tabular">
                                {{ importActions[0].createdAt }} · {{ tt('Items pending review', { count: importActions[0].previewCount }) }}
                            </p>
                        </div>
                        <v-btn variant="outlined" color="default" size="small" :append-icon="mdiArrowRight" :disabled="openingImport" @click="reviewImport(importActions[0])">
                            {{ tt('Continue') }}
                        </v-btn>
                    </template>
                    <template v-else-if="recurringSuggestions[0]">
                        <div class="action-center-focus-copy">
                            <div class="d-flex align-center flex-wrap ga-2">
                                <v-chip size="x-small" color="primary" variant="outlined">{{ tt('Priority') }}</v-chip>
                                <span class="text-body-2 font-weight-medium">{{ recurringSuggestions[0].name || recurringSuggestions[0].counterparty }}</span>
                            </div>
                            <p class="text-caption text-medium-emphasis mt-1 mb-0 finance-tabular">
                                {{ tt('Recurring Suggestions') }} · {{ formatAmount(recurringSuggestions[0].amountCents) }} · {{ tt('Confidence') }} {{ formatPercent(recurringSuggestions[0].confidenceScore) }}
                            </p>
                        </div>
                        <div class="d-flex flex-wrap ga-2">
                            <v-btn variant="outlined" color="primary" size="small" :loading="mutatingSuggestionId === recurringSuggestions[0].id" :disabled="mutatingSuggestionId !== null" @click="handleAcceptRecurring(recurringSuggestions[0].id)">
                                {{ tt('Accept') }}
                            </v-btn>
                            <v-btn variant="text" color="default" size="small" :disabled="mutatingSuggestionId !== null" @click="rejectRecurring(recurringSuggestions[0].id)">
                                {{ tt('Ignore') }}
                            </v-btn>
                        </div>
                    </template>
                    <template v-else-if="sourcesLoaded && !loading && !hasSourceErrors && !summary.hasWork">
                        <div class="action-center-focus-copy">
                            <span class="text-body-2 font-weight-medium text-medium-emphasis" role="status">
                                {{ tt('No pending analysis or import actions') }}
                            </span>
                        </div>
                        <v-btn variant="outlined" color="default" size="small" :loading="detecting" @click="detectRecurring">
                            {{ tt('Discover Patterns') }}
                        </v-btn>
                    </template>
                    <template v-else>
                        <div class="action-center-focus-copy">
                            <span class="text-body-2 font-weight-medium">{{ tt(loading ? 'Loading' : 'Pending Actions') }}</span>
                        </div>
                        <v-btn v-if="hasSourceErrors" variant="outlined" color="default" size="small" :disabled="loading" @click="refreshAll">
                            {{ tt('Retry') }}
                        </v-btn>
                    </template>
                </div>
            </v-card>
        </v-col>

        <v-col cols="12" class="action-center-workspace-col">
            <v-row class="match-height action-center-workspace">
                <v-col cols="12" lg="7" class="d-flex flex-column ga-4 action-center-column">
                    <v-card v-if="writeRecoveryItems.length || writeRecoveryError" class="action-center-import-card" data-testid="action-center.write-recovery">
                        <v-card-title class="finance-page-header d-flex align-center flex-wrap ga-2">
                            <span>{{ tt('Unconfirmed Write Receipts') }}</span>
                            <v-chip v-if="writeRecoveryItems.length" size="x-small" color="warning" variant="outlined" class="finance-tabular">
                                {{ writeRecoveryItems.length }}
                            </v-chip>
                        </v-card-title>
                        <v-divider />
                        <v-card-text class="finance-page-body">
                            <div v-if="writeRecoveryError" role="status" class="finance-notice finance-notice--warning mb-3">
                                <span>{{ tt(writeRecoveryError) }}</span>
                                <v-btn variant="text" color="default" size="small" :disabled="loading" @click="load">{{ tt('Retry') }}</v-btn>
                            </div>
                            <v-list v-if="writeRecoveryItems.length" lines="three" class="pa-0 bg-transparent">
                                <template v-for="(item, index) in writeRecoveryItems" :key="item.key">
                                    <v-divider v-if="index > 0" class="my-1" />
                                    <v-list-item class="px-0 py-2">
                                        <v-list-item-title class="font-weight-medium d-flex align-center flex-wrap ga-2">
                                            <span>{{ tt(resolveWriteOperationResourceLabel(item.path)) }}</span>
                                            <v-chip size="x-small" :color="writeRecoveryStateColor(item.state)" variant="outlined">
                                                {{ formatWriteState(item) }}
                                            </v-chip>
                                        </v-list-item-title>
                                        <v-list-item-subtitle class="finance-tabular">
                                            {{ item.method }} {{ item.path }}
                                        </v-list-item-subtitle>
                                        <v-list-item-subtitle class="action-center-subtitle text-caption mt-1">
                                            {{ tt(writeRecoveryStateHint(item.state)) }}
                                        </v-list-item-subtitle>
                                        <template #append>
                                            <div class="d-flex flex-wrap ga-2">
                                                <v-btn variant="text" color="default" size="small" @click="inspectWriteRecovery(item)">
                                                    {{ tt('View Records') }}
                                                </v-btn>
                                                <v-btn
                                                    v-if="item.state === 'unverified'"
                                                    variant="outlined"
                                                    color="default"
                                                    size="small"
                                                    :disabled="loading"
                                                    @click="load"
                                                >
                                                    {{ tt('Retry') }}
                                                </v-btn>
                                                <v-btn
                                                    v-else
                                                    variant="outlined"
                                                    color="primary"
                                                    size="small"
                                                    :loading="reviewingWriteKey === item.key"
                                                    :disabled="loading || reviewingWriteKey !== null"
                                                    @click="confirmWriteRecovery(item.key)"
                                                >
                                                    {{ tt('Mark Reviewed') }}
                                                </v-btn>
                                            </div>
                                        </template>
                                    </v-list-item>
                                </template>
                            </v-list>
                        </v-card-text>
                    </v-card>

                    <v-card v-if="importActions.length || importError" class="action-center-import-card" data-testid="action-center.imports">
                        <v-card-title class="finance-page-header d-flex align-center flex-wrap ga-2">
                            <span>{{ tt('Unfinished import session found') }}</span>
                            <v-chip v-if="importActions.length" size="x-small" color="warning" variant="outlined" class="finance-tabular">
                                {{ importActions.length }}
                            </v-chip>
                        </v-card-title>
                        <v-divider />
                        <v-card-text class="finance-page-body">
                            <div v-if="importError" role="status" class="finance-notice finance-notice--warning mb-3">
                                <span>{{ tt(importError) }}</span>
                                <v-btn variant="text" color="default" size="small" :disabled="loading" @click="load">{{ tt('Retry') }}</v-btn>
                            </div>
                            <v-list v-if="importActions.length" class="pa-0 bg-transparent">
                                <template v-for="(action, index) in importActions" :key="action.key">
                                    <v-divider v-if="index > 0" class="my-1" />
                                    <v-list-item class="px-0 py-2">
                                        <v-list-item-title class="font-weight-medium finance-tabular">
                                            {{ action.createdAt }}
                                        </v-list-item-title>
                                        <v-list-item-subtitle class="finance-tabular">
                                            {{ tt('Items pending review', { count: action.previewCount }) }}
                                        </v-list-item-subtitle>
                                        <template #append>
                                            <v-btn variant="outlined" color="default" size="small" :disabled="openingImport" @click="reviewImport(action)">
                                                {{ tt('Review') }}
                                            </v-btn>
                                        </template>
                                    </v-list-item>
                                </template>
                            </v-list>
                        </v-card-text>
                    </v-card>

                    <v-card class="action-center-section-card" aria-labelledby="anomaly-actions-title">
                        <v-card-title class="finance-page-header d-flex align-center flex-wrap ga-2">
                            <h2 id="anomaly-actions-title" class="action-center-section-title">
                                {{ tt('Anomaly Insights') }}
                            </h2>
                            <v-chip size="x-small" :color="summary.anomalyCount > 0 ? 'error' : 'default'" variant="outlined" class="finance-tabular">
                                {{ summary.anomalyCount }}
                            </v-chip>
                            <v-spacer />
                            <v-btn
                                v-if="dismissedAnomalyCount > 0"
                                variant="text"
                                size="small"
                                color="default"
                                data-testid="action-center.anomalies.restore-dismissed"
                                @click="restoreDismissedAnomalies"
                            >
                                {{ tt('Restore dismissed ({count})', { count: dismissedAnomalyCount }) }}
                            </v-btn>
                        </v-card-title>
                        <v-divider />
                        <v-card-text class="finance-page-body action-center-section-body">
                            <div v-if="anomalyError" role="status" class="finance-notice finance-notice--warning mb-3">
                                <span>{{ tt(anomalyError) }}</span>
                            </div>
                            <v-list v-if="prioritizedAnomalies.length" lines="three" class="pa-0 bg-transparent">
                                <template v-for="(anomaly, index) in prioritizedAnomalies" :key="anomaly.key">
                                    <v-divider v-if="index > 0" class="my-1" />
                                    <v-list-item class="px-0 py-2">
                                        <template #prepend>
                                            <v-icon :icon="anomalyIcon(anomaly.type)" :color="severityColor(anomaly.severity)" size="20" class="me-3" />
                                        </template>
                                        <v-list-item-title class="font-weight-medium d-flex align-center flex-wrap ga-2">
                                            <span>{{ tt(anomalyTitle(anomaly.type)) }}</span>
                                            <span v-if="anomaly.amountCents" class="text-body-2 font-weight-medium finance-tabular">
                                                · {{ formatAmount(anomaly.amountCents) }}
                                            </span>
                                        </v-list-item-title>
                                        <v-list-item-subtitle class="action-center-subtitle">
                                            {{ anomalyContext(anomaly) }}
                                            <span v-if="anomaly.occurredOn" class="finance-tabular"> · {{ anomaly.occurredOn }}</span>
                                        </v-list-item-subtitle>
                                        <v-list-item-subtitle v-if="anomaly.message" class="action-center-subtitle text-caption mt-1">
                                            {{ anomaly.message }}
                                        </v-list-item-subtitle>
                                        <template #append>
                                            <div class="d-flex align-center ga-1">
                                                <v-btn
                                                    variant="text"
                                                    color="default"
                                                    size="small"
                                                    data-testid="action-center.anomalies.dismiss"
                                                    @click="dismissAnomaly(anomaly.key)"
                                                >
                                                    <v-icon start :icon="mdiCheck" size="16" />
                                                    {{ tt('Dismiss') }}
                                                </v-btn>
                                                <v-btn variant="text" color="default" size="small" @click="reviewAnomaly(anomaly)">
                                                    {{ tt('Review') }}
                                                    <v-icon end :icon="mdiArrowRight" size="16" />
                                                </v-btn>
                                            </div>
                                        </template>
                                    </v-list-item>
                                </template>
                            </v-list>
                            <div v-else-if="!loading && !anomalyError" class="finance-empty-stage finance-empty-stage--compact">
                                <v-icon :icon="mdiCheckCircleOutline" size="32" class="finance-empty-stage__icon" />
                                <div class="finance-empty-stage__title">{{ tt('No anomalies detected') }}</div>
                                <div class="finance-empty-stage__subtitle">{{ tt('Your finances look healthy!') }}</div>
                            </div>
                            <p v-if="anomalyData.analyzedBills > 0" class="text-caption text-medium-emphasis mt-3 mb-0 finance-tabular">
                                {{ tt('Analysis coverage', {
                                    bills: anomalyData.analyzedBills,
                                    months: anomalyData.analyzedMonths,
                                    start: anomalyData.startDate,
                                    end: anomalyData.endDate
                                }) }}
                            </p>
                        </v-card-text>
                    </v-card>

                    <v-card class="action-center-section-card" aria-labelledby="recurring-actions-title">
                        <v-card-title class="finance-page-header d-flex align-center flex-wrap ga-2">
                            <h2 id="recurring-actions-title" class="action-center-section-title">
                                {{ tt('Recurring Suggestions') }}
                            </h2>
                            <v-chip size="x-small" color="default" variant="outlined" class="finance-tabular">
                                {{ summary.recurringCount }}
                            </v-chip>
                        </v-card-title>
                        <v-divider />
                        <v-card-text class="finance-page-body action-center-section-body">
                            <v-tabs v-model="recurringView" color="primary" density="compact" class="mb-3 action-center-tabs">
                                <v-tab value="pending">
                                    {{ tt('Pending') }}
                                    <span class="ms-1 text-caption text-medium-emphasis finance-tabular">{{ pendingTotal }}</span>
                                </v-tab>
                                <v-tab value="history">
                                    {{ tt('Review History') }}
                                    <span class="ms-1 text-caption text-medium-emphasis finance-tabular">{{ historyTotal ?? '—' }}</span>
                                </v-tab>
                            </v-tabs>
                            <v-list v-if="recurringView === 'pending' && recurringSuggestions.length" lines="three" class="pa-0 bg-transparent">
                                <template v-for="(suggestion, index) in recurringSuggestions" :key="suggestion.id">
                                    <v-divider v-if="index > 0" class="my-1" />
                                    <v-list-item class="px-0 py-2">
                                        <v-list-item-title class="font-weight-medium">
                                            {{ suggestion.name || suggestion.counterparty }}
                                        </v-list-item-title>
                                        <v-list-item-subtitle class="action-center-subtitle">
                                            {{ suggestion.counterparty || suggestion.description }}
                                            <span v-if="suggestion.suggestedNextDate" class="finance-tabular"> · {{ tt('Next Date') }}: {{ suggestion.suggestedNextDate }}</span>
                                        </v-list-item-subtitle>
                                        <v-list-item-subtitle class="mt-1 finance-tabular">
                                            <span class="font-weight-medium">{{ formatAmount(suggestion.amountCents) }}</span>
                                            <span> · {{ tt('Confidence') }} {{ formatPercent(suggestion.confidenceScore) }}</span>
                                        </v-list-item-subtitle>
                                        <template #append>
                                            <div class="d-flex flex-wrap ga-1">
                                                <v-btn
                                                    variant="outlined"
                                                    color="primary"
                                                    size="small"
                                                    :loading="mutatingSuggestionId === suggestion.id"
                                                    :disabled="mutatingSuggestionId !== null"
                                                    @click="handleAcceptRecurring(suggestion.id)"
                                                >
                                                    <v-icon start :icon="mdiCheck" size="16" />
                                                    {{ tt('Accept') }}
                                                </v-btn>
                                                <v-btn
                                                    variant="text"
                                                    color="default"
                                                    size="small"
                                                    :disabled="mutatingSuggestionId !== null"
                                                    @click="rejectRecurring(suggestion.id)"
                                                >
                                                    <v-icon start :icon="mdiClose" size="16" />
                                                    {{ tt('Ignore') }}
                                                </v-btn>
                                            </div>
                                        </template>
                                    </v-list-item>
                                </template>
                            </v-list>
                            <div v-else-if="recurringView === 'pending' && !loading && !pendingError" class="finance-empty-stage finance-empty-stage--compact">
                                <v-icon :icon="mdiMagnifyScan" size="32" class="finance-empty-stage__icon" />
                                <div class="finance-empty-stage__title">{{ tt('No pending recurring suggestions') }}</div>
                                <div class="finance-empty-stage__subtitle">
                                    {{ tt('Recurring rules are scheduled templates. Add or delete them in Scheduled Templates; use discovery to review detected recurring bills.') }}
                                </div>
                                <div class="finance-empty-stage__actions">
                                    <v-btn
                                        variant="outlined"
                                        color="default"
                                        size="small"
                                        :loading="detecting"
                                        :disabled="loading"
                                        @click="detectRecurring"
                                    >
                                        <v-icon start :icon="mdiMagnifyScan" size="16" />
                                        {{ tt('Discover Patterns') }}
                                    </v-btn>
                                </div>
                            </div>
                            <div v-if="recurringView === 'pending' && pendingError" role="status" class="finance-notice finance-notice--warning mt-2">
                                <span>{{ tt(pendingError) }}</span>
                            </div>
                            <v-list v-if="recurringView === 'history' && recurringHistory.length" lines="three" class="pa-0 bg-transparent">
                                <template v-for="(suggestion, index) in recurringHistory" :key="suggestion.id">
                                    <v-divider v-if="index > 0" class="my-1" />
                                    <v-list-item class="px-0 py-2">
                                        <v-list-item-title class="font-weight-medium">
                                            {{ suggestion.name || suggestion.counterparty }}
                                        </v-list-item-title>
                                        <v-list-item-subtitle class="action-center-subtitle">
                                            {{ suggestion.counterparty || suggestion.description }}
                                            <span v-if="suggestion.suggestedNextDate" class="finance-tabular"> · {{ tt('Next Date') }}: {{ suggestion.suggestedNextDate }}</span>
                                        </v-list-item-subtitle>
                                        <v-list-item-subtitle class="finance-tabular">
                                            {{ formatAmount(suggestion.amountCents) }} · {{ tt('Confidence') }} {{ formatPercent(suggestion.confidenceScore) }}
                                        </v-list-item-subtitle>
                                        <template #append>
                                            <v-chip
                                                :color="suggestion.status === 'accepted' ? 'success' : 'error'"
                                                size="x-small"
                                                variant="outlined"
                                            >
                                                {{ tt(suggestion.status === 'accepted' ? 'Accepted' : 'Rejected') }}
                                            </v-chip>
                                        </template>
                                    </v-list-item>
                                </template>
                            </v-list>
                            <div v-else-if="recurringView === 'history' && historyLoaded && !historyLoading && !historyError" class="finance-empty-stage finance-empty-stage--compact">
                                <v-icon :icon="mdiHistory" size="32" class="finance-empty-stage__icon" />
                                <div class="finance-empty-stage__title">{{ tt('No recurring suggestion history') }}</div>
                                <div class="finance-empty-stage__subtitle">
                                    {{ tt('Recurring rules are scheduled templates. Add or delete them in Scheduled Templates; use discovery to review detected recurring bills.') }}
                                </div>
                            </div>
                            <v-btn
                                v-if="recurringView === 'pending' && pendingHasMore"
                                variant="text"
                                color="default"
                                class="mt-2 align-self-start"
                                :loading="pendingLoading"
                                :disabled="loading || mutatingSuggestionId !== null"
                                @click="loadMorePending"
                            >
                                {{ tt('Load More') }}
                            </v-btn>
                            <template v-if="recurringView === 'history'">
                                <div v-if="historyError" role="status" class="finance-notice finance-notice--warning mt-2">
                                    <span>{{ tt(historyError) }}</span>
                                </div>
                                <v-btn
                                    v-if="historyHasMore || !historyLoaded || historyError"
                                    variant="text"
                                    color="default"
                                    class="mt-2 align-self-start"
                                    :loading="historyLoading"
                                    @click="loadHistory"
                                >
                                    {{ tt(historyError ? 'Retry' : 'Load More') }}
                                </v-btn>
                            </template>
                        </v-card-text>
                    </v-card>
                </v-col>

                <v-col cols="12" lg="5">
                    <occurrence-panel
                        ref="occurrencePanel"
                        class="h-100"
                        compact
                        show-schedule-link
                        @pending-count="onOccurrencePendingCount"
                    />
                </v-col>
            </v-row>
        </v-col>
    </v-row>
    <import-dialog ref="importDialog" />
</template>

<script setup lang="ts">
import OccurrencePanel from '@/views/desktop/templates/OccurrencePanel.vue';
import { computed, onMounted, ref, watch } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import {
    mdiAlertCircleOutline,
    mdiArrowRight,
    mdiCheck,
    mdiCheckCircleOutline,
    mdiClose,
    mdiContentDuplicate,
    mdiHistory,
    mdiMagnifyScan,
    mdiRefresh,
    mdiTrendingUp
} from '@mdi/js';

import { useI18n } from '@/locales/helpers.ts';
import { useActionCenterBadgeStore } from '@/stores/actionCenterBadge.ts';
import {
    buildAnomalyActionTarget,
    writeRecoveryStateColor,
    writeRecoveryStateHint,
    writeRecoveryStateLabel,
    type ActionCenterAnomaly,
    type ActionCenterAnomalyType,
    type ActionCenterSeverity,
    type DesktopActionTarget
} from '@/views/base/action-center/actionCenterModel.ts';
import { useActionCenter } from '@/views/base/action-center/useActionCenter.ts';
import type { ImportAction } from '@/views/base/action-center/actionCenterModel.ts';
import {
    resolveWriteOperationResourceLabel,
    resolveWriteOperationTarget,
    type WriteRecoveryItem
} from '@/lib/writeRecovery.ts';
import { getApiErrorMessageOrDefault } from '@/lib/api_error.ts';
import ImportDialog from '@/views/desktop/transactions/import/ImportDialog.vue';

const route = useRoute();
const router = useRouter();
const actionCenterBadgeStore = useActionCenterBadgeStore();
const { tt, formatAmountToLocalizedNumerals } = useI18n();
const recurringView = ref<'pending' | 'history'>(route.query['recurring'] === 'history' ? 'history' : 'pending');
type ImportDialogType = InstanceType<typeof ImportDialog>;
type OccurrencePanelType = InstanceType<typeof OccurrencePanel>;
const importDialog = ref<ImportDialogType | null>(null);
const occurrencePanel = ref<OccurrencePanelType | null>(null);
const openingImport = ref(false);
const pendingOccurrenceCount = computed(() => actionCenterBadgeStore.pendingOccurrencesLoaded ? actionCenterBadgeStore.pendingOccurrenceCount : null);

const {
    months,
    loading,
    detecting,
    mutatingSuggestionId,
    error,
    detectResult,
    anomalyData,
    visibleAnomalies,
    dismissedAnomalyCount,
    dismissAnomaly,
    restoreDismissedAnomalies,
    recurringSuggestions,
    recurringHistory,
    importActions,
    writeRecoveryItems,
    reviewingWriteKey,
    anomalyError,
    pendingError,
    importError,
    writeRecoveryError,
    sourcesLoaded,
    hasSourceErrors,
    pendingTotal,
    pendingHasMore,
    pendingLoading,
    historyLoaded,
    historyLoading,
    historyError,
    historyTotal,
    historyHasMore,
    loadMorePending, loadHistory,
    summary,
    load,
    detectRecurring,
    acceptRecurring,
    rejectRecurring,
    confirmWriteRecovery
} = useActionCenter(recurringView);

const monthOptions = computed(() => [3, 6, 12].map(value => ({
    title: tt('Month count', { count: value }),
    value
})));

const totalPendingCount = computed(() => summary.value.total + (pendingOccurrenceCount.value ?? 0));

// Presentation order only: retain backend severity and all available actions.
const prioritizedAnomalies = computed(() => {
    const rank = { error: 0, warning: 1, info: 2 };
    return [...visibleAnomalies.value].sort((a, b) => rank[a.severity] - rank[b.severity]);
});
const priorityAnomaly = computed(() => {
    const first = prioritizedAnomalies.value[0];
    return first && (first.severity === 'error' || !importActions.value.length) ? first : undefined;
});

function onOccurrencePendingCount(): Promise<void> {
    // The panel emits only its loaded rows, which can mix pending and to_match.
    return actionCenterBadgeStore.refreshPendingOccurrenceCount();
}

async function refreshAll(): Promise<void> {
    await Promise.all([
        load(),
        occurrencePanel.value?.refresh?.()
    ]);
}

async function handleAcceptRecurring(id: number): Promise<void> {
    const accepted = await acceptRecurring(id);
    if (accepted) {
        await occurrencePanel.value?.refresh?.();
    }
}

function severityColor(value: ActionCenterSeverity): string {
    if (value === 'error') return 'error';
    if (value === 'warning') return 'warning';
    return 'info';
}

function anomalyIcon(type: ActionCenterAnomalyType): string {
    if (type === 'large_transaction') return mdiAlertCircleOutline;
    if (type === 'duplicate_charge') return mdiContentDuplicate;
    return mdiTrendingUp;
}

function anomalyTitle(type: ActionCenterAnomalyType): string {
    if (type === 'large_transaction') return 'Large Transaction';
    if (type === 'duplicate_charge') return 'Possible Duplicate';
    return 'Category Spike';
}

function anomalyContext(anomaly: ActionCenterAnomaly): string {
    return anomaly.counterparty || anomaly.description || anomaly.category || tt('Transaction');
}

function formatAmount(value: number): string {
    return formatAmountToLocalizedNumerals(value);
}

function formatPercent(value: number): string {
    return `${Math.round(value * 100)}%`;
}

function reviewAnomaly(anomaly: ActionCenterAnomaly): void {
    router.push(buildAnomalyActionTarget(anomaly, 'desktop') as DesktopActionTarget);
}

function formatWriteState(item: WriteRecoveryItem): string {
    const label = writeRecoveryStateLabel(item);
    return label.params ? tt(label.key, label.params) : tt(label.key);
}

function inspectWriteRecovery(item: WriteRecoveryItem): void {
    router.push(resolveWriteOperationTarget(item.path, 'desktop') as DesktopActionTarget);
}

async function reviewImport(action: ImportAction): Promise<void> {
    if (openingImport.value || !importDialog.value) return;
    openingImport.value = true;
    let failure: string | null = null;
    try {
        await importDialog.value.open(action.sessionId);
    } catch (openError) {
        failure = getApiErrorMessageOrDefault(openError, 'Failed to load action center');
    } finally {
        openingImport.value = false;
        await load();
        if (failure) error.value = failure;
    }
}

watch(months, () => load());
watch(
    () => route.query['recurring'],
    value => { recurringView.value = value === 'history' ? 'history' : 'pending'; }
);
watch(recurringView, value => {
    const recurringQuery = route.query['recurring'];
    if (value === 'history') {
        if (recurringQuery !== 'history') {
            void router.replace({ query: { ...route.query, recurring: 'history' } });
        }
        return;
    }
    if (recurringQuery !== undefined) {
        const query = { ...route.query };
        delete query['recurring'];
        void router.replace({ query });
    }
});
onMounted(() => load());
</script>

<style scoped>
.action-center {
    flex-direction: column;
    flex-wrap: nowrap;
    min-height: calc(var(--finance-workspace-min-height) + 24px);
}

.action-center-summary-col {
    flex: 0 0 auto;
    width: 100%;
}

.action-center .action-center-summary-col > .action-center-summary-card {
    block-size: auto;
}

.action-center-workspace-col {
    flex: 1 1 auto;
    width: 100%;
    display: flex;
    flex-direction: column;
}

.action-center-workspace {
    flex: 1 1 auto;
}

.action-center-workspace .action-center-column > .action-center-import-card {
    flex: 0 0 auto;
    block-size: auto;
}

.action-center-workspace .action-center-column > .action-center-section-card {
    flex: 1 0 auto;
    block-size: auto;
    display: flex;
    flex-direction: column;
}

.action-center-section-body {
    flex: 1 1 auto;
    display: flex;
    flex-direction: column;
}

.action-center-tabs {
    flex: 0 0 auto;
}

.action-center-toolbar-controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    min-width: 0;
}

.action-center-months {
    flex: 0 0 156px !important;
    width: 156px;
    max-width: 156px;
}

.action-center-notices {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 20px;
    border-bottom: 1px solid rgba(var(--v-theme-on-surface), 0.08);
}

.action-center-focus-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 10px 16px;
    padding: 12px 20px;
}

.action-center-focus-copy {
    flex: 1 1 240px;
    min-width: 0;
    overflow-wrap: anywhere;
}

.action-center-section-title {
    margin: 0;
    font-size: 1.0625rem;
    font-weight: 500;
    line-height: 1.4;
}

.action-center-subtitle {
    white-space: normal;
}

@media (max-width: 1279px) {
    .action-center {
        min-height: auto;
    }
}

@media (max-width: 599px) {
    .action-center-notices,
    .action-center-focus-bar {
        padding: 12px 16px;
    }

    .action-center-months {
        flex: 1 1 140px !important;
        width: auto;
        max-width: none;
    }
}
</style>
