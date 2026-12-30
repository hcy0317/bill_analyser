import { computed, reactive, ref, watch } from 'vue';
import { useI18n } from '@/locales/helpers.ts';
import { useAccountsStore } from '@/stores/account.ts';
import type { InvestmentSnapshot, InvestmentFeeCandidate } from '@/models/investment.ts';
import { getApiErrorMessageOrDefault } from '@/lib/api_error.ts';
import { useInvestmentAnalysis } from './useInvestmentAnalysis.ts';
import { inputTime, parseInputTime, parseInvestmentAmount } from './inputs.ts';

export type InvestmentQuickRange = 'ytd' | 'last90d' | 'sinceStart';

export interface InvestmentMissingSnapshotAction {
    target: 'opening' | 'closing';
    labelKey: 'Opening total assets' | 'Closing total assets';
}

export interface InvestmentTransactionRouteOptions {
    billId: number;
    occurredAt?: number;
    accountIds?: Array<number | null>;
    amountMinorUnits?: number | null;
    inPeriod?: boolean;
    isFee?: boolean;
}

export interface InvestmentProfitFormulaTerm {
    key: 'closingAssets' | 'openingAssets' | 'contributions' | 'withdrawals' | 'deductedFees' | 'profit';
    labelKey: string;
    label: string;
    operator: '' | '+' | '−' | '=';
    amountCents: number | null;
    display: string;
    kind: 'result' | 'positive' | 'negative' | 'neutral';
}

export function useInvestmentPage() {
    const state = useInvestmentAnalysis();
    const reportStartTime = computed(() => state.report.value?.startTime ?? state.startTime.value);
    const reportEndTime = computed(() => state.report.value?.endTime ?? state.endTime.value);
    const accounts = useAccountsStore();
    const { tt, getCurrentDecimalSeparator, parseAmountFromLocalizedNumerals, formatAmountToLocalizedNumeralsWithCurrency, formatAmountToLocalizedNumeralsWithoutDigitGrouping } = useI18n();
    const showCreate = ref(false);
    const showSnapshot = ref(false);
    const currencyManuallyEdited = ref(false);
    const timezone = Intl.DateTimeFormat().resolvedOptions().timeZone;
    const scopeForm = reactive({ name: '', accountIds: [] as number[], currency: 'CNY', start: inputTime(Math.floor(new Date(new Date().getFullYear(), 0, 1).getTime() / 1000)) });
    const snapshotForm = reactive({ time: '', amount: '', version: null as number | null });
    const feeKeyword = ref('');
    const feeBillId = ref<number | null>(null);
    const feeTreatment = ref('');
    const feeIncluded = computed(() => feeTreatment.value === 'included' ? true : feeTreatment.value === 'external' ? false : null);
    const confirmations = reactive({ complete: false, zeroOpening: false, empty: false });
    const pendingRemoval = ref<{ label: string; run: () => Promise<boolean> } | null>(null);
    const loadingAccounts = ref(false);
    let loadGeneration = 0;
    const busy = computed(() => state.loading.value || state.saving.value || loadingAccounts.value);
    const accountOptions = computed(() => accounts.allPlainAccounts.filter(account => account.visible).map(account => ({ title: `${account.name} (${account.currency})`, value: Number(account.id) })));
    const scopeAccounts = computed(() => state.selectedScope.value?.accountIds.map(id => {
        const account = accounts.allAccountsMap[String(id)];
        if (account) {
            return account.currency ? `${account.name} (${account.currency})` : account.name;
        }
        return accountOptions.value.find(option => option.value === id)?.title ?? `#${id}`;
    }).join(' · ') ?? '');
    const fromDraft = ref<string | null>(null);
    const untilDraft = ref<string | null>(null);
    const parseTimeOrInvalid = (value: string) => { try { return parseInputTime(value); } catch { return Number.NaN; } };
    watch(state.startTime, (value) => {
        if (Number.isSafeInteger(value)) { fromDraft.value = null; }
    }, { flush: 'sync' });
    watch(state.endTime, (value) => {
        if (Number.isSafeInteger(value)) { untilDraft.value = null; }
    }, { flush: 'sync' });
    const fromInput = computed({
        get: () => fromDraft.value ?? inputTime(state.startTime.value),
        set: value => {
            const parsed = parseTimeOrInvalid(value);
            if (Number.isSafeInteger(parsed)) {
                fromDraft.value = null;
                state.startTime.value = parsed;
            } else {
                fromDraft.value = value;
                state.startTime.value = Number.NaN;
            }
        }
    });
    const untilInput = computed({
        get: () => untilDraft.value ?? inputTime(state.endTime.value),
        set: value => {
            const parsed = parseTimeOrInvalid(value);
            if (Number.isSafeInteger(parsed)) {
                untilDraft.value = null;
                state.endTime.value = parsed;
            } else {
                untilDraft.value = value;
                state.endTime.value = Number.NaN;
            }
        }
    });
    const money = (value: number | null, currency?: string) => value === null ? tt('Unknown') : formatAmountToLocalizedNumeralsWithCurrency(value, currency ?? state.selectedScope.value?.currency);
    const date = (time: number) => new Date(time * 1000).toLocaleString(undefined, { timeZoneName: 'short' });
    const accountName = (id: number | null) => id === null ? tt('Unknown') : accounts.allAccountsMap[String(id)]?.name ?? `#${id}`;
    const feeOptions = computed(() => state.feeCandidates.value.map((bill: InvestmentFeeCandidate) => ({
        value: Number(bill.id), title: `${date(bill.time)} · ${bill.comment || `#${bill.id}`} · ${money(bill.amountCents, accounts.allAccountsMap[bill.sourceAccountId]?.currency)}`
    })));
    const metrics = computed(() => {
        const summary = state.report.value?.summary;
        if (!summary) { return []; }
        return [
            { key: 'contributions', label: 'External investment contributions', value: summary.contributionsMinorUnits },
            { key: 'withdrawals', label: 'External investment withdrawals', value: summary.withdrawalsMinorUnits },
            { key: 'netCashFlow', label: 'Investment net cash flow', value: summary.netCashFlowMinorUnits },
            { key: 'internalTransfers', label: 'Internal investment transfers', value: summary.internalTransfersMinorUnits },
            { key: 'investmentIncome', label: 'Investment account income', value: summary.investmentIncomeMinorUnits },
            { key: 'investmentExpenses', label: 'Investment account expenses', value: summary.investmentExpensesMinorUnits },
            { key: 'deductedFees', label: 'Additional external investment fees', value: summary.deductedFeesMinorUnits }
        ].map(item => ({ ...item, display: summary.cashFlowsComplete ? money(item.value) : tt('Unknown') }));
    });
    const profitFormula = computed<InvestmentProfitFormulaTerm[]>(() => {
        const current = state.report.value;
        if (!current) { return []; }
        const { summary, snapshots } = current;
        const complete = summary.cashFlowsComplete;
        const term = (
            key: InvestmentProfitFormulaTerm['key'],
            operator: InvestmentProfitFormulaTerm['operator'],
            labelKey: string,
            amountCents: number | null,
            kind: InvestmentProfitFormulaTerm['kind']
        ): InvestmentProfitFormulaTerm => ({
            key,
            operator,
            labelKey,
            label: tt(labelKey),
            amountCents,
            display: money(amountCents, summary.currency),
            kind
        });
        const withdrawals = complete ? summary.withdrawalsMinorUnits : null;
        const contributions = complete ? summary.contributionsMinorUnits : null;
        const deductedFees = complete ? summary.deductedFeesMinorUnits : null;
        if (current.profitBasis === 'stale_closure') { return []; }
        if (current.profitBasis === 'closed') {
            return [
                term('withdrawals', '', 'External investment withdrawals', withdrawals, 'positive'),
                term('contributions', '−', 'External investment contributions', contributions, 'negative'),
                term('deductedFees', '−', 'Additional external investment fees', deductedFees, 'negative'),
                term('profit', '=', 'Final investment profit or loss', summary.profitMinorUnits, 'result')
            ];
        }
        const openingAssets = snapshots.find(snapshot => snapshot.asOfTime === current.startTime)?.totalAssetsMinorUnits ?? null;
        const closingAssets = snapshots.find(snapshot => snapshot.asOfTime === current.endTime)?.totalAssetsMinorUnits ?? null;
        return [
            term('closingAssets', '', 'Closing total assets', closingAssets, 'neutral'),
            term('openingAssets', '−', 'Opening total assets', openingAssets, 'neutral'),
            term('contributions', '−', 'External investment contributions', contributions, 'negative'),
            term('withdrawals', '+', 'External investment withdrawals', withdrawals, 'positive'),
            term('deductedFees', '−', 'Additional external investment fees', deductedFees, 'negative'),
            term('profit', '=', 'Period investment profit or loss', summary.profitMinorUnits, 'result')
        ];
    });
    const missingSnapshotActions = computed<InvestmentMissingSnapshotAction[]>(() => {
        const reasons = state.report.value?.missingEvidence ?? [];
        const actions: InvestmentMissingSnapshotAction[] = [];
        if (reasons.includes('opening_total_assets_missing')) {
            actions.push({ target: 'opening', labelKey: 'Opening total assets' });
        }
        if (reasons.includes('closing_total_assets_missing')) {
            actions.push({ target: 'closing', labelKey: 'Closing total assets' });
        }
        return actions;
    });

    watch(state.selectedId, () => { showSnapshot.value = false; pendingRemoval.value = null; feeBillId.value = null; feeTreatment.value = ''; fromDraft.value = null; untilDraft.value = null; });
    watch(() => [state.selectedId.value, state.startTime.value, state.endTime.value, state.report.value?.basisToken], () => {
        confirmations.complete = false; confirmations.zeroOpening = false; confirmations.empty = false;
    });
    watch(() => scopeForm.accountIds[0], (firstAccountId) => {
        if (currencyManuallyEdited.value || firstAccountId === undefined) { return; }
        const account = accounts.allAccountsMap[String(firstAccountId)]
            ?? accounts.allPlainAccounts.find(item => Number(item.id) === firstAccountId);
        if (account?.currency) {
            scopeForm.currency = account.currency;
        }
    });
    watch(showCreate, (opened) => {
        if (!opened) {
            currencyManuallyEdited.value = false;
        }
    });

    async function load(): Promise<void> {
        const generation = ++loadGeneration;
        loadingAccounts.value = true;
        try {
            const [accountsResult] = await Promise.allSettled([
                accounts.loadAllAccounts({ force: false }),
                state.load()
            ]);
            if (generation === loadGeneration && accountsResult.status === 'rejected' && !state.error.value) {
                state.error.value = getApiErrorMessageOrDefault(accountsResult.reason, 'Failed to load investment analysis');
            }
        } finally {
            if (generation === loadGeneration) {
                loadingAccounts.value = false;
            }
        }
    }

    function setScopeCurrency(currency: string): void {
        scopeForm.currency = currency;
        currencyManuallyEdited.value = Boolean(currency.trim());
    }

    async function applyQuickRange(preset: InvestmentQuickRange): Promise<boolean> {
        const now = Math.floor(Date.now() / 1000);
        const scope = state.selectedScope.value;
        const scopeStart = scope?.startTime;
        const targetEnd = scope?.closedAt ?? now;
        let targetStart: number;
        if (preset === 'sinceStart') {
            targetStart = scopeStart ?? Math.floor(new Date(new Date().getFullYear(), 0, 1).getTime() / 1000);
        } else if (preset === 'last90d') {
            const ninetyDaysAgo = targetEnd - 90 * 86400;
            targetStart = scopeStart !== undefined ? Math.max(scopeStart, ninetyDaysAgo) : ninetyDaysAgo;
        } else {
            const yearStart = Math.floor(new Date(new Date(targetEnd * 1000).getFullYear(), 0, 1).getTime() / 1000);
            targetStart = scopeStart !== undefined ? Math.max(scopeStart, yearStart) : yearStart;
        }
        state.startTime.value = targetStart;
        state.endTime.value = targetEnd > targetStart ? targetEnd : targetStart + 1;
        return state.loadReport();
    }

    function transactionRoute(options: InvestmentTransactionRouteOptions): { path: string; query: Record<string, string> } {
        const query: Record<string, string> = {};
        if (options.occurredAt !== undefined && Number.isFinite(options.occurredAt) && options.occurredAt > 0) {
            query['dateType'] = '255';
            query['minTime'] = String(Math.max(1, options.occurredAt - 86400));
            query['maxTime'] = String(options.occurredAt + 86400);
        } else if (options.isFee && options.inPeriod && Number.isFinite(reportStartTime.value) && Number.isFinite(reportEndTime.value) && reportEndTime.value >= reportStartTime.value) {
            query['dateType'] = '255';
            query['minTime'] = String(Math.max(1, reportStartTime.value));
            query['maxTime'] = String(reportEndTime.value);
        } else {
            query['dateType'] = '0';
        }
        if (options.isFee) {
            query['type'] = '3';
            if (options.amountMinorUnits !== null && options.amountMinorUnits !== undefined && Number.isSafeInteger(options.amountMinorUnits)) {
                query['amountFilterCents'] = `eq:${Math.abs(options.amountMinorUnits)}`;
            }
        }
        const validAccountIds = (options.accountIds ?? []).filter((id): id is number => id !== null && Number.isFinite(id));
        if (validAccountIds.length) {
            query['accountIds'] = [...new Set(validAccountIds)].join(',');
        }
        return { path: '/transaction/list', query };
    }

    async function create(): Promise<void> {
        try {
            const saved = await state.createScope({ name: scopeForm.name, accountIds: scopeForm.accountIds, currency: scopeForm.currency, startTime: parseInputTime(scopeForm.start) });
            if (saved) { showCreate.value = false; scopeForm.name = ''; currencyManuallyEdited.value = false; }
        } catch (cause) { state.error.value = getApiErrorMessageOrDefault(cause, 'Failed to save investment analysis'); }
    }

    function editSnapshot(snapshot: InvestmentSnapshot): void {
        snapshotForm.time = inputTime(snapshot.asOfTime);
        snapshotForm.amount = formatAmountToLocalizedNumeralsWithoutDigitGrouping(snapshot.totalAssetsMinorUnits, snapshot.currency);
        snapshotForm.version = snapshot.version;
        showSnapshot.value = true;
    }

    function newSnapshot(time = reportEndTime.value): void {
        const existing = state.report.value?.snapshots.find(snapshot => snapshot.asOfTime === time);
        if (existing) { editSnapshot(existing); return; }
        snapshotForm.time = inputTime(time); snapshotForm.amount = ''; snapshotForm.version = null; showSnapshot.value = true;
    }

    async function saveSnapshot(): Promise<void> {
        try {
            const saved = await state.saveSnapshot({ asOfTime: parseInputTime(snapshotForm.time), totalAssetsMinorUnits: parseInvestmentAmount(snapshotForm.amount, parseAmountFromLocalizedNumerals, getCurrentDecimalSeparator()), expectedVersion: snapshotForm.version });
            if (saved) { showSnapshot.value = false; }
        } catch (cause) { state.error.value = getApiErrorMessageOrDefault(cause, 'Failed to save investment analysis'); }
    }

    function askRemove(label: string, run: () => Promise<boolean>): void {
        const id = state.selectedId.value;
        pendingRemoval.value = { label, run: () => id === state.selectedId.value ? run() : Promise.resolve(false) };
    }
    async function confirmRemove(): Promise<void> {
        const removal = pendingRemoval.value;
        pendingRemoval.value = null;
        if (removal) { await removal.run(); }
    }

    async function linkFee(): Promise<void> {
        if (feeBillId.value !== null && feeIncluded.value !== null && await state.setFee(feeBillId.value, feeIncluded.value)) { feeBillId.value = null; feeTreatment.value = ''; }
    }

    function toggleAccount(id: number, checked: boolean): void {
        scopeForm.accountIds = checked ? [...new Set([...scopeForm.accountIds, id])] : scopeForm.accountIds.filter(value => value !== id);
    }

    return { ...state, tt, timezone, showCreate, showSnapshot, scopeForm, snapshotForm, feeKeyword, feeBillId, feeIncluded, feeTreatment, confirmations,
        pendingRemoval, busy, accountOptions, scopeAccounts, fromInput, untilInput, money, date, feeOptions, load, create, editSnapshot,
        newSnapshot, saveSnapshot, askRemove, confirmRemove, linkFee, metrics, profitFormula, missingSnapshotActions, toggleAccount, accountName,
        reportStartTime, reportEndTime, setScopeCurrency, applyQuickRange, transactionRoute };
}
