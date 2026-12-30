<template>
    <f7-page class="finance-mobile" data-testid="mobile.investment.page" @page:afterin="load">
        <f7-navbar :title="tt('Investment cash flow')" :back-link="tt('Back')">
            <f7-nav-right><f7-link :disabled="busy" @click="load">{{ tt('Refresh') }}</f7-link></f7-nav-right>
        </f7-navbar>
        <f7-block strong inset>{{ tt('Account groups track cash and total assets, not securities. Overlapping groups must not be added together.') }}</f7-block>
        <f7-block v-if="error" strong inset role="alert">{{ tt(error) }}</f7-block>
        <f7-block><f7-button fill :disabled="busy" @click="showCreate = !showCreate">{{ tt('New investment account group') }}</f7-button></f7-block>
        <template v-if="showCreate">
            <f7-list strong inset>
                <f7-list-input v-model:value="scopeForm.name" :label="tt('Name')" :disabled="busy" />
                <f7-list-input v-model:value="scopeForm.currency" :label="tt('Currency')" :disabled="busy" />
                <f7-list-input v-model:value="scopeForm.start" type="datetime-local" step="1" :label="tt('Investment scope start')" :disabled="busy" />
                <f7-list-item v-for="account in accountOptions" :key="account.value" checkbox :title="account.title" :checked="scopeForm.accountIds.includes(account.value)" :disabled="busy" @change="toggleAccount(account.value, ($event.target as HTMLInputElement).checked)" />
            </f7-list>
            <f7-block>{{ tt('Investment input timezone', { zone: timezone }) }}<f7-button fill :disabled="busy || !scopeForm.name.trim() || !scopeForm.accountIds.length" @click="create">{{ tt('Create') }}</f7-button></f7-block>
        </template>
        <f7-block v-if="!loading && !scopes.length" strong inset>
            <h2>{{ tt('No investment account group') }}</h2><p>{{ tt('Choose the accounts whose combined investment performance you want to track.') }}</p>
        </f7-block>
        <template v-if="scopes.length">
            <f7-list strong inset>
                <f7-list-input type="select" :value="selectedId" :label="tt('Investment account group')" :disabled="busy || !!pendingRemoval" @change="selectScope(Number(($event.target as HTMLSelectElement).value))">
                    <option v-for="scope in scopes" :key="scope.id" :value="scope.id">{{ scope.name }}</option>
                </f7-list-input>
                <f7-list-input v-model:value="fromInput" type="datetime-local" step="1" :label="tt('Opening valuation time')" :disabled="busy" />
                <f7-list-input v-model:value="untilInput" type="datetime-local" step="1" :label="tt('Closing valuation time')" :disabled="busy" />
            </f7-list>
            <f7-block>
                <details class="finance-mobile-basis"><summary>{{ tt('Investment calculation basis') }}</summary>
                <p>{{ scopeAccounts }}</p><p>{{ tt('Members and currency are fixed. Create another group to change the boundary.') }}</p>
                <p>{{ tt('Investment input timezone', { zone: timezone }) }}</p><p>{{ tt('Cash flows after the opening instant through the closing instant are included.') }}</p>
                </details>
                <p v-if="isRangeDirty && report && !loading" data-testid="mobile.investment.range.dirty" class="investment-mobile-dirty-hint">{{ tt('Date range changed. Click Apply to refresh the report.') }}</p>
                <f7-button outline :disabled="busy" @click="loadReport">{{ tt('Apply') }}</f7-button>
            </f7-block>
            <f7-block v-if="loading" class="text-align-center"><f7-preloader /></f7-block>
            <template v-if="report">
                <f7-block strong inset>
                    <h2>{{ tt(report.profitBasis === 'closed' ? 'Final investment profit or loss' : 'Period investment profit or loss') }}</h2>
                    <h2 data-testid="investment.profit" :class="report.summary.profitMinorUnits === null ? '' : report.summary.profitMinorUnits >= 0 ? 'text-income' : 'text-expense'">{{ money(report.summary.profitMinorUnits) }}</h2>
                    <div v-if="profitFormula.length" data-testid="mobile.investment.profit.formula" class="investment-mobile-formula">
                        <div class="investment-mobile-formula__title">{{ tt('Profit formula breakdown') }}</div>
                        <div
                            v-for="term in profitFormula"
                            :key="term.key"
                            class="investment-mobile-formula__row"
                            :class="{ 'investment-mobile-formula__row--result': term.kind === 'result' }"
                        >
                            <span class="investment-mobile-formula__op" aria-hidden="true">{{ term.operator }}</span>
                            <span class="investment-mobile-formula__label">{{ tt(term.labelKey) }}</span>
                            <span class="investment-mobile-formula__value" :class="formulaValueClass(term)">{{ term.display }}</span>
                        </div>
                    </div>
                    <p>{{ tt('Net cash flow is not profit. Missing total assets or currency evidence stays unknown.') }}</p>
                    <p v-for="reason in report.missingEvidence" :key="reason">{{ tt(reason) }}</p>
                    <p v-for="issue in report.summary.issues" :key="`${issue.billId}:${issue.reason}`">{{ issue.billId ? `#${issue.billId} · ` : '' }}{{ tt(issue.reason) }}</p>
                    <f7-button v-if="report.profitBasis === 'stale_closure'" outline :disabled="busy || !selectedScope" @click="reopenScope">{{ tt('Reopen investment group') }}</f7-button>
                </f7-block>
                <f7-list strong inset><f7-list-item v-for="metric in metrics" :key="metric.label" :title="tt(metric.label)" :after="metric.display" /></f7-list>
                <template v-if="!report.summary.cashFlowsComplete && report.summary.nativeCurrencyFlows.length">
                    <f7-block-title>{{ tt('Original currency cash flows') }}</f7-block-title>
                    <f7-block>{{ tt('Different currencies are shown separately, without an assumed exchange rate.') }}</f7-block>
                    <f7-list v-for="flow in report.summary.nativeCurrencyFlows" :key="flow.currency" strong inset>
                        <f7-list-item :title="flow.currency" />
                        <f7-list-item :title="tt('External investment contributions')" :after="money(flow.contributionsMinorUnits, flow.currency)" />
                        <f7-list-item :title="tt('External investment withdrawals')" :after="money(flow.withdrawalsMinorUnits, flow.currency)" />
                        <f7-list-item :title="tt('Internal investment transfers')" :after="money(flow.internalTransfersMinorUnits, flow.currency)" />
                        <f7-list-item :title="tt('Investment account income')" :after="money(flow.investmentIncomeMinorUnits, flow.currency)" />
                        <f7-list-item :title="tt('Investment account expenses')" :after="money(flow.investmentExpensesMinorUnits, flow.currency)" />
                        <f7-list-item :title="tt('Additional external investment fees')" :after="money(flow.deductedFeesMinorUnits, flow.currency)" />
                    </f7-list>
                </template>
            </template>
            <f7-block-title>{{ tt('Investment cash movements') }}</f7-block-title>
            <f7-block>{{ tt('Latest investment movements', { count: report?.movementCount ?? 0 }) }}</f7-block>
            <f7-list v-if="report?.movements.length" strong inset media-list><f7-list-item v-for="movement in report.movements" :key="movement.billId" :title="`${accountName(movement.sourceAccountId)} → ${accountName(movement.destinationAccountId)}`" :subtitle="`#${movement.billId} · ${date(movement.occurredAt)}`" :text="`${movement.sourceCurrency ? money(movement.amountMinorUnits, movement.sourceCurrency) : tt('Unknown')} → ${movement.destinationCurrency ? money(movement.destinationAmountMinorUnits, movement.destinationCurrency) : tt('Unknown')}`" /></f7-list>
            <f7-block-title>{{ tt('Investment total asset snapshots') }}</f7-block-title>
            <f7-block>
                <p>{{ tt('Total assets include cash and investment value. Do not add the cash balance a second time.') }}</p>
                <f7-button outline :disabled="busy || !report" @click="newSnapshot(reportStartTime)">{{ tt('Opening total assets') }}</f7-button>
                <f7-button outline class="margin-top" :disabled="busy || !report" @click="newSnapshot(reportEndTime)">{{ tt('Closing total assets') }}</f7-button>
            </f7-block>
            <f7-list v-if="report?.snapshots.length" strong inset media-list>
                <f7-list-item v-for="snapshot in report.snapshots" :key="snapshot.asOfTime" :title="date(snapshot.asOfTime)" :subtitle="money(snapshot.totalAssetsMinorUnits)">
                    <template #footer><f7-link :disabled="busy" @click="editSnapshot(snapshot)">{{ tt('Edit') }}</f7-link><f7-link class="margin-left" color="red" :disabled="busy" @click="askRemove(`${date(snapshot.asOfTime)} · ${money(snapshot.totalAssetsMinorUnits)}`, () => deleteSnapshot(snapshot))">{{ tt('Delete') }}</f7-link></template>
                </f7-list-item>
            </f7-list>
            <f7-block-title>{{ tt('Actual investment fees') }}</f7-block-title>
            <f7-block>{{ tt('Link an existing expense. Choose explicitly whether it is already reflected; no new transaction is created.') }}</f7-block>
            <f7-list strong inset>
                <f7-list-input v-model:value="feeKeyword" :label="tt('Search expense transactions')" :disabled="busy" />
                <f7-list-button :disabled="busy || searchingFees" @click="searchFees(feeKeyword)">{{ tt('Search') }}</f7-list-button>
                <f7-list-input type="select" :value="feeBillId ?? ''" :label="tt('Expense transaction (first 20 matches)')" :disabled="busy" @change="feeBillId = Number(($event.target as HTMLSelectElement).value) || null">
                    <option value="" disabled>{{ tt('Select') }}</option><option v-for="fee in feeOptions" :key="fee.value" :value="fee.value">{{ fee.title }}</option>
                </f7-list-input>
                <f7-list-input v-model:value="feeTreatment" type="select" :label="tt('Fee inclusion evidence')" :disabled="busy">
                    <option value="" disabled>{{ tt('Select') }}</option><option value="included">{{ tt('Already reflected in assets or net return') }}</option><option value="external">{{ tt('Additional fee paid outside this group') }}</option>
                </f7-list-input>
            </f7-list>
            <f7-block><f7-button fill :disabled="busy || !report || feeBillId === null || feeIncluded === null" @click="linkFee">{{ tt('Link actual fee') }}</f7-button></f7-block>
            <f7-list v-if="report?.fees.length" strong inset media-list>
                <f7-list-item v-for="fee in report.fees" :key="fee.billId" :title="`#${fee.billId} · ${money(fee.amountMinorUnits, fee.currency ?? undefined)}`" :text="tt(!fee.inPeriod ? 'Fee outside selected interval' : fee.available ? fee.alreadyIncluded ? 'Already reflected in assets or net return' : 'Additional fee paid outside this group' : 'fee_bill_unavailable')">
                    <template #footer><f7-link :disabled="busy" @click="setFee(fee.billId, !fee.alreadyIncluded)">{{ tt(fee.alreadyIncluded ? 'Mark as additional external fee' : 'Mark as already included') }}</f7-link><f7-link class="margin-left" color="red" :disabled="busy" @click="askRemove(`#${fee.billId}`, () => removeFee(fee.billId))">{{ tt('Unlink') }}</f7-link></template>
                </f7-list-item>
            </f7-list>
            <f7-block-title>{{ tt('Investment closure') }}</f7-block-title>
            <f7-block v-if="selectedScope?.closedAt">
                <p>{{ tt('Closed through') }} {{ date(selectedScope.closedAt) }}</p>
                <f7-button outline :disabled="busy || !selectedScope" @click="reopenScope">{{ tt('Reopen investment group') }}</f7-button>
            </f7-block>
            <template v-else>
                <f7-block>{{ tt('A withdrawal alone does not mean the investment is closed.') }}</f7-block>
                <f7-list strong inset>
                    <f7-list-item checkbox :title="tt('All contributions, withdrawals and related fees are complete')" :checked="confirmations.complete" :disabled="busy" @change="confirmations.complete = ($event.target as HTMLInputElement).checked" />
                    <f7-list-item checkbox :title="tt('There were no existing investment assets at the scope start')" :checked="confirmations.zeroOpening" :disabled="busy" @change="confirmations.zeroOpening = ($event.target as HTMLInputElement).checked" />
                    <f7-list-item checkbox :title="tt('No assets or pending repayments remain at the selected closing instant')" :checked="confirmations.empty" :disabled="busy" @change="confirmations.empty = ($event.target as HTMLInputElement).checked" />
                </f7-list>
                <f7-block><f7-button fill :disabled="busy || isRangeDirty || !report?.summary.cashFlowsComplete || startTime !== selectedScope?.startTime || !confirmations.complete || !confirmations.zeroOpening || !confirmations.empty" @click="closeScope(confirmations)">{{ tt('Confirm investment closure') }}</f7-button></f7-block>
            </template>
            <f7-list v-if="report?.closureHistory.length" strong inset media-list>
                <f7-list-item :title="tt('Recent revoked closures')" />
                <f7-list-item v-for="history in report.closureHistory" :key="`${history.endTime}:${history.reopenedAt}`" :title="`${tt('Closed through')} ${date(history.endTime)}`" :subtitle="`${tt('Reopened at')} ${date(history.reopenedAt)}`" />
            </f7-list>
            <f7-list inset><f7-list-button color="red" :disabled="busy" @click="askRemove(selectedScope?.name ?? '', deleteScope)">{{ tt('Delete investment group only') }}</f7-list-button></f7-list>
        </template>
        <f7-popup :opened="showSnapshot" @popup:closed="showSnapshot = false">
            <f7-page><f7-navbar :title="tt('Investment total asset snapshots')"><f7-nav-right><f7-link :disabled="busy" @click="showSnapshot = false">{{ tt('Cancel') }}</f7-link></f7-nav-right></f7-navbar>
                <f7-list strong inset>
                    <f7-list-input v-model:value="snapshotForm.time" type="datetime-local" step="1" :readonly="snapshotForm.version !== null" :label="tt('Snapshot time')" :disabled="busy" />
                    <f7-list-input v-model:value="snapshotForm.amount" type="text" inputmode="decimal" :label="`${tt('Total Assets')} (${selectedScope?.currency})`" :disabled="busy" />
                </f7-list>
                <f7-block><p>{{ tt('Enter total assets without grouping; blank is not zero') }}</p><p v-if="error" role="alert" class="text-color-red">{{ tt(error) }}</p><f7-button fill :disabled="busy || !report || !snapshotForm.amount.trim()" @click="saveSnapshot">{{ tt('Save') }}</f7-button></f7-block>
            </f7-page>
        </f7-popup>
        <f7-popup :opened="!!pendingRemoval" @popup:closed="pendingRemoval = null">
            <f7-page><f7-navbar :title="tt('Confirm')"><f7-nav-right><f7-link @click="pendingRemoval = null">{{ tt('Cancel') }}</f7-link></f7-nav-right></f7-navbar>
                <f7-block><p>{{ pendingRemoval?.label }}</p><p>{{ tt('Only this reporting evidence is removed. Original transactions and balances are unchanged.') }}</p><f7-button fill color="red" @click="confirmRemove">{{ tt('Confirm') }}</f7-button></f7-block>
            </f7-page>
        </f7-popup>
    </f7-page>
</template>

<script setup lang="ts">
import { type InvestmentProfitFormulaTerm, useInvestmentPage } from '@/views/base/investment/useInvestmentPage.ts';

const { tt, timezone, showCreate, showSnapshot, scopeForm, snapshotForm, feeKeyword, feeBillId, feeIncluded, feeTreatment, confirmations,
    pendingRemoval, busy, accountOptions, scopeAccounts, fromInput, untilInput, money, date, accountName, feeOptions, load, create, editSnapshot,
    newSnapshot, saveSnapshot, askRemove, confirmRemove, linkFee, metrics, profitFormula, toggleAccount, scopes, selectedId, selectedScope, report, startTime, reportStartTime, reportEndTime,
    isRangeDirty, error, loading, searchingFees, loadReport, selectScope, deleteSnapshot, setFee, removeFee, closeScope, reopenScope, deleteScope, searchFees } = useInvestmentPage();

function formulaValueClass(term: InvestmentProfitFormulaTerm): string {
    if (term.amountCents === null) {
        return 'investment-mobile-formula__muted';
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
</script>

<style scoped>
:deep(.item-title), :deep(.item-text), :deep(.item-footer) { white-space: normal; overflow-wrap: anywhere; }
:deep(.item-after) { flex-shrink: 0; }
.investment-mobile-dirty-hint { font-size: 0.8125rem; opacity: 0.72; margin: 6px 0 10px; }
.investment-mobile-formula { margin: 8px 0 12px; padding: 10px 12px; border: 1px solid var(--f7-list-item-border-color, rgba(127, 127, 127, 0.24)); border-radius: 6px; }
.investment-mobile-formula__title { font-size: 0.75rem; opacity: 0.72; margin-bottom: 6px; font-weight: 500; }
.investment-mobile-formula__row { display: grid; grid-template-columns: 16px minmax(0, 1fr) auto; align-items: baseline; gap: 4px 8px; font-size: 0.8125rem; line-height: 1.45; font-variant-numeric: tabular-nums; }
.investment-mobile-formula__row + .investment-mobile-formula__row { margin-top: 4px; }
.investment-mobile-formula__row--result { margin-top: 6px; padding-top: 6px; border-top: 1px solid var(--f7-list-item-border-color, rgba(127, 127, 127, 0.24)); font-weight: 600; }
.investment-mobile-formula__op { text-align: center; opacity: 0.65; }
.investment-mobile-formula__label { overflow-wrap: anywhere; }
.investment-mobile-formula__value { text-align: end; white-space: nowrap; }
.investment-mobile-formula__muted { opacity: 0.65; }
</style>
