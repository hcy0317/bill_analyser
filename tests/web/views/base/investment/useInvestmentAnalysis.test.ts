jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: {} }));

import { useInvestmentAnalysis } from '@/views/base/investment/useInvestmentAnalysis.ts';
import type { InvestmentReport, InvestmentScope } from '@/models/investment.ts';

const scope: InvestmentScope = { id: 1, name: '投资', accountIds: [2, 3], currency: 'CNY', startTime: 1735689600, version: 1, closedAt: null };
const report: InvestmentReport = {
    scope, startTime: 1735689600, endTime: 1735862400, billCount: 2, movementCount: 2, movements: [],
    basisToken: 'current-inputs', snapshots: [], fees: [], closureHistory: [], missingEvidence: ['closing_total_assets_missing'], profitBasis: 'period',
    summary: {
        currency: 'CNY', cashFlowsComplete: true, issues: [], contributionsMinorUnits: 1000000,
        withdrawalsMinorUnits: 200000, internalTransfersMinorUnits: 0, investmentIncomeMinorUnits: 0,
        investmentExpensesMinorUnits: 0, deductedFeesMinorUnits: 0, netCashFlowMinorUnits: -800000, profitMinorUnits: null, nativeCurrencyFlows: []
    }
};

function response<T>(result: T) { return { data: { success: true, result } } as any; }

test('shows server unknown profit without replacing it by cash outflow or zero', async () => {
    const api = {
        listInvestmentScopes: jest.fn().mockResolvedValue(response([scope])),
        getInvestmentReport: jest.fn().mockResolvedValue(response(report))
    } as any;
    const state = useInvestmentAnalysis(api);
    await state.load();
    expect(state.report.value?.summary.profitMinorUnits).toBeNull();
    expect(state.report.value?.summary.netCashFlowMinorUnits).toBe(-800000);
    expect(state.selectedId.value).toBe(1);
});

test('changing the displayed interval marks range dirty without blanking report and still blocks stale closure', async () => {
    const api = {
        listInvestmentScopes: jest.fn().mockResolvedValue(response([scope])),
        getInvestmentReport: jest.fn((_id: number, start: number, end: number) => Promise.resolve(response({ ...report, startTime: start, endTime: end }))),
        closeInvestmentScope: jest.fn()
    } as any;
    const state = useInvestmentAnalysis(api);
    await state.load();
    expect(state.isRangeDirty.value).toBe(false);
    const previousReport = state.report.value;
    state.endTime.value += 1;
    expect(state.report.value).toEqual(previousReport);
    expect(state.isRangeDirty.value).toBe(true);
    expect(await state.closeScope({ complete: true, zeroOpening: true, empty: true })).toBe(false);
    expect(api.closeInvestmentScope).not.toHaveBeenCalled();
    expect(await state.loadReport()).toBe(true);
    expect(state.isRangeDirty.value).toBe(false);
});

test('unsafe JSON amounts fail visibly instead of rendering rounded financial values', async () => {
    const api = {
        listInvestmentScopes: jest.fn().mockResolvedValue(response([scope])),
        getInvestmentReport: jest.fn().mockResolvedValue(response({ ...report, summary: { ...report.summary, profitMinorUnits: Number.MAX_SAFE_INTEGER + 1 } }))
    } as any;
    const state = useInvestmentAnalysis(api);
    await state.load();
    expect(state.report.value).toBeNull();
    expect(state.error.value).not.toBeNull();
});

test('sends snapshot CAS and the displayed closure evidence without optimistic profit', async () => {
    const api = {
        listInvestmentScopes: jest.fn().mockResolvedValue(response([scope])),
        getInvestmentReport: jest.fn().mockResolvedValue(response(report)),
        putInvestmentSnapshot: jest.fn().mockResolvedValue(response(null)),
        closeInvestmentScope: jest.fn().mockResolvedValue(response(scope))
    } as any;
    const state = useInvestmentAnalysis(api);
    await state.load();
    state.endTime.value = report.endTime;
    await state.loadReport();
    const listCallsBeforeSnapshot = api.listInvestmentScopes.mock.calls.length;
    const reportCallsBeforeSnapshot = api.getInvestmentReport.mock.calls.length;
    expect(await state.saveSnapshot({ asOfTime: 1735862400, totalAssetsMinorUnits: 850000, expectedVersion: 4 })).toBe(true);
    expect(api.putInvestmentSnapshot).toHaveBeenCalledWith(1, { asOfTime: 1735862400, totalAssetsMinorUnits: 850000, expectedVersion: 4 });
    expect(api.listInvestmentScopes).toHaveBeenCalledTimes(listCallsBeforeSnapshot);
    expect(api.getInvestmentReport).toHaveBeenCalledTimes(reportCallsBeforeSnapshot + 1);
    expect(state.report.value?.summary.profitMinorUnits).toBeNull();
    expect(await state.closeScope({ complete: true, zeroOpening: true, empty: true })).toBe(true);
    expect(api.listInvestmentScopes).toHaveBeenCalledTimes(listCallsBeforeSnapshot + 1);
    expect(api.closeInvestmentScope).toHaveBeenCalledWith(1, {
        expectedVersion: 1, endTime: 1735862400, basisToken: 'current-inputs',
        confirmCompleteCashFlows: true, confirmZeroOpeningAssets: true, confirmNoRemainingAssets: true
    });
});

test('all reporting mutations use current versions and preserve ledger-only fee references', async () => {
    const api = {
        listInvestmentScopes: jest.fn().mockResolvedValue(response([scope])),
        getInvestmentReport: jest.fn().mockResolvedValue(response(report)),
        createInvestmentScope: jest.fn().mockResolvedValue(response(scope)),
        deleteInvestmentSnapshot: jest.fn().mockResolvedValue(response(null)),
        setInvestmentFee: jest.fn().mockResolvedValue(response(null)),
        removeInvestmentFee: jest.fn().mockResolvedValue(response(null)),
        reopenInvestmentScope: jest.fn().mockResolvedValue(response(scope)),
        deleteInvestmentScope: jest.fn().mockResolvedValue(response(null)),
        findInvestmentFeeBills: jest.fn().mockResolvedValue(response({items: []}))
    } as any;
    const state = useInvestmentAnalysis(api);
    await state.load();
    const listCallsAfterLoad = api.listInvestmentScopes.mock.calls.length;
    await state.createScope({name: '组合', accountIds: [2], currency: 'CNY', startTime: 1735689600});
    expect(api.listInvestmentScopes).toHaveBeenCalledTimes(listCallsAfterLoad + 1);
    const listCallsBeforeSnapshotDelete = api.listInvestmentScopes.mock.calls.length;
    await state.deleteSnapshot({asOfTime: 1735862400, version: 7, currency: 'CNY', totalAssetsMinorUnits: 0});
    expect(api.deleteInvestmentSnapshot).toHaveBeenCalledWith(1, 1735862400, 7);
    expect(api.listInvestmentScopes).toHaveBeenCalledTimes(listCallsBeforeSnapshotDelete);
    api.getInvestmentReport.mockResolvedValueOnce(response({ ...report, scope: { ...scope, version: 2 } }));
    await state.setFee(99, true);
    expect(api.setInvestmentFee).toHaveBeenCalledWith(1, 99, true, 1);
    expect(api.listInvestmentScopes).toHaveBeenCalledTimes(listCallsBeforeSnapshotDelete);
    expect(state.selectedScope.value?.version).toBe(2);
    await state.removeFee(99);
    expect(api.removeInvestmentFee).toHaveBeenCalledWith(1, 99, 2);
    expect(api.listInvestmentScopes).toHaveBeenCalledTimes(listCallsBeforeSnapshotDelete);
    await state.reopenScope();
    expect(api.reopenInvestmentScope).toHaveBeenCalledWith(1, 2);
    expect(api.listInvestmentScopes).toHaveBeenCalledTimes(listCallsBeforeSnapshotDelete + 1);
    await state.searchFees('托管');
    expect(api.findInvestmentFeeBills).toHaveBeenCalledWith('托管');
    await state.deleteScope();
    expect(api.deleteInvestmentScope).toHaveBeenCalledWith(1, 1);
    expect(api.listInvestmentScopes).toHaveBeenCalledTimes(listCallsBeforeSnapshotDelete + 2);
});

function deferred<T = any>() {
    let resolve!: (value: T) => void;
    let reject!: (error: unknown) => void;
    const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
    return { promise, resolve, reject };
}

test('late list, report and search results cannot overwrite newer selections', async () => {
    const first = deferred();
    const late = deferred();
    const search = deferred();
    const api = {
        listInvestmentScopes: jest.fn().mockReturnValueOnce(first.promise).mockResolvedValue(response([scope])),
        getInvestmentReport: jest.fn().mockResolvedValue(response(report)),
        findInvestmentFeeBills: jest.fn().mockReturnValueOnce(search.promise).mockResolvedValue(response({ items: [{ id: '9' }] }))
    } as any;
    const state = useInvestmentAnalysis(api);
    const pending = state.load();
    await state.load();
    first.resolve(response([]));
    expect(await pending).toBe(false);
    expect(state.selectedId.value).toBe(1);
    api.getInvestmentReport.mockReturnValueOnce(late.promise);
    const read = state.loadReport();
    await state.selectScope(null);
    late.resolve(response(report));
    expect(await read).toBe(false);
    expect(state.report.value).toBeNull();
    expect(state.loading.value).toBe(false);
    const finding = state.searchFees('old');
    await state.searchFees('new');
    search.resolve(response({ items: [{ id: '8' }] }));
    expect(await finding).toBe(false);
    expect(state.feeCandidates.value[0]?.id).toBe('9');
});

test('failures stay visible, duplicate writes are blocked, and mutations do not invent a report', async () => {
    const pending = deferred();
    const api = {
        listInvestmentScopes: jest.fn().mockResolvedValue(response([scope])),
        getInvestmentReport: jest.fn().mockResolvedValue(response(report)),
        putInvestmentSnapshot: jest.fn().mockReturnValueOnce(pending.promise).mockResolvedValue({ data: { success: false } }),
        findInvestmentFeeBills: jest.fn().mockResolvedValue({ data: { success: false } })
    } as any;
    const state = useInvestmentAnalysis(api);
    const draft = { asOfTime: report.endTime, totalAssetsMinorUnits: 0, expectedVersion: null };
    expect(await state.saveSnapshot(draft)).toBe(false);
    expect(await state.deleteSnapshot({ ...draft, currency: 'CNY', version: 1 })).toBe(false);
    expect(await state.removeFee(1)).toBe(false);
    expect(await state.setFee(1, true)).toBe(false);
    expect(await state.reopenScope()).toBe(false);
    expect(await state.deleteScope()).toBe(false);
    await state.load();
    expect(await state.saveSnapshot({ ...draft, totalAssetsMinorUnits: 1.5 })).toBe(false);
    expect(await state.setFee(Number.MAX_SAFE_INTEGER + 1, true)).toBe(false);
    const writing = state.saveSnapshot(draft);
    expect(state.report.value).not.toBeNull();
    expect(await state.saveSnapshot(draft)).toBe(false);
    expect(await state.selectScope(null)).toBe(false);
    pending.reject(new Error('conflict'));
    expect(await writing).toBe(false);
    expect(state.error.value).toBe('conflict');
    expect(state.report.value).not.toBeNull();
    expect(await state.saveSnapshot(draft)).toBe(false);
    expect(state.saving.value).toBe(false);
    expect(state.report.value).not.toBeNull();
    expect(await state.searchFees('x')).toBe(false);
    expect(state.searchingFees.value).toBe(false);
    expect(state.feeCandidates.value).toEqual([]);
    api.listInvestmentScopes.mockResolvedValueOnce({ data: { success: false } });
    expect(await state.load()).toBe(false);
    expect(state.report.value).not.toBeNull();
    api.getInvestmentReport.mockResolvedValueOnce({ data: { success: false } });
    expect(await state.loadReport()).toBe(false);
    expect(state.report.value).not.toBeNull();
    state.endTime.value = state.startTime.value;
    expect(await state.loadReport()).toBe(false);
    expect(state.error.value).toBe('Invalid investment interval');
    expect(state.report.value).not.toBeNull();
});

test('empty accounts and a closed group use their explicit boundaries', async () => {
    const api = {
        listInvestmentScopes: jest.fn().mockResolvedValueOnce(response([])).mockResolvedValue(response([{ ...scope, closedAt: report.endTime }])),
        getInvestmentReport: jest.fn().mockResolvedValue(response(report))
    } as any;
    const state = useInvestmentAnalysis(api);
    expect(await state.load()).toBe(false);
    expect(state.selectedId.value).toBeNull();
    await state.load();
    expect(state.endTime.value).toBe(report.endTime);
    await state.selectScope(scope.id);
    expect(state.endTime.value).toBe(report.endTime);
});

test('reopenScope works from selectedScope when report is null and scope deletion clears report', async () => {
    const closedScope: InvestmentScope = { ...scope, version: 5, closedAt: report.endTime };
    const otherScope: InvestmentScope = { ...scope, id: 2, name: '其他', version: 1, closedAt: null };
    const api = {
        listInvestmentScopes: jest.fn()
            .mockResolvedValueOnce(response([closedScope, otherScope]))
            .mockResolvedValueOnce(response([{ ...closedScope, version: 6, closedAt: null }, otherScope]))
            .mockResolvedValueOnce(response([])),
        getInvestmentReport: jest.fn()
            .mockRejectedValueOnce(new Error('temporary 500'))
            .mockResolvedValue(response({ ...report, scope: { ...closedScope, version: 6, closedAt: null } })),
        reopenInvestmentScope: jest.fn().mockResolvedValue(response({ ...closedScope, version: 6, closedAt: null })),
        deleteInvestmentScope: jest.fn().mockResolvedValue(response(null))
    } as any;
    const state = useInvestmentAnalysis(api);
    expect(await state.load()).toBe(false);
    expect(state.report.value).toBeNull();
    expect(state.selectedScope.value?.closedAt).toBe(report.endTime);
    expect(await state.reopenScope()).toBe(true);
    expect(api.reopenInvestmentScope).toHaveBeenCalledWith(closedScope.id, 5);
    expect(state.report.value).not.toBeNull();
    // Switching to another scope clears report synchronously
    const switching = state.selectScope(otherScope.id);
    expect(state.report.value).toBeNull();
    await switching;
    // Deleting last scope returns empty scopes and clears report
    expect(await state.deleteScope()).toBe(true);
    expect(state.selectedId.value).toBeNull();
    expect(state.report.value).toBeNull();
});
