const { effectScope, nextTick } = jest.requireActual('vue') as typeof import('../../../../../src/web/node_modules/vue');

const api = {
    listInvestmentScopes: jest.fn(), getInvestmentReport: jest.fn(), createInvestmentScope: jest.fn(), putInvestmentSnapshot: jest.fn(),
    deleteInvestmentSnapshot: jest.fn(), setInvestmentFee: jest.fn(), removeInvestmentFee: jest.fn(), closeInvestmentScope: jest.fn(),
    reopenInvestmentScope: jest.fn(), deleteInvestmentScope: jest.fn(), findInvestmentFeeBills: jest.fn()
};
const accounts = {
    allPlainAccounts: [{ id: '2', name: '投资', currency: 'CNY', visible: true }, { id: '3', name: '隐藏', currency: 'USD', visible: false }],
    allAccountsMap: { '2': { name: '投资', currency: 'CNY' }, '3': { name: '隐藏', currency: 'USD' }, '4': { name: '无币种' } },
    loadAllAccounts: jest.fn()
};
jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: api }));
jest.mock('@/stores/account.ts', () => ({ useAccountsStore: () => accounts }));
jest.mock('@/locales/helpers.ts', () => ({ useI18n: () => ({
    tt: (text: string) => text,
    getCurrentDecimalSeparator: () => '.',
    parseAmountFromLocalizedNumerals: (text: string) => Number(text) * 100,
    formatAmountToLocalizedNumeralsWithCurrency: (minor: number, currency = 'CNY') => `${(minor / 100).toFixed(2)} ${currency}`,
    formatAmountToLocalizedNumeralsWithoutDigitGrouping: (minor: number) => (minor / 100).toFixed(2)
}) }));
import { useInvestmentPage } from '@/views/base/investment/useInvestmentPage.ts';

const scope = { id: 1, name: '组合', accountIds: [2, 99], currency: 'CNY', startTime: 1735689600, version: 3, closedAt: null };
const snapshot = { asOfTime: 1735862400, totalAssetsMinorUnits: 12345, currency: 'CNY', version: 4 };
const report = {
    scope, startTime: scope.startTime, endTime: snapshot.asOfTime, basisToken: 'fresh', snapshots: [snapshot], fees: [], closureHistory: [], missingEvidence: [], profitBasis: 'period', billCount: 1,
    summary: { currency: 'CNY', cashFlowsComplete: true, issues: [], contributionsMinorUnits: 1000000, withdrawalsMinorUnits: 200000, internalTransfersMinorUnits: 0, investmentIncomeMinorUnits: 0, investmentExpensesMinorUnits: 0, deductedFeesMinorUnits: 0, netCashFlowMinorUnits: -800000, profitMinorUnits: null, nativeCurrencyFlows: [] }
};
const ok = (result: unknown) => ({ data: { success: true, result } });
let owner: ReturnType<typeof effectScope>;
beforeEach(() => {
    jest.resetAllMocks();
    owner = effectScope();
    api.listInvestmentScopes.mockResolvedValue(ok([scope])); api.getInvestmentReport.mockImplementation(() => Promise.resolve(ok(JSON.parse(JSON.stringify(report)))));
    api.createInvestmentScope.mockResolvedValue(ok(scope)); api.putInvestmentSnapshot.mockResolvedValue(ok(snapshot));
    api.setInvestmentFee.mockResolvedValue(ok(null)); accounts.loadAllAccounts.mockResolvedValue([]);
});
afterEach(() => owner.stop());
const page = () => owner.run(useInvestmentPage)!;

test('in-period fee routes and the default closing snapshot follow the loaded report through dirty and invalid drafts', async () => {
    const state = page();
    expect(state.reportStartTime.value).toBe(state.startTime.value);
    expect(state.reportEndTime.value).toBe(state.endTime.value);
    await state.load();
    for (const [from, until] of [['2025-03-01T00:00:00', '2025-03-02T00:00:00'], ['bad', '2025-03-']] as const) {
        state.fromInput.value = from;
        state.untilInput.value = until;
        expect(state.isRangeDirty.value).toBe(true);
        expect(state.transactionRoute({ billId: 8, isFee: true, inPeriod: true, amountMinorUnits: 200 }).query).toEqual({
            dateType: '255', minTime: String(report.startTime), maxTime: String(report.endTime), type: '3', amountFilterCents: 'eq:200'
        });
        state.newSnapshot();
        expect(state.snapshotForm.version).toBe(snapshot.version);
    }
});

test('shared page keeps input/display in yuan, API in cents, and does not invent unknown amounts', async () => {
    const state = page();
    expect(state.metrics.value).toEqual([]);
    await state.load();
    expect(state.accountOptions.value).toHaveLength(1);
    expect(state.scopeAccounts.value).toBe('投资 (CNY) · #99');
    expect(state.accountName(2)).toBe('投资'); expect(state.accountName(99)).toBe('#99'); expect(state.accountName(null)).toBe('Unknown');
    expect(state.money(12345)).toBe('123.45 CNY');
    expect(state.money(null)).toBe('Unknown');
    expect(state.metrics.value[0]?.display).toBe('10000.00 CNY');
    state.report.value!.summary.cashFlowsComplete = false;
    expect(state.metrics.value[0]?.display).toBe('Unknown');
    state.editSnapshot(snapshot);
    expect(state.snapshotForm.amount).toBe('123.45');
    expect(state.snapshotForm.version).toBe(4);
    state.snapshotForm.amount = '125.50';
    await state.saveSnapshot();
    expect(api.putInvestmentSnapshot).toHaveBeenCalledWith(1, { asOfTime: snapshot.asOfTime, totalAssetsMinorUnits: 12550, expectedVersion: 4 });
    expect(state.showSnapshot.value).toBe(false);
    state.newSnapshot(snapshot.asOfTime);
    expect(state.snapshotForm.version).toBe(4);
    state.newSnapshot(scope.startTime);
    expect(state.snapshotForm.amount).toBe('');
    expect(state.snapshotForm.version).toBeNull();
    state.snapshotForm.amount = 'bad';
    await state.saveSnapshot();
    expect(state.showSnapshot.value).toBe(true);
    expect(state.error.value).toBe('Invalid investment total assets');
});

test('failed saves preserve drafts, selections reset closure assertions and removals stay bound to the group', async () => {
    const state = page(); await state.load();
    state.showCreate.value = true; state.scopeForm.name = '新组合'; state.scopeForm.accountIds = [2]; state.scopeForm.start = 'invalid';
    await state.create(); expect(state.showCreate.value).toBe(true);
    state.scopeForm.start = '2025-01-01T00:00:00'; api.createInvestmentScope.mockRejectedValueOnce(new Error('conflict'));
    await state.create(); expect(state.scopeForm.name).toBe('新组合');
    await state.load(); await state.create();
    expect(state.showCreate.value).toBe(false); expect(state.scopeForm.name).toBe('');
    state.toggleAccount(2, true); state.toggleAccount(2, true); state.toggleAccount(3, true); state.toggleAccount(2, false);
    expect(state.scopeForm.accountIds).toEqual([3]);
    state.confirmations.complete = true; state.confirmations.empty = true; state.confirmations.zeroOpening = true;
    state.fromInput.value = '2025-01-02T00:00:00'; await nextTick();
    expect(state.confirmations.complete).toBe(false);
    expect(state.fromInput.value).toBe('2025-01-02T00:00:00');
    state.fromInput.value = '2025-01-'; expect(state.fromInput.value).toBe('2025-01-'); expect(Number.isNaN(state.startTime.value)).toBe(true);
    state.untilInput.value = 'bad'; expect(state.untilInput.value).toBe('bad'); expect(Number.isNaN(state.endTime.value)).toBe(true);
    state.fromInput.value = '2025-01-02T00:00:00'; expect(state.fromInput.value).toBe('2025-01-02T00:00:00');
    expect(Number.isSafeInteger(state.startTime.value)).toBe(true);
    const remove = jest.fn().mockResolvedValue(true);
    state.askRemove('组合', remove);
    state.selectedId.value = 2;
    await state.confirmRemove(); expect(remove).not.toHaveBeenCalled();
    await nextTick(); expect(state.pendingRemoval.value).toBeNull();
    state.askRemove('same', remove); await state.confirmRemove(); expect(remove).toHaveBeenCalledTimes(1);
    await state.confirmRemove(); expect(remove).toHaveBeenCalledTimes(1);
    state.untilInput.value = '2025-01-05T00:00:00';
    accounts.loadAllAccounts.mockRejectedValueOnce(new Error('accounts unavailable'));
    await state.load(); expect(state.error.value).toBe('accounts unavailable');
});

test('linking fees requires an explicit inclusion choice and server refresh; candidates retain ledger identity', async () => {
    const state = page(); await state.load();
    state.feeCandidates.value = [{ id: '8', time: scope.startTime, comment: '托管费', amountCents: 1234, sourceAccountId: '2' }, { id: '9', time: scope.startTime, comment: '', amountCents: 50, sourceAccountId: 'missing' }];
    expect(state.feeOptions.value[0]?.title).toContain('12.34 CNY'); expect(state.feeOptions.value[1]?.title).toContain('#9');
    await state.linkFee(); expect(api.setInvestmentFee).not.toHaveBeenCalled();
    state.feeBillId.value = 8; expect(state.feeIncluded.value).toBeNull();
    state.feeTreatment.value = 'external'; expect(state.feeIncluded.value).toBe(false);
    await state.linkFee(); expect(api.setInvestmentFee).toHaveBeenCalledWith(1, 8, false, 3);
    expect(state.feeBillId.value).toBeNull();
    state.feeBillId.value = 9; state.feeTreatment.value = 'included'; expect(state.feeIncluded.value).toBe(true);
    api.setInvestmentFee.mockRejectedValueOnce(new Error('conflict'));
    await state.linkFee(); expect(state.feeBillId.value).toBe(9); expect(state.feeTreatment.value).toBe('included');
    await state.load(); state.newSnapshot(); expect(state.showSnapshot.value).toBe(true);
});

test('load fetches accounts and investment scopes in parallel while preserving rejection errors', async () => {
    let resolveAccounts!: (value: unknown[]) => void;
    let resolveScopes!: (value: unknown) => void;
    accounts.loadAllAccounts.mockImplementationOnce(() => new Promise<unknown[]>(resolve => { resolveAccounts = resolve; }));
    api.listInvestmentScopes.mockImplementationOnce(() => new Promise(resolve => { resolveScopes = resolve; }));

    const state = page();
    const loadingPromise = state.load();
    expect(accounts.loadAllAccounts).toHaveBeenCalledWith({ force: false });
    expect(api.listInvestmentScopes).toHaveBeenCalledTimes(1);

    resolveAccounts([]);
    resolveScopes(ok([scope]));
    await loadingPromise;
    expect(state.error.value).toBeNull();
    expect(state.selectedScope.value?.id).toBe(1);

    let resolveSlowScopes!: (value: unknown) => void;
    accounts.loadAllAccounts.mockRejectedValueOnce(new Error('accounts down'));
    api.listInvestmentScopes.mockImplementationOnce(() => new Promise(resolve => { resolveSlowScopes = resolve; }));
    const failedLoad = state.load();
    resolveSlowScopes(ok([scope]));
    await failedLoad;
    expect(state.error.value).toBe('accounts down');
});

test('keeps busy true while accounts load is pending, preserves state.load error on reverse rejection, and ignores stale account rejection', async () => {
    // (c) busy stays true while accounts.loadAllAccounts is still pending after state.load finishes
    let resolveAccounts!: (value: unknown[]) => void;
    accounts.loadAllAccounts.mockImplementationOnce(() => new Promise<unknown[]>(resolve => { resolveAccounts = resolve; }));
    const state = page();
    const pendingLoad = state.load();
    await Promise.resolve();
    await Promise.resolve();
    expect(state.loading.value).toBe(false);
    expect(state.busy.value).toBe(true);
    resolveAccounts([]);
    await pendingLoad;
    expect(state.busy.value).toBe(false);

    // (a) reverse resolution: state.load rejects first, slow accounts rejects second -> preserves state.load error
    let rejectSlowAccounts!: (reason: unknown) => void;
    accounts.loadAllAccounts.mockImplementationOnce(() => new Promise<unknown[]>((_resolve, reject) => { rejectSlowAccounts = reject; }));
    api.listInvestmentScopes.mockRejectedValueOnce(new Error('scopes down'));
    const reverseLoad = state.load();
    await Promise.resolve();
    await Promise.resolve();
    expect(state.error.value).toBe('scopes down');
    expect(state.busy.value).toBe(true);
    rejectSlowAccounts(new Error('accounts down'));
    await reverseLoad;
    expect(state.error.value).toBe('scopes down');
    expect(state.busy.value).toBe(false);

    // (b) stale load account rejection after a newer load started -> does not clobber newer state/error or busy
    let rejectStaleAccounts!: (reason: unknown) => void;
    let resolveFreshAccounts!: (value: unknown[]) => void;
    accounts.loadAllAccounts
        .mockImplementationOnce(() => new Promise<unknown[]>((_resolve, reject) => { rejectStaleAccounts = reject; }))
        .mockImplementationOnce(() => new Promise<unknown[]>(resolve => { resolveFreshAccounts = resolve; }));
    const firstLoad = state.load();
    const secondLoad = state.load();
    rejectStaleAccounts(new Error('stale accounts failure'));
    await firstLoad;
    expect(state.busy.value).toBe(true);
    expect(state.error.value).toBeNull();
    resolveFreshAccounts([]);
    await secondLoad;
    expect(state.busy.value).toBe(false);
    expect(state.error.value).toBeNull();
});

test('computes profitFormula for period and closed modes, preserves hidden scope account names, and recovers partial datetime drafts', async () => {
    const openingSnapshot = { asOfTime: scope.startTime, totalAssetsMinorUnits: 500000, currency: 'CNY', version: 1 };
    const closingSnapshot = { asOfTime: snapshot.asOfTime, totalAssetsMinorUnits: 1350000, currency: 'CNY', version: 2 };
    const hiddenScope = { ...scope, accountIds: [2, 3, 4, 99] };
    api.listInvestmentScopes.mockResolvedValue(ok([hiddenScope]));
    api.getInvestmentReport.mockResolvedValueOnce(ok({
        ...report,
        scope: hiddenScope,
        snapshots: [openingSnapshot, closingSnapshot],
        profitBasis: 'period',
        summary: {
            ...report.summary,
            contributionsMinorUnits: 1000000,
            withdrawalsMinorUnits: 200000,
            deductedFeesMinorUnits: 10000,
            profitMinorUnits: 40000
        }
    }));
    const state = page();
    expect(state.profitFormula.value).toEqual([]);
    await state.load();
    // Hidden account 3 and currency-less account 4 retain display names via allAccountsMap
    expect(state.scopeAccounts.value).toBe('投资 (CNY) · 隐藏 (USD) · 无币种 · #99');
    // Period mode: closing - opening - contributions + withdrawals - fees = period profit
    expect(state.profitFormula.value).toEqual([
        { key: 'closingAssets', operator: '', labelKey: 'Closing total assets', label: 'Closing total assets', amountCents: 1350000, display: '13500.00 CNY', kind: 'neutral' },
        { key: 'openingAssets', operator: '−', labelKey: 'Opening total assets', label: 'Opening total assets', amountCents: 500000, display: '5000.00 CNY', kind: 'neutral' },
        { key: 'contributions', operator: '−', labelKey: 'External investment contributions', label: 'External investment contributions', amountCents: 1000000, display: '10000.00 CNY', kind: 'negative' },
        { key: 'withdrawals', operator: '+', labelKey: 'External investment withdrawals', label: 'External investment withdrawals', amountCents: 200000, display: '2000.00 CNY', kind: 'positive' },
        { key: 'deductedFees', operator: '−', labelKey: 'Additional external investment fees', label: 'Additional external investment fees', amountCents: 10000, display: '100.00 CNY', kind: 'negative' },
        { key: 'profit', operator: '=', labelKey: 'Period investment profit or loss', label: 'Period investment profit or loss', amountCents: 40000, display: '400.00 CNY', kind: 'result' }
    ]);
    // Missing snapshots & incomplete cashflows degrade cleanly to Unknown
    state.report.value = {
        ...state.report.value!,
        snapshots: [],
        summary: { ...state.report.value!.summary, cashFlowsComplete: false, profitMinorUnits: null }
    };
    expect(state.profitFormula.value.every(term => term.amountCents === null && term.display === 'Unknown')).toBe(true);
    // Closed mode: withdrawals - contributions - fees = final profit
    state.report.value = {
        ...state.report.value!,
        profitBasis: 'closed',
        summary: {
            ...state.report.value!.summary,
            cashFlowsComplete: true,
            withdrawalsMinorUnits: 1050000,
            contributionsMinorUnits: 1000000,
            deductedFeesMinorUnits: 10000,
            profitMinorUnits: 40000
        }
    };
    expect(state.profitFormula.value).toEqual([
        { key: 'withdrawals', operator: '', labelKey: 'External investment withdrawals', label: 'External investment withdrawals', amountCents: 1050000, display: '10500.00 CNY', kind: 'positive' },
        { key: 'contributions', operator: '−', labelKey: 'External investment contributions', label: 'External investment contributions', amountCents: 1000000, display: '10000.00 CNY', kind: 'negative' },
        { key: 'deductedFees', operator: '−', labelKey: 'Additional external investment fees', label: 'Additional external investment fees', amountCents: 10000, display: '100.00 CNY', kind: 'negative' },
        { key: 'profit', operator: '=', labelKey: 'Final investment profit or loss', label: 'Final investment profit or loss', amountCents: 40000, display: '400.00 CNY', kind: 'result' }
    ]);
    // Partial datetime draft survives typing and clears when quick range sets valid timestamps
    state.fromInput.value = '2025-';
    state.untilInput.value = '2025-02-';
    expect(state.fromInput.value).toBe('2025-');
    expect(state.untilInput.value).toBe('2025-02-');
    await state.applyQuickRange('ytd');
    expect(state.fromInput.value).not.toBe('2025-');
    expect(state.untilInput.value).not.toBe('2025-02-');
});

test('profitFormula returns empty array for stale_closure even when opening and closing snapshots exist', async () => {
    const openingSnapshot = { asOfTime: scope.startTime, totalAssetsMinorUnits: 500000, currency: 'CNY', version: 1 };
    const closingSnapshot = { asOfTime: snapshot.asOfTime, totalAssetsMinorUnits: 1350000, currency: 'CNY', version: 2 };
    const closedScope = { ...scope, closedAt: snapshot.asOfTime };
    api.listInvestmentScopes.mockResolvedValue(ok([closedScope]));
    api.getInvestmentReport.mockResolvedValueOnce(ok({
        ...report,
        scope: closedScope,
        snapshots: [openingSnapshot, closingSnapshot],
        missingEvidence: ['closure_evidence_changed'],
        profitBasis: 'stale_closure',
        summary: {
            ...report.summary,
            cashFlowsComplete: true,
            contributionsMinorUnits: 1000000,
            withdrawalsMinorUnits: 200000,
            deductedFeesMinorUnits: 10000,
            profitMinorUnits: null
        }
    }));
    const state = page();
    await state.load();
    expect(state.report.value?.profitBasis).toBe('stale_closure');
    expect(state.report.value?.snapshots).toHaveLength(2);
    expect(state.profitFormula.value).toEqual([]);
});
