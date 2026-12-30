<template>
    <v-row class="match-height finance-workspace investment-workspace" data-testid="desktop.investment.page">
        <v-col cols="12">
            <v-card :class="{ 'finance-workspace-card': !scopes.length && !showCreate }">
                <v-card-title class="d-flex align-center flex-wrap ga-2 title-and-toolbar investment-page-title">
                    <span>{{ tt('Investment cash flow') }}</span>
                    <v-chip
                        v-if="selectedScope"
                        size="small"
                        variant="outlined"
                        :color="selectedScope.closedAt ? 'default' : 'success'"
                        class="ms-1"
                    >
                        {{ tt(selectedScope.closedAt ? 'Closed Group' : 'Active Group') }}
                    </v-chip>
                    <v-btn
                        class="ms-sm-2"
                        variant="outlined"
                        color="default"
                        :disabled="busy"
                        @click="showCreate = !showCreate"
                    >
                        {{ tt('New investment account group') }}
                    </v-btn>
                    <v-btn
                        density="compact"
                        color="default"
                        variant="text"
                        size="24"
                        class="ms-1"
                        :icon="true"
                        :loading="loading"
                        :disabled="saving"
                        :title="tt('Refresh')"
                        :aria-label="tt('Refresh')"
                        @click="load"
                    >
                        <template #loader>
                            <v-progress-circular indeterminate size="20" />
                        </template>
                        <v-icon :icon="mdiRefresh" size="24" />
                    </v-btn>
                </v-card-title>

                <div v-if="error && (report || showCreate || scopes.length)" class="investment-error-banner">
                    <div class="finance-notice" role="alert">
                        <div class="finance-notice__body">
                            <v-icon :icon="mdiAlertCircleOutline" size="18" class="finance-notice__icon finance-notice__icon--error mt-0.5" />
                            <div class="finance-notice__content d-flex flex-wrap align-center ga-2">
                                <v-chip size="x-small" variant="outlined" color="error">{{ tt('Failed') }}</v-chip>
                                <span>{{ tt(error) }}</span>
                            </div>
                        </div>
                        <div class="d-flex flex-wrap align-center ga-1">
                            <v-btn
                                v-if="selectedScope?.closedAt"
                                variant="text"
                                color="default"
                                size="small"
                                :disabled="busy"
                                @click="reopenScope"
                            >
                                {{ tt('Reopen investment group') }}
                            </v-btn>
                            <v-btn
                                variant="outlined"
                                color="default"
                                size="small"
                                :disabled="busy"
                                @click="scopes.length ? loadReport() : load()"
                            >
                                {{ tt('Retry') }}
                            </v-btn>
                        </div>
                    </div>
                </div>

                <template v-if="!scopes.length && !showCreate">
                    <v-divider />
                    <v-card-text class="finance-page-body">
                        <div v-if="loading" class="finance-empty-stage" role="status">
                            <v-progress-circular indeterminate size="28" color="primary" />
                            <div class="finance-empty-stage__title">{{ tt('Loading') }}</div>
                        </div>
                        <div v-else-if="error" class="finance-empty-stage" role="alert">
                            <v-icon :icon="mdiAlertCircleOutline" size="40" color="error" />
                            <div class="finance-empty-stage__title">{{ tt('Failed to load investment analysis') }}</div>
                            <p class="finance-empty-stage__subtitle mb-0">{{ tt(error) }}</p>
                            <div class="finance-empty-stage__actions">
                                <v-btn
                                    variant="outlined"
                                    color="primary"
                                    :disabled="busy"
                                    @click="load"
                                >
                                    {{ tt('Retry') }}
                                </v-btn>
                            </div>
                        </div>
                        <div v-else class="finance-empty-stage">
                            <v-icon :icon="mdiFinance" size="40" class="finance-empty-stage__icon" />
                            <div class="finance-empty-stage__title">{{ tt('No investment account group') }}</div>
                            <p class="finance-empty-stage__subtitle mb-0">
                                {{ tt('Choose the accounts whose combined investment performance you want to track.') }}
                            </p>
                            <p class="finance-empty-stage__subtitle mb-0">
                                {{ tt('Account groups track cash and total assets, not securities. Overlapping groups must not be added together.') }}
                            </p>
                            <div class="finance-empty-stage__actions">
                                <v-btn
                                    color="primary"
                                    :disabled="busy"
                                    @click="showCreate = true"
                                >
                                    {{ tt('New investment account group') }}
                                </v-btn>
                            </div>
                        </div>
                    </v-card-text>
                </template>

                <template v-if="scopes.length">
                    <v-divider />
                    <v-card-text class="investment-control-body">
                        <div class="investment-control-top">
                            <div class="investment-control-scope">
                                <v-select
                                    :model-value="selectedId"
                                    :items="scopes"
                                    item-title="name"
                                    item-value="id"
                                    density="compact"
                                    variant="outlined"
                                    class="investment-control-scope__select"
                                    :label="tt('Investment account group')"
                                    :disabled="busy || !!pendingRemoval"
                                    hide-details
                                    @update:model-value="selectScope"
                                />
                                <span v-if="selectedScope" class="text-body-2 text-medium-emphasis finance-tabular">
                                    {{ selectedScope.currency }}
                                </span>
                            </div>

                            <div class="investment-control-ranges">
                                <span class="text-caption text-medium-emphasis">{{ tt('Quick Range') }}</span>
                                <v-btn-group
                                    variant="outlined"
                                    density="compact"
                                    divided
                                    color="default"
                                    class="investment-range-group"
                                    role="group"
                                    :aria-label="tt('Quick Range')"
                                >
                                    <v-btn
                                        v-for="preset in quickRanges"
                                        :key="preset.key"
                                        class="investment-range-btn"
                                        :active="activeQuickRange === preset.key"
                                        :color="activeQuickRange === preset.key ? 'primary' : 'default'"
                                        :disabled="busy"
                                        @click="onQuickRange(preset.key)"
                                    >
                                        {{ tt(preset.label) }}
                                    </v-btn>
                                </v-btn-group>
                            </div>
                        </div>

                        <div class="investment-control-dates mt-3">
                            <v-text-field
                                v-model="fromInput"
                                type="datetime-local"
                                step="1"
                                density="compact"
                                variant="outlined"
                                :label="tt('Opening valuation time')"
                                :disabled="busy"
                                hide-details
                            />
                            <v-text-field
                                v-model="untilInput"
                                type="datetime-local"
                                step="1"
                                density="compact"
                                variant="outlined"
                                :label="tt('Closing valuation time')"
                                :disabled="busy"
                                hide-details
                            />
                            <v-btn
                                variant="outlined"
                                :color="isRangeDirty ? 'primary' : 'default'"
                                class="investment-apply-btn"
                                :disabled="busy"
                                @click="onApplyRange"
                            >
                                {{ tt('Apply') }}
                            </v-btn>
                        </div>

                        <div
                            v-if="isRangeDirty && report && !loading"
                            data-testid="investment.range.dirty"
                            class="finance-notice investment-range-dirty-hint mt-3"
                            role="status"
                        >
                            <div class="finance-notice__body">
                                <v-icon :icon="mdiInformationOutline" size="18" class="finance-notice__icon finance-notice__icon--info mt-0.5" />
                                <span class="finance-notice__content text-body-2">{{ tt('Date range changed. Click Apply to refresh the report.') }}</span>
                            </div>
                            <v-btn
                                variant="text"
                                color="primary"
                                size="small"
                                :disabled="busy"
                                @click="onApplyRange"
                            >
                                {{ tt('Apply') }}
                            </v-btn>
                        </div>

                        <details class="finance-disclosure mt-3">
                            <summary>
                                {{ tt('Investment calculation basis') }}<template v-if="scopeAccounts"> · {{ scopeAccounts }}</template>
                            </summary>
                            <p>{{ tt('Account groups track cash and total assets, not securities. Overlapping groups must not be added together.') }}</p>
                            <p>{{ tt('Members and currency are fixed. Create another group to change the boundary.') }}</p>
                            <p>{{ tt('Investment input timezone', { zone: timezone }) }} · {{ tt('Cash flows after the opening instant through the closing instant are included.') }}</p>
                        </details>

                        <v-progress-linear v-if="loading" indeterminate color="primary" class="mt-3" />
                    </v-card-text>
                </template>
            </v-card>
        </v-col>

        <v-col v-if="showCreate" cols="12">
            <v-card>
                <v-card-title class="d-flex align-center justify-space-between ga-2 investment-card-title">
                    <span>{{ tt('New investment account group') }}</span>
                    <v-btn
                        icon
                        size="small"
                        variant="text"
                        color="default"
                        :disabled="busy"
                        :aria-label="tt('Close')"
                        @click="showCreate = false"
                    >
                        <v-icon :icon="mdiClose" />
                    </v-btn>
                </v-card-title>
                <v-divider />
                <v-card-text>
                    <v-row dense>
                        <v-col cols="12" md="6">
                            <v-text-field
                                v-model="scopeForm.name"
                                :label="tt('Name')"
                                :disabled="busy"
                                hide-details="auto"
                            />
                        </v-col>
                        <v-col cols="12" md="6">
                            <currency-select
                                :model-value="scopeForm.currency"
                                :label="tt('Currency')"
                                :disabled="busy"
                                @update:model-value="setScopeCurrency"
                            />
                        </v-col>
                        <v-col cols="12" md="6">
                            <v-select
                                v-model="scopeForm.accountIds"
                                :items="accountOptions"
                                multiple
                                chips
                                closable-chips
                                :label="tt('Investment account group members')"
                                :disabled="busy"
                                hide-details="auto"
                            />
                        </v-col>
                        <v-col cols="12" md="6">
                            <v-text-field
                                v-model="scopeForm.start"
                                type="datetime-local"
                                step="1"
                                :label="tt('Investment scope start')"
                                :disabled="busy"
                                hide-details="auto"
                            />
                        </v-col>
                    </v-row>
                    <div class="d-flex flex-wrap align-center justify-space-between ga-3 mt-4">
                        <span class="text-caption text-medium-emphasis">{{ tt('Investment input timezone', { zone: timezone }) }}</span>
                        <div class="d-flex flex-wrap align-center ga-2">
                            <v-btn variant="text" color="default" :disabled="busy" @click="showCreate = false">{{ tt('Cancel') }}</v-btn>
                            <v-btn
                                color="primary"
                                :loading="saving"
                                :disabled="busy || !scopeForm.name.trim() || !scopeForm.accountIds.length"
                                @click="create"
                            >
                                {{ tt('Create') }}
                            </v-btn>
                        </div>
                    </div>
                </v-card-text>
            </v-card>
        </v-col>

        <template v-if="scopes.length">
            <template v-if="report">
                <v-col cols="12" lg="5" class="d-flex">
                    <v-card class="investment-profit-card flex-grow-1">
                        <v-card-title class="d-flex align-center justify-space-between ga-2 investment-card-title">
                            <span>{{ tt(report.profitBasis === 'closed' ? 'Final investment profit or loss' : 'Period investment profit or loss') }}</span>
                        </v-card-title>
                        <v-card-text class="investment-profit-card__content">
                            <div
                                data-testid="investment.profit"
                                class="investment-profit-card__value finance-tabular"
                                :class="report.summary.profitMinorUnits === null ? '' : report.summary.profitMinorUnits >= 0 ? 'text-income' : 'text-expense'"
                            >
                                {{ money(report.summary.profitMinorUnits) }}
                            </div>

                            <div
                                v-if="profitFormula.length"
                                data-testid="investment.profit.formula"
                                class="investment-profit-formula"
                            >
                                <div class="investment-profit-formula__title text-caption text-medium-emphasis">
                                    {{ tt('Profit formula breakdown') }}
                                </div>
                                <div class="investment-profit-formula__rows">
                                    <div
                                        v-for="term in profitFormula"
                                        :key="term.key"
                                        class="investment-profit-formula__row"
                                        :class="{ 'investment-profit-formula__row--result': term.kind === 'result' }"
                                    >
                                        <span class="investment-profit-formula__op finance-tabular" aria-hidden="true">{{ term.operator }}</span>
                                        <span class="investment-profit-formula__label">{{ tt(term.labelKey) }}</span>
                                        <span
                                            class="investment-profit-formula__value finance-tabular"
                                            :class="formulaValueClass(term)"
                                        >
                                            {{ term.display }}
                                        </span>
                                    </div>
                                </div>
                            </div>

                            <p class="investment-profit-card__caption text-body-2 text-medium-emphasis mb-0">
                                {{ tt('Net cash flow is not profit. Missing total assets or currency evidence stays unknown.') }}
                            </p>

                            <div
                                v-if="report.missingEvidence.length || report.summary.issues.length"
                                class="finance-notice investment-status-notice mt-auto"
                                role="status"
                            >
                                <div class="finance-notice__body">
                                    <v-icon :icon="mdiAlertOutline" size="18" class="finance-notice__icon finance-notice__icon--warning mt-0.5" />
                                    <div class="investment-status-notice__body">
                                        <div class="mb-1">
                                            <v-chip size="x-small" variant="outlined" color="warning">{{ tt('Evidence required') }}</v-chip>
                                        </div>
                                        <div v-for="reason in report.missingEvidence" :key="reason" class="text-body-2">{{ tt(reason) }}</div>
                                        <div v-for="issue in report.summary.issues" :key="`${issue.billId}:${issue.reason}`" class="text-body-2">
                                            {{ issue.billId ? `#${issue.billId} · ` : '' }}{{ tt(issue.reason) }}
                                        </div>
                                        <div
                                            v-if="missingSnapshotActions.length || report.profitBasis === 'stale_closure'"
                                            class="d-flex flex-wrap ga-2 mt-2"
                                        >
                                            <v-btn
                                                v-for="action in missingSnapshotActions"
                                                :key="action.target"
                                                size="small"
                                                variant="outlined"
                                                color="default"
                                                class="investment-snapshot-prompt-btn"
                                                :disabled="busy"
                                                @click="openSnapshotPrompt(action.target)"
                                            >
                                                {{ `${tt(action.labelKey)} →` }}
                                            </v-btn>
                                            <v-btn
                                                v-if="report.profitBasis === 'stale_closure'"
                                                size="small"
                                                variant="outlined"
                                                color="default"
                                                class="investment-stale-reopen-btn"
                                                :disabled="busy || !selectedScope"
                                                @click="reopenScope"
                                            >
                                                {{ tt('Reopen investment group') }}
                                            </v-btn>
                                        </div>
                                    </div>
                                </div>
                            </div>
                        </v-card-text>
                    </v-card>
                </v-col>

                <v-col cols="12" lg="7" class="d-flex">
                    <v-card class="investment-flows-card flex-grow-1">
                        <v-card-title class="d-flex align-center justify-space-between ga-2 investment-card-title">
                            <span>{{ tt('Overview') }}</span>
                            <span v-if="selectedScope" class="text-body-2 text-medium-emphasis finance-tabular">
                                {{ selectedScope.currency }}
                            </span>
                        </v-card-title>
                        <v-card-text class="pt-2">
                            <dl class="investment-flows-grid">
                                <div
                                    v-for="metric in metrics"
                                    :key="metric.key"
                                    class="investment-flow-item"
                                    :class="{ 'investment-flow-item--highlight': metric.key === 'netCashFlow' }"
                                >
                                    <dt class="investment-flow-item__label">{{ tt(metric.label) }}</dt>
                                    <dd class="investment-flow-item__value finance-tabular">{{ metric.display }}</dd>
                                </div>
                            </dl>

                            <template v-if="!report.summary.cashFlowsComplete && report.summary.nativeCurrencyFlows.length">
                                <v-divider class="my-4" />
                                <div class="d-flex flex-wrap align-baseline justify-space-between ga-2 mb-2">
                                    <span class="text-subtitle-2 font-weight-medium">{{ tt('Original currency cash flows') }}</span>
                                    <span class="text-caption text-medium-emphasis">{{ tt('Different currencies are shown separately, without an assumed exchange rate.') }}</span>
                                </div>
                                <div class="investment-table-wrap">
                                    <v-table class="table-striped" density="compact" hover>
                                        <thead>
                                            <tr>
                                                <th>{{ tt('Currency') }}</th>
                                                <th class="text-end">{{ tt('External investment contributions') }}</th>
                                                <th class="text-end">{{ tt('External investment withdrawals') }}</th>
                                                <th class="text-end">{{ tt('Internal investment transfers') }}</th>
                                                <th class="text-end">{{ tt('Investment account income') }}</th>
                                                <th class="text-end">{{ tt('Investment account expenses') }}</th>
                                                <th class="text-end">{{ tt('Additional external investment fees') }}</th>
                                            </tr>
                                        </thead>
                                        <tbody>
                                            <tr v-for="flow in report.summary.nativeCurrencyFlows" :key="flow.currency">
                                                <td class="font-weight-medium">{{ flow.currency }}</td>
                                                <td class="text-end finance-tabular">{{ money(flow.contributionsMinorUnits, flow.currency) }}</td>
                                                <td class="text-end finance-tabular">{{ money(flow.withdrawalsMinorUnits, flow.currency) }}</td>
                                                <td class="text-end finance-tabular">{{ money(flow.internalTransfersMinorUnits, flow.currency) }}</td>
                                                <td class="text-end finance-tabular">{{ money(flow.investmentIncomeMinorUnits, flow.currency) }}</td>
                                                <td class="text-end finance-tabular">{{ money(flow.investmentExpensesMinorUnits, flow.currency) }}</td>
                                                <td class="text-end finance-tabular">{{ money(flow.deductedFeesMinorUnits, flow.currency) }}</td>
                                            </tr>
                                        </tbody>
                                    </v-table>
                                </div>
                            </template>
                        </v-card-text>
                    </v-card>
                </v-col>
            </template>
            <template v-else>
                <template v-if="reportPending">
                    <v-col cols="12" lg="5" class="d-flex">
                        <v-card class="investment-profit-card flex-grow-1" data-testid="investment.report.loading">
                            <v-card-title class="d-flex align-center justify-space-between ga-2 investment-card-title">
                                <span>{{ tt('Period investment profit or loss') }}</span>
                            </v-card-title>
                            <v-card-text class="investment-profit-card__content">
                                <v-skeleton-loader type="heading, text, text" :loading="true" />
                            </v-card-text>
                        </v-card>
                    </v-col>
                    <v-col cols="12" lg="7" class="d-flex">
                        <v-card class="investment-flows-card flex-grow-1">
                            <v-card-title class="d-flex align-center justify-space-between ga-2 investment-card-title">
                                <span>{{ tt('Overview') }}</span>
                            </v-card-title>
                            <v-card-text class="pt-2">
                                <v-skeleton-loader type="list-item-two-line, list-item-two-line, list-item-two-line" :loading="true" />
                            </v-card-text>
                        </v-card>
                    </v-col>
                </template>
                <v-col v-else-if="error" cols="12">
                    <v-card data-testid="investment.report.error">
                        <v-card-text class="finance-page-body">
                            <div class="finance-empty-stage finance-empty-stage--compact" role="status">
                                <v-icon :icon="mdiAlertCircleOutline" size="36" color="error" />
                                <div class="finance-empty-stage__title">{{ tt('Failed to load investment analysis') }}</div>
                                <p class="finance-empty-stage__subtitle mb-0">{{ tt(error) }}</p>
                                <div class="finance-empty-stage__actions">
                                    <v-btn variant="outlined" color="primary" :disabled="busy" @click="loadReport">
                                        {{ tt('Retry') }}
                                    </v-btn>
                                </div>
                            </div>
                        </v-card-text>
                    </v-card>
                </v-col>
                <v-col v-else cols="12">
                    <v-card data-testid="investment.report.empty">
                        <v-card-text class="finance-page-body">
                            <div class="finance-empty-stage finance-empty-stage--compact">
                                <v-icon :icon="mdiChartTimelineVariant" size="36" class="finance-empty-stage__icon" />
                                <div class="finance-empty-stage__title">{{ tt('No data') }}</div>
                                <p class="finance-empty-stage__subtitle mb-0">
                                    {{ tt('Net cash flow is not profit. Missing total assets or currency evidence stays unknown.') }}
                                </p>
                                <div class="finance-empty-stage__actions">
                                    <v-btn variant="outlined" color="default" :disabled="busy" @click="loadReport">
                                        {{ tt('Refresh') }}
                                    </v-btn>
                                </div>
                            </div>
                        </v-card-text>
                    </v-card>
                </v-col>
            </template>

            <v-col cols="12">
                <v-card class="investment-workbench-card">
                    <v-tabs v-model="activeTab" color="primary" show-arrows>
                        <v-tab value="movements">
                            <v-icon :icon="mdiSwapHorizontal" size="20" start />
                            <span>{{ tt('Investment cash movements') }}</span>
                            <span class="text-caption text-medium-emphasis ms-2 finance-tabular">{{ report ? report.movementCount : '—' }}</span>
                        </v-tab>
                        <v-tab value="snapshots">
                            <v-icon :icon="mdiCameraOutline" size="20" start />
                            <span>{{ tt('Investment total asset snapshots') }}</span>
                            <span
                                class="text-caption ms-2 finance-tabular"
                                :class="missingSnapshotActions.length ? 'text-warning font-weight-medium' : 'text-medium-emphasis'"
                            >
                                {{ report ? report.snapshots.length : '—' }}
                            </span>
                        </v-tab>
                        <v-tab value="fees">
                            <v-icon :icon="mdiReceiptTextOutline" size="20" start />
                            <span>{{ tt('Actual investment fees') }}</span>
                            <span class="text-caption text-medium-emphasis ms-2 finance-tabular">{{ report ? report.fees.length : '—' }}</span>
                        </v-tab>
                        <v-tab value="closure">
                            <v-icon
                                :icon="selectedScope?.closedAt ? mdiLockCheckOutline : mdiCheckDecagramOutline"
                                size="20"
                                start
                            />
                            <span>{{ tt('Investment closure') }}</span>
                        </v-tab>
                    </v-tabs>
                    <v-divider />

                    <v-tabs-window v-model="activeTab" class="disable-tab-transition">
                        <v-tabs-window-item value="movements">
                            <div class="investment-tab-pane">
                                <p class="text-body-2 text-medium-emphasis mb-4">
                                    {{ tt('Latest investment movements', { count: report ? report.movementCount : '—' }) }}
                                </p>
                                <div class="investment-table-wrap">
                                    <v-table class="table-striped" hover>
                                        <thead>
                                            <tr>
                                                <th>{{ tt('Time') }}</th>
                                                <th>{{ tt('Accounts') }}</th>
                                                <th class="text-end">{{ tt('Amount') }}</th>
                                            </tr>
                                        </thead>
                                        <tbody>
                                            <template v-if="report?.movements.length">
                                                <tr v-for="movement in report.movements" :key="movement.billId">
                                                    <td class="finance-tabular">
                                                        <v-btn
                                                            variant="text"
                                                            size="small"
                                                            color="primary"
                                                            density="compact"
                                                            class="finance-tabular px-1 me-1"
                                                            :to="transactionRoute({ billId: movement.billId, occurredAt: movement.occurredAt, accountIds: [movement.sourceAccountId, movement.destinationAccountId] })"
                                                            :title="tt('Open in Transactions')"
                                                            :append-icon="mdiOpenInNew"
                                                        >
                                                            #{{ movement.billId }}
                                                        </v-btn>
                                                        <span>{{ date(movement.occurredAt) }}</span>
                                                    </td>
                                                    <td>{{ accountName(movement.sourceAccountId) }} → {{ accountName(movement.destinationAccountId) }}</td>
                                                    <td class="text-end finance-tabular">
                                                        {{ movement.sourceCurrency ? money(movement.amountMinorUnits, movement.sourceCurrency) : tt('Unknown') }} → {{ movement.destinationCurrency ? money(movement.destinationAmountMinorUnits, movement.destinationCurrency) : tt('Unknown') }}
                                                    </td>
                                                </tr>
                                            </template>
                                            <tr v-else class="investment-empty-table-row">
                                                <td colspan="3" class="investment-empty-table-cell">
                                                    <div v-if="!report && reportPending" class="finance-empty-stage finance-empty-stage--table" role="status">
                                                        <v-progress-circular indeterminate size="28" color="primary" />
                                                        <div class="finance-empty-stage__title">{{ tt('Loading') }}</div>
                                                    </div>
                                                    <div v-else-if="!report && error" class="finance-empty-stage finance-empty-stage--table" role="status">
                                                        <v-icon :icon="mdiAlertCircleOutline" size="36" color="error" />
                                                        <div class="finance-empty-stage__title">{{ tt('Failed to load investment analysis') }}</div>
                                                        <p class="finance-empty-stage__subtitle mb-0">{{ tt(error) }}</p>
                                                        <div class="finance-empty-stage__actions">
                                                            <v-btn variant="outlined" color="primary" :disabled="busy" @click="loadReport">
                                                                {{ tt('Retry') }}
                                                            </v-btn>
                                                        </div>
                                                    </div>
                                                    <div v-else-if="!report" class="finance-empty-stage finance-empty-stage--table">
                                                        <v-icon :icon="mdiChartTimelineVariant" size="36" class="finance-empty-stage__icon" />
                                                        <div class="finance-empty-stage__title">{{ tt('No data') }}</div>
                                                        <p class="finance-empty-stage__subtitle mb-0">
                                                            {{ tt('Net cash flow is not profit. Missing total assets or currency evidence stays unknown.') }}
                                                        </p>
                                                        <div class="finance-empty-stage__actions">
                                                            <v-btn variant="outlined" color="default" :disabled="busy" @click="loadReport">
                                                                {{ tt('Refresh') }}
                                                            </v-btn>
                                                        </div>
                                                    </div>
                                                    <div v-else class="finance-empty-stage finance-empty-stage--table">
                                                        <v-icon :icon="mdiSwapHorizontal" size="36" class="finance-empty-stage__icon" />
                                                        <div class="finance-empty-stage__title">{{ tt('No data') }}</div>
                                                        <p class="finance-empty-stage__subtitle mb-0">
                                                            {{ tt('Cash flows after the opening instant through the closing instant are included.') }}
                                                        </p>
                                                    </div>
                                                </td>
                                            </tr>
                                        </tbody>
                                    </v-table>
                                </div>
                            </div>
                        </v-tabs-window-item>

                        <v-tabs-window-item value="snapshots">
                            <div class="investment-tab-pane">
                                <div class="finance-subbar mb-4">
                                    <p class="text-body-2 text-medium-emphasis mb-0">
                                        {{ tt('Total assets include cash and investment value. Do not add the cash balance a second time.') }}
                                    </p>
                                    <div class="finance-subbar__group">
                                        <v-btn
                                            variant="outlined"
                                            color="default"
                                            :disabled="busy || !report"
                                            @click="newSnapshot(reportStartTime)"
                                        >
                                            {{ tt('Opening total assets') }}
                                        </v-btn>
                                        <v-btn
                                            variant="outlined"
                                            color="default"
                                            :disabled="busy || !report"
                                            @click="newSnapshot(reportEndTime)"
                                        >
                                            {{ tt('Closing total assets') }}
                                        </v-btn>
                                    </div>
                                </div>

                                <div v-if="showSnapshot" class="occurrence-editor-card mb-4">
                                    <v-row dense>
                                        <v-col cols="12" md="6">
                                            <v-text-field
                                                v-model="snapshotForm.time"
                                                type="datetime-local"
                                                step="1"
                                                :readonly="snapshotForm.version !== null"
                                                :label="tt('Snapshot time')"
                                                :disabled="busy"
                                                hide-details="auto"
                                            />
                                        </v-col>
                                        <v-col cols="12" md="6">
                                            <v-text-field
                                                v-model="snapshotForm.amount"
                                                inputmode="decimal"
                                                :label="`${tt('Total Assets')} (${selectedScope?.currency})`"
                                                :hint="tt('Enter total assets without grouping; blank is not zero')"
                                                persistent-hint
                                                :disabled="busy"
                                            />
                                        </v-col>
                                    </v-row>
                                    <div class="d-flex flex-wrap align-center ga-2 mt-3">
                                        <v-btn
                                            color="primary"
                                            :loading="saving"
                                            :disabled="busy || !snapshotForm.amount.trim() || !report"
                                            @click="saveSnapshot"
                                        >
                                            {{ tt('Save') }}
                                        </v-btn>
                                        <v-btn variant="text" color="default" :disabled="busy" @click="showSnapshot = false">{{ tt('Cancel') }}</v-btn>
                                    </div>
                                </div>

                                <div class="investment-table-wrap">
                                    <v-table class="table-striped" hover>
                                        <thead>
                                            <tr>
                                                <th>{{ tt('Time') }}</th>
                                                <th class="text-end">{{ tt('Total Assets') }}</th>
                                                <th class="text-end">{{ tt('Actions') }}</th>
                                            </tr>
                                        </thead>
                                        <tbody>
                                            <template v-if="report?.snapshots.length">
                                                <tr v-for="snapshot in report.snapshots" :key="snapshot.asOfTime">
                                                    <td class="finance-tabular">{{ date(snapshot.asOfTime) }}</td>
                                                    <td class="text-end finance-tabular font-weight-medium">{{ money(snapshot.totalAssetsMinorUnits) }}</td>
                                                    <td class="text-end">
                                                        <v-btn variant="text" color="default" size="small" :prepend-icon="mdiPencilOutline" :disabled="busy" @click="editSnapshot(snapshot)">{{ tt('Edit') }}</v-btn>
                                                        <v-btn variant="text" size="small" color="error" :prepend-icon="mdiDeleteOutline" :disabled="busy" @click="askRemove(`${date(snapshot.asOfTime)} · ${money(snapshot.totalAssetsMinorUnits)}`, () => deleteSnapshot(snapshot))">{{ tt('Delete') }}</v-btn>
                                                    </td>
                                                </tr>
                                            </template>
                                            <tr v-else class="investment-empty-table-row">
                                                <td colspan="3" class="investment-empty-table-cell">
                                                    <div v-if="!report && reportPending" class="finance-empty-stage finance-empty-stage--table" role="status">
                                                        <v-progress-circular indeterminate size="28" color="primary" />
                                                        <div class="finance-empty-stage__title">{{ tt('Loading') }}</div>
                                                    </div>
                                                    <div v-else-if="!report && error" class="finance-empty-stage finance-empty-stage--table" role="status">
                                                        <v-icon :icon="mdiAlertCircleOutline" size="36" color="error" />
                                                        <div class="finance-empty-stage__title">{{ tt('Failed to load investment analysis') }}</div>
                                                        <p class="finance-empty-stage__subtitle mb-0">{{ tt(error) }}</p>
                                                        <div class="finance-empty-stage__actions">
                                                            <v-btn variant="outlined" color="primary" :disabled="busy" @click="loadReport">
                                                                {{ tt('Retry') }}
                                                            </v-btn>
                                                        </div>
                                                    </div>
                                                    <div v-else-if="!report" class="finance-empty-stage finance-empty-stage--table">
                                                        <v-icon :icon="mdiChartTimelineVariant" size="36" class="finance-empty-stage__icon" />
                                                        <div class="finance-empty-stage__title">{{ tt('No data') }}</div>
                                                        <p class="finance-empty-stage__subtitle mb-0">
                                                            {{ tt('Net cash flow is not profit. Missing total assets or currency evidence stays unknown.') }}
                                                        </p>
                                                        <div class="finance-empty-stage__actions">
                                                            <v-btn variant="outlined" color="default" :disabled="busy" @click="loadReport">
                                                                {{ tt('Refresh') }}
                                                            </v-btn>
                                                        </div>
                                                    </div>
                                                    <div v-else class="finance-empty-stage finance-empty-stage--table">
                                                        <v-icon :icon="mdiCameraOutline" size="36" class="finance-empty-stage__icon" />
                                                        <div class="finance-empty-stage__title">{{ tt('No data') }}</div>
                                                        <p class="finance-empty-stage__subtitle mb-0">
                                                            {{ tt('Total assets include cash and investment value. Do not add the cash balance a second time.') }}
                                                        </p>
                                                    </div>
                                                </td>
                                            </tr>
                                        </tbody>
                                    </v-table>
                                </div>
                            </div>
                        </v-tabs-window-item>

                        <v-tabs-window-item value="fees">
                            <div class="investment-tab-pane">
                                <p class="text-body-2 text-medium-emphasis mb-4">
                                    {{ tt('Link an existing expense. Choose explicitly whether it is already reflected; no new transaction is created.') }}
                                </p>
                                <div class="d-flex flex-wrap align-center ga-2 mb-3">
                                    <v-text-field
                                        v-model="feeKeyword"
                                        class="investment-fee-search"
                                        density="compact"
                                        variant="outlined"
                                        :label="tt('Search expense transactions')"
                                        :disabled="busy"
                                        hide-details
                                        @keyup.enter="searchFees(feeKeyword)"
                                    />
                                    <v-btn variant="outlined" color="default" :prepend-icon="mdiMagnify" :loading="searchingFees" :disabled="busy" @click="searchFees(feeKeyword)">{{ tt('Search') }}</v-btn>
                                </div>
                                <v-row dense class="mb-3">
                                    <v-col cols="12" md="6">
                                        <v-select
                                            v-model="feeBillId"
                                            :items="feeOptions"
                                            density="compact"
                                            variant="outlined"
                                            :label="tt('Expense transaction (first 20 matches)')"
                                            :disabled="busy"
                                            hide-details="auto"
                                        />
                                    </v-col>
                                    <v-col cols="12" md="6">
                                        <v-select
                                            v-model="feeTreatment"
                                            :items="[{ title: tt('Already reflected in assets or net return'), value: 'included' }, { title: tt('Additional fee paid outside this group'), value: 'external' }]"
                                            density="compact"
                                            variant="outlined"
                                            :label="tt('Fee inclusion evidence')"
                                            :disabled="busy"
                                            hide-details="auto"
                                        />
                                    </v-col>
                                </v-row>
                                <v-btn variant="outlined" color="default" :disabled="busy || !report || feeBillId === null || feeIncluded === null" @click="linkFee">{{ tt('Link actual fee') }}</v-btn>

                                <div class="investment-table-wrap mt-4">
                                    <v-table class="table-striped" hover>
                                        <thead>
                                            <tr>
                                                <th>{{ tt('Details') }}</th>
                                                <th>{{ tt('Fee inclusion evidence') }}</th>
                                                <th class="text-end">{{ tt('Amount') }}</th>
                                                <th class="text-end">{{ tt('Actions') }}</th>
                                            </tr>
                                        </thead>
                                        <tbody>
                                            <template v-if="report?.fees.length">
                                                <tr v-for="fee in report.fees" :key="fee.billId">
                                                    <td class="finance-tabular">
                                                        <v-btn
                                                            variant="text"
                                                            size="small"
                                                            color="primary"
                                                            density="compact"
                                                            class="finance-tabular px-1"
                                                            :to="transactionRoute({ billId: fee.billId, amountMinorUnits: fee.amountMinorUnits, inPeriod: fee.inPeriod, isFee: true })"
                                                            :title="tt('Open in Transactions')"
                                                            :append-icon="mdiOpenInNew"
                                                        >
                                                            #{{ fee.billId }}
                                                        </v-btn>
                                                    </td>
                                                    <td class="text-body-2 text-medium-emphasis">
                                                        {{ tt(!fee.inPeriod ? 'Fee outside selected interval' : fee.available ? fee.alreadyIncluded ? 'Already reflected in assets or net return' : 'Additional fee paid outside this group' : 'fee_bill_unavailable') }}
                                                    </td>
                                                    <td class="text-end finance-tabular font-weight-medium">
                                                        {{ money(fee.amountMinorUnits, fee.currency ?? undefined) }}
                                                    </td>
                                                    <td class="text-end">
                                                        <v-btn variant="text" color="default" size="small" :disabled="busy" @click="setFee(fee.billId, !fee.alreadyIncluded)">{{ tt(fee.alreadyIncluded ? 'Mark as additional external fee' : 'Mark as already included') }}</v-btn>
                                                        <v-btn variant="text" size="small" color="error" :disabled="busy" @click="askRemove(`#${fee.billId}`, () => removeFee(fee.billId))">{{ tt('Unlink') }}</v-btn>
                                                    </td>
                                                </tr>
                                            </template>
                                            <tr v-else class="investment-empty-table-row">
                                                <td colspan="4" class="investment-empty-table-cell">
                                                    <div v-if="!report && reportPending" class="finance-empty-stage finance-empty-stage--table" role="status">
                                                        <v-progress-circular indeterminate size="28" color="primary" />
                                                        <div class="finance-empty-stage__title">{{ tt('Loading') }}</div>
                                                    </div>
                                                    <div v-else-if="!report && error" class="finance-empty-stage finance-empty-stage--table" role="status">
                                                        <v-icon :icon="mdiAlertCircleOutline" size="36" color="error" />
                                                        <div class="finance-empty-stage__title">{{ tt('Failed to load investment analysis') }}</div>
                                                        <p class="finance-empty-stage__subtitle mb-0">{{ tt(error) }}</p>
                                                        <div class="finance-empty-stage__actions">
                                                            <v-btn variant="outlined" color="primary" :disabled="busy" @click="loadReport">
                                                                {{ tt('Retry') }}
                                                            </v-btn>
                                                        </div>
                                                    </div>
                                                    <div v-else-if="!report" class="finance-empty-stage finance-empty-stage--table">
                                                        <v-icon :icon="mdiChartTimelineVariant" size="36" class="finance-empty-stage__icon" />
                                                        <div class="finance-empty-stage__title">{{ tt('No data') }}</div>
                                                        <p class="finance-empty-stage__subtitle mb-0">
                                                            {{ tt('Net cash flow is not profit. Missing total assets or currency evidence stays unknown.') }}
                                                        </p>
                                                        <div class="finance-empty-stage__actions">
                                                            <v-btn variant="outlined" color="default" :disabled="busy" @click="loadReport">
                                                                {{ tt('Refresh') }}
                                                            </v-btn>
                                                        </div>
                                                    </div>
                                                    <div v-else class="finance-empty-stage finance-empty-stage--table">
                                                        <v-icon :icon="mdiReceiptTextOutline" size="36" class="finance-empty-stage__icon" />
                                                        <div class="finance-empty-stage__title">{{ tt('No data') }}</div>
                                                        <p class="finance-empty-stage__subtitle mb-0">
                                                            {{ tt('Link an existing expense. Choose explicitly whether it is already reflected; no new transaction is created.') }}
                                                        </p>
                                                    </div>
                                                </td>
                                            </tr>
                                        </tbody>
                                    </v-table>
                                </div>
                            </div>
                        </v-tabs-window-item>

                        <v-tabs-window-item value="closure">
                            <div class="investment-tab-pane">
                                <template v-if="selectedScope?.closedAt">
                                    <div class="finance-notice mb-4">
                                        <div class="finance-notice__body">
                                            <v-icon :icon="mdiLockCheckOutline" size="18" class="finance-notice__icon finance-notice__icon--success mt-0.5" />
                                            <div class="finance-notice__content d-flex flex-wrap align-center ga-2">
                                                <v-chip size="x-small" variant="outlined" color="success">{{ tt('Closed Group') }}</v-chip>
                                                <span class="finance-tabular">{{ tt('Closed through') }} {{ date(selectedScope.closedAt) }}</span>
                                            </div>
                                        </div>
                                        <v-btn variant="outlined" color="default" size="small" :disabled="busy || !selectedScope" @click="reopenScope">{{ tt('Reopen investment group') }}</v-btn>
                                    </div>
                                </template>
                                <template v-else>
                                    <p class="text-body-2 text-medium-emphasis mb-3">
                                        {{ tt('A withdrawal alone does not mean the investment is closed.') }}
                                    </p>
                                    <v-checkbox v-model="confirmations.complete" :label="tt('All contributions, withdrawals and related fees are complete')" :disabled="busy" hide-details />
                                    <v-checkbox v-model="confirmations.zeroOpening" :label="tt('There were no existing investment assets at the scope start')" :disabled="busy" hide-details />
                                    <v-checkbox v-model="confirmations.empty" :label="tt('No assets or pending repayments remain at the selected closing instant')" :disabled="busy" hide-details />
                                    <v-btn
                                        class="mt-4"
                                        color="primary"
                                        :disabled="busy || isRangeDirty || !report?.summary.cashFlowsComplete || startTime !== selectedScope?.startTime || !confirmations.complete || !confirmations.zeroOpening || !confirmations.empty"
                                        @click="closeScope(confirmations)"
                                    >
                                        {{ tt('Confirm investment closure') }}
                                    </v-btn>
                                </template>

                                <v-list v-if="report?.closureHistory.length" class="investment-history-list mt-4">
                                    <v-list-subheader>{{ tt('Recent revoked closures') }}</v-list-subheader>
                                    <v-list-item
                                        v-for="history in report.closureHistory"
                                        :key="`${history.endTime}:${history.reopenedAt}`"
                                        :title="`${tt('Closed through')} ${date(history.endTime)}`"
                                        :subtitle="`${tt('Reopened at')} ${date(history.reopenedAt)}`"
                                    />
                                </v-list>
                                <div v-else-if="!report && reportPending" class="finance-empty-stage finance-empty-stage--compact mt-4" role="status">
                                    <v-progress-circular indeterminate size="24" color="primary" />
                                    <div class="finance-empty-stage__title">{{ tt('Loading') }}</div>
                                </div>
                                <div v-else-if="!report && error" class="finance-empty-stage finance-empty-stage--compact mt-4" role="status">
                                    <v-icon :icon="mdiAlertCircleOutline" size="32" color="error" />
                                    <div class="finance-empty-stage__title">{{ tt('Failed to load investment analysis') }}</div>
                                    <p class="finance-empty-stage__subtitle mb-0">{{ tt(error) }}</p>
                                    <div class="finance-empty-stage__actions">
                                        <v-btn variant="outlined" color="primary" :disabled="busy" @click="loadReport">
                                            {{ tt('Retry') }}
                                        </v-btn>
                                    </div>
                                </div>
                                <div v-else-if="!report" class="finance-empty-stage finance-empty-stage--compact mt-4">
                                    <v-icon :icon="mdiChartTimelineVariant" size="32" class="finance-empty-stage__icon" />
                                    <div class="finance-empty-stage__title">{{ tt('Recent revoked closures') }}</div>
                                    <p class="finance-empty-stage__subtitle mb-0">
                                        {{ tt('Net cash flow is not profit. Missing total assets or currency evidence stays unknown.') }}
                                    </p>
                                    <div class="finance-empty-stage__actions">
                                        <v-btn variant="outlined" color="default" :disabled="busy" @click="loadReport">
                                            {{ tt('Refresh') }}
                                        </v-btn>
                                    </div>
                                </div>
                                <div v-else class="finance-empty-stage finance-empty-stage--compact mt-4">
                                    <v-icon :icon="mdiHistory" size="32" class="finance-empty-stage__icon" />
                                    <div class="finance-empty-stage__title">{{ tt('Recent revoked closures') }}</div>
                                    <p class="finance-empty-stage__subtitle mb-0">
                                        {{ tt('No data') }}
                                    </p>
                                </div>

                                <v-divider class="my-5" />

                                <div class="investment-danger-zone">
                                    <span class="text-caption text-medium-emphasis">{{ tt('Only this reporting evidence is removed. Original transactions and balances are unchanged.') }}</span>
                                    <v-btn
                                        variant="outlined"
                                        color="error"
                                        size="small"
                                        :prepend-icon="mdiDeleteOutline"
                                        :disabled="busy"
                                        @click="askRemove(selectedScope?.name ?? '', deleteScope)"
                                    >
                                        {{ tt('Delete investment group only') }}
                                    </v-btn>
                                </div>
                            </div>
                        </v-tabs-window-item>
                    </v-tabs-window>
                </v-card>
            </v-col>
        </template>

        <v-dialog
            :model-value="!!pendingRemoval"
            max-width="480"
            @update:model-value="value => { if (!value) pendingRemoval = null; }"
        >
            <v-card data-testid="investment.delete.dialog">
                <v-card-title class="d-flex align-center ga-2 pt-5 px-5 pb-2 text-h6">
                    <v-icon :icon="mdiAlertOutline" size="20" class="finance-notice__icon finance-notice__icon--error" />
                    <span>{{ tt('Confirm') }}</span>
                </v-card-title>
                <v-divider />
                <v-card-text class="pt-4 pb-4 px-5">
                    <div class="text-body-1 font-weight-medium mb-3">{{ pendingRemoval?.label }}</div>
                    <div class="finance-notice">
                        <div class="finance-notice__body">
                            <v-icon :icon="mdiInformationOutline" size="18" class="finance-notice__icon finance-notice__icon--warning mt-0.5" />
                            <span class="finance-notice__content">{{ tt('Only this reporting evidence is removed. Original transactions and balances are unchanged.') }}</span>
                        </div>
                    </div>
                </v-card-text>
                <v-card-actions class="px-5 pb-4">
                    <v-spacer />
                    <v-btn variant="text" color="default" @click="pendingRemoval = null">{{ tt('Cancel') }}</v-btn>
                    <v-btn variant="flat" color="error" @click="confirmRemove">{{ tt('Confirm') }}</v-btn>
                </v-card-actions>
            </v-card>
        </v-dialog>
    </v-row>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import {
    mdiAlertCircleOutline,
    mdiAlertOutline,
    mdiCameraOutline,
    mdiChartTimelineVariant,
    mdiCheckDecagramOutline,
    mdiClose,
    mdiDeleteOutline,
    mdiFinance,
    mdiHistory,
    mdiInformationOutline,
    mdiLockCheckOutline,
    mdiMagnify,
    mdiOpenInNew,
    mdiPencilOutline,
    mdiReceiptTextOutline,
    mdiRefresh,
    mdiSwapHorizontal
} from '@mdi/js';
import { type InvestmentProfitFormulaTerm, type InvestmentQuickRange, useInvestmentPage } from '@/views/base/investment/useInvestmentPage.ts';

type InvestmentTab = 'movements' | 'snapshots' | 'fees' | 'closure';

const {
    tt, timezone, showCreate, showSnapshot, scopeForm, snapshotForm, feeKeyword, feeBillId, feeIncluded, feeTreatment, confirmations,
    pendingRemoval, busy, accountOptions, scopeAccounts, fromInput, untilInput, money, date, accountName, feeOptions, load, create, editSnapshot,
    newSnapshot, saveSnapshot, askRemove, confirmRemove, linkFee, metrics, profitFormula, missingSnapshotActions, scopes, selectedId, selectedScope, report, startTime, reportStartTime, reportEndTime,
    isRangeDirty, error, loading, saving, searchingFees, loadReport, selectScope, deleteSnapshot, setFee, removeFee, closeScope, reopenScope, deleteScope, searchFees,
    setScopeCurrency, applyQuickRange, transactionRoute
} = useInvestmentPage();

const activeTab = ref<InvestmentTab>('movements');
const reportPending = computed(() => loading.value || saving.value);
const activeQuickRange = ref<InvestmentQuickRange | null>(null);

const quickRanges: Array<{ key: InvestmentQuickRange; label: string }> = [
    { key: 'ytd', label: 'Year to Date' },
    { key: 'last90d', label: 'Last 90 Days' },
    { key: 'sinceStart', label: 'Since Start' }
];

function onQuickRange(preset: InvestmentQuickRange): Promise<boolean> {
    activeQuickRange.value = preset;
    return applyQuickRange(preset);
}

function onApplyRange(): Promise<boolean> {
    activeQuickRange.value = null;
    return loadReport();
}

function openSnapshotPrompt(target: 'opening' | 'closing'): void {
    activeTab.value = 'snapshots';
    newSnapshot(target === 'opening' ? reportStartTime.value : reportEndTime.value);
}

function formulaValueClass(term: InvestmentProfitFormulaTerm): string {
    if (term.amountCents === null) {
        return 'text-medium-emphasis';
    }
    if (term.kind === 'result') {
        return term.amountCents >= 0 ? 'text-income' : 'text-expense';
    }
    if (term.kind === 'positive') {
        return term.amountCents > 0 ? 'text-income' : '';
    }
    if (term.kind === 'negative') {
        return term.amountCents > 0 ? 'text-expense' : '';
    }
    return '';
}

onMounted(load);
</script>

<style scoped lang="scss">
.investment-page-title,
.investment-card-title {
    font-size: 1.125rem;
    font-weight: 500;
    white-space: normal;
}

.investment-page-title {
    padding: 16px 20px;
}

.investment-error-banner {
    flex: 0 0 auto;
    padding: 0 20px 12px;
}

.investment-control-body {
    padding: 16px 20px 20px !important;
}

.investment-control-top {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 12px 16px;
}

.investment-control-scope {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    flex: 1 1 260px;
    min-width: 0;
}

.investment-control-scope__select {
    flex: 1 1 220px;
    max-width: 360px;
    min-width: 0;
}

.investment-control-ranges {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 10px;
    min-width: 0;
}

.investment-range-group {
    max-width: 100%;
}

.investment-range-btn {
    text-transform: none;
    letter-spacing: 0;
    min-width: 0;
}

.investment-control-dates {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr)) auto;
    align-items: center;
    gap: 12px;

    > * {
        min-width: 0;
    }
}

.investment-apply-btn {
    height: 40px;
}

.investment-profit-card {
    display: flex;
    flex-direction: column;
}

.investment-profit-card__content {
    display: flex;
    flex-direction: column;
    flex: 1 1 auto;
    padding-top: 8px !important;
}

.investment-profit-card__value {
    margin: 8px 0 10px;
    font-size: clamp(1.875rem, 3vw, 2.5rem);
    font-weight: 600;
    letter-spacing: -0.02em;
    line-height: 1.15;
    overflow-wrap: anywhere;
}

.investment-profit-card__caption {
    line-height: 1.55;
}

.investment-profit-formula {
    margin: 4px 0 12px;
    padding: 10px 12px;
    border: 1px solid rgba(var(--v-theme-on-surface), 0.1);
    border-radius: 6px;
    background: rgba(var(--v-theme-on-surface), 0.018);
}

.investment-profit-formula__title {
    margin-bottom: 6px;
    font-weight: 500;
}

.investment-profit-formula__rows {
    display: flex;
    flex-direction: column;
    gap: 4px;
}

.investment-profit-formula__row {
    display: grid;
    grid-template-columns: 16px minmax(0, 1fr) auto;
    align-items: baseline;
    gap: 4px 8px;
    font-size: 0.8125rem;
    line-height: 1.45;
}

.investment-profit-formula__row--result {
    margin-top: 4px;
    padding-top: 6px;
    border-top: 1px solid rgba(var(--v-theme-on-surface), 0.12);
    font-weight: 600;
}

.investment-profit-formula__op {
    text-align: center;
    color: rgba(var(--v-theme-on-surface), 0.56);
}

.investment-profit-formula__label {
    color: rgba(var(--v-theme-on-surface), 0.78);
    overflow-wrap: anywhere;
}

.investment-profit-formula__value {
    text-align: end;
    white-space: nowrap;
}

.investment-status-notice {
    align-items: flex-start;
    margin-top: 16px;
}

.investment-status-notice__body {
    min-width: 0;
    width: 100%;
}

.investment-flows-grid {
    margin: 0;
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    column-gap: 20px;
    row-gap: 2px;
}

.investment-flow-item {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
    padding: 9px 2px;
    border-bottom: 1px solid rgba(var(--v-theme-on-surface), 0.08);
    min-width: 0;
}

.investment-flow-item--highlight {
    grid-column: 1 / -1;
    padding: 10px 12px;
    margin-block: 4px;
    border-bottom: 0;
    border-radius: 6px;
    background: rgba(var(--v-theme-primary), 0.06);

    .investment-flow-item__label {
        font-weight: 600;
        color: rgb(var(--v-theme-primary));
    }

    .investment-flow-item__value {
        font-size: 1.0625rem;
        font-weight: 700;
        color: rgb(var(--v-theme-primary));
    }
}

.investment-flow-item__label {
    font-size: 0.8125rem;
    line-height: 1.4;
    color: rgba(var(--v-theme-on-surface), 0.72);
    white-space: nowrap;
    min-width: 0;
}

.investment-flow-item__value {
    margin: 0;
    font-size: 0.9375rem;
    font-weight: 600;
    text-align: end;
    white-space: nowrap;
    flex-shrink: 0;
}

.investment-tab-pane {
    padding: 20px;
}

.investment-table-wrap {
    width: 100%;
    overflow-x: auto;
}

.investment-empty-table-row:hover > td {
    background: transparent !important;
}

.investment-empty-table-cell {
    padding: 0 !important;
    height: auto !important;
    border-bottom: 0 !important;
}

.investment-fee-search {
    flex: 1 1 240px;
    min-width: 0;
}

.investment-history-list {
    background: transparent;
    padding: 0;
}

.investment-danger-zone {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
}

@media (max-width: 767px) {
    .investment-control-dates {
        grid-template-columns: 1fr;
    }

    .investment-apply-btn {
        width: 100%;
    }

    .investment-flows-grid {
        grid-template-columns: 1fr;
    }

    .investment-tab-pane {
        padding: 16px;
    }
}

@media (max-width: 599px) {
    .investment-page-title {
        padding: 14px 16px;
    }

    .investment-error-banner {
        padding: 0 16px 12px;
    }

    .investment-control-body {
        padding: 14px 16px 16px !important;
    }

    .investment-control-scope__select {
        max-width: 100%;
    }

    .investment-range-btn {
        padding-inline: 10px !important;
    }
}

@media (max-width: 420px) {
    .investment-flow-item__label,
    .investment-flow-item__value {
        white-space: normal;
        overflow-wrap: anywhere;
    }
}
</style>
