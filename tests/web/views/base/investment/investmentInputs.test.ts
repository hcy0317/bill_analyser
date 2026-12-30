const { effectScope, nextTick } = jest.requireActual('vue') as typeof import('../../../../../src/web/node_modules/vue');
const mockApi = {
    listInvestmentScopes: jest.fn(), getInvestmentReport: jest.fn(), createInvestmentScope: jest.fn(), putInvestmentSnapshot: jest.fn(),
    deleteInvestmentSnapshot: jest.fn(), setInvestmentFee: jest.fn(), removeInvestmentFee: jest.fn(), closeInvestmentScope: jest.fn(),
    reopenInvestmentScope: jest.fn(), deleteInvestmentScope: jest.fn(), findInvestmentFeeBills: jest.fn()
};
const mockAccounts = {
    allPlainAccounts: [
        { id: '2', name: 'A股账户', currency: 'CNY', visible: true },
        { id: '3', name: '美股账户', currency: 'USD', visible: true },
        { id: '4', name: '无币种账户', currency: '', visible: true }
    ],
    allAccountsMap: { '2': { name: 'A股账户', currency: 'CNY' } } as Record<string, { name: string; currency: string }>,
    loadAllAccounts: jest.fn()
};
jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: mockApi }));
jest.mock('@/stores/account.ts', () => ({ useAccountsStore: () => mockAccounts }));
jest.mock('@/locales/helpers.ts', () => ({ useI18n: () => ({
    tt: (text: string) => text,
    getCurrentDecimalSeparator: () => '.',
    parseAmountFromLocalizedNumerals: (text: string) => Number(text) * 100,
    formatAmountToLocalizedNumeralsWithCurrency: (minor: number, currency = 'CNY') => `${(minor / 100).toFixed(2)} ${currency}`,
    formatAmountToLocalizedNumeralsWithoutDigitGrouping: (minor: number) => (minor / 100).toFixed(2)
}) }));

import { inputTime, parseInputTime, parseInvestmentAmount } from '@/views/base/investment/inputs.ts';
import { useInvestmentPage } from '@/views/base/investment/useInvestmentPage.ts';

test('requires an explicit valuation, preserves zero and uses minor units once', () => {
    const parse = jest.fn((text: string) => Number(text) * 100);
    expect(() => parseInvestmentAmount('', parse)).toThrow();
    expect(parse).not.toHaveBeenCalled();
    expect(parseInvestmentAmount('0', parse)).toBe(0);
    expect(parseInvestmentAmount('12.34', parse)).toBe(1234);
    expect(() => parseInvestmentAmount('oops', parse)).toThrow();
    expect(() => parseInvestmentAmount('1', () => 1.5)).toThrow();
    expect(() => parseInvestmentAmount('1', () => Number.MAX_SAFE_INTEGER + 1)).toThrow();
    for (const text of ['-', '.', '1.239', '12abc', '1,234.56']) {
        expect(() => parseInvestmentAmount(text, () => 0)).toThrow();
    }
    expect(parseInvestmentAmount('12,34', () => 1234, ',')).toBe(1234);
});

test('date inputs round trip exact second boundaries in the visible local timezone', () => {
    expect(parseInputTime(inputTime(1735689617))).toBe(1735689617);
    expect(() => parseInputTime('')).toThrow();
    expect(() => parseInputTime('bad')).toThrow();
    expect(() => parseInputTime('2025-02-30T12:00:00')).toThrow();
    expect(inputTime(Number.NaN)).toBe('');
});

test('useInvestmentPage supports quick ranges, auto currency derivation, missing snapshot actions and transaction deep links', async () => {
    const ok = (result: unknown) => ({ data: { success: true, result } });
    const activeScope = { id: 1, name: '组合', accountIds: [2], currency: 'CNY', startTime: 1704067200, version: 1, closedAt: null as number | null };
    const baseReport = {
        scope: activeScope, startTime: activeScope.startTime, endTime: 1735689600, basisToken: 'b1', snapshots: [], fees: [], closureHistory: [],
        missingEvidence: ['opening_total_assets_missing', 'closing_total_assets_missing'], profitBasis: 'period', movementCount: 0, movements: [],
        summary: { currency: 'CNY', cashFlowsComplete: true, issues: [], contributionsMinorUnits: 0, withdrawalsMinorUnits: 0, internalTransfersMinorUnits: 0, investmentIncomeMinorUnits: 0, investmentExpensesMinorUnits: 0, deductedFeesMinorUnits: 0, netCashFlowMinorUnits: 0, profitMinorUnits: null, nativeCurrencyFlows: [] }
    };
    jest.resetAllMocks();
    mockAccounts.loadAllAccounts.mockResolvedValue([]);
    mockApi.listInvestmentScopes.mockResolvedValue(ok([activeScope]));
    mockApi.getInvestmentReport.mockImplementation(() => Promise.resolve(ok(JSON.parse(JSON.stringify(baseReport)))));
    mockApi.putInvestmentSnapshot.mockResolvedValue({ data: { success: false } });

    const owner = effectScope();
    const state = owner.run(useInvestmentPage)!;
    try {
        // Before load: no selectedScope
        expect(state.scopeAccounts.value).toBe('');
        expect(state.missingSnapshotActions.value).toEqual([]);
        await state.applyQuickRange('sinceStart');
        await state.applyQuickRange('last90d');
        await state.applyQuickRange('ytd');

        // Auto-derive currency from first selected account until manually overridden
        state.showCreate.value = true;
        state.scopeForm.accountIds = [3];
        await nextTick();
        expect(state.scopeForm.currency).toBe('USD');
        state.scopeForm.accountIds = [4];
        await nextTick();
        expect(state.scopeForm.currency).toBe('USD');
        state.setScopeCurrency('EUR');
        state.scopeForm.accountIds = [2];
        await nextTick();
        expect(state.scopeForm.currency).toBe('EUR');
        // Clearing currency or closing create dialog re-enables auto-derivation
        state.setScopeCurrency('');
        state.showCreate.value = false;
        await nextTick();
        state.showCreate.value = true;
        state.scopeForm.accountIds = [];
        await nextTick();
        state.scopeForm.accountIds = [2];
        await nextTick();
        expect(state.scopeForm.currency).toBe('CNY');

        // Load report and verify missingSnapshotActions + quick range with active & closed scopes
        await state.load();
        expect(state.missingSnapshotActions.value).toEqual([
            { target: 'opening', labelKey: 'Opening total assets' },
            { target: 'closing', labelKey: 'Closing total assets' }
        ]);
        expect(await state.applyQuickRange('ytd')).toBe(true);
        expect(await state.applyQuickRange('last90d')).toBe(true);
        expect(await state.applyQuickRange('sinceStart')).toBe(true);
        expect(state.startTime.value).toBe(activeScope.startTime);

        // Closed scope whose closedAt equals startTime guards endTime > startTime
        state.scopes.value = [{ ...activeScope, closedAt: activeScope.startTime }];
        expect(await state.applyQuickRange('sinceStart')).toBe(true);
        expect(state.endTime.value).toBe(activeScope.startTime + 1);

        // Saving snapshot failure keeps inline editor open
        state.newSnapshot(activeScope.startTime);
        state.snapshotForm.amount = '100.00';
        await state.saveSnapshot();
        expect(state.showSnapshot.value).toBe(true);

        // Transaction deep-link route builder for movements and fees
        expect(state.transactionRoute({ billId: 101, occurredAt: 1735689600, accountIds: [1, 2, 2, null] })).toEqual({
            path: '/transaction/list',
            query: { dateType: '255', minTime: String(1735689600 - 86400), maxTime: String(1735689600 + 86400), accountIds: '1,2' }
        });
        expect(state.transactionRoute({ billId: 202, amountMinorUnits: 1500, inPeriod: true, isFee: true })).toEqual({
            path: '/transaction/list',
            query: {
                dateType: '255',
                minTime: String(baseReport.startTime),
                maxTime: String(baseReport.endTime),
                type: '3',
                amountFilterCents: 'eq:1500'
            }
        });
        expect(state.transactionRoute({ billId: 203, amountMinorUnits: null, inPeriod: false, isFee: true })).toEqual({
            path: '/transaction/list',
            query: { dateType: '0', type: '3' }
        });
        expect(state.transactionRoute({ billId: 204 })).toEqual({
            path: '/transaction/list',
            query: { dateType: '0' }
        });
    } finally {
        owner.stop();
    }
});
