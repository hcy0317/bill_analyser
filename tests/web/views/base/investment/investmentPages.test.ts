const vue = jest.requireActual('vue') as any;
const hooks: Array<() => unknown> = [];
jest.mock('vue', () => ({ ...jest.requireActual('vue'), onMounted: (callback: () => unknown) => hooks.push(callback) }));
let controller: any;
jest.mock('@/views/base/investment/useInvestmentPage.ts', () => ({ useInvestmentPage: () => controller }));
const Desktop = jest.requireActual('@/views/desktop/statistics/InvestmentPage.vue').default;
const Mobile = jest.requireActual('@/views/mobile/statistics/InvestmentPage.vue').default;
let warn: jest.SpyInstance;
beforeEach(() => {
    warn = jest.spyOn(console, 'warn').mockImplementation(() => undefined);
    hooks.length = 0;
    const snapshot = { asOfTime: 200, totalAssetsMinorUnits: 1234, currency: 'CNY', version: 2 };
    controller = {
        reportStartTime: vue.computed(() => controller.report.value?.startTime ?? controller.startTime.value),
        reportEndTime: vue.computed(() => controller.report.value?.endTime ?? controller.endTime.value),
        tt: (key: string) => key, timezone: 'Asia/Shanghai', money: (amount: number | null) => amount === null ? 'Unknown' : String(amount / 100), date: (time: number) => String(time), accountName: (id: number | null) => id === null ? 'Unknown' : `Account ${id}`,
        showCreate: vue.ref(true), showSnapshot: vue.ref(true), scopeForm: vue.reactive({ name: '组合', currency: 'CNY', accountIds: [2], start: '' }), snapshotForm: vue.reactive({ time: '', amount: '12.34', version: 2 }),
        feeKeyword: vue.ref('托管'), feeBillId: vue.ref(8), feeIncluded: vue.ref(false), feeTreatment: vue.ref('external'), confirmations: vue.reactive({ complete: true, zeroOpening: true, empty: true }),
        pendingRemoval: vue.ref({ label: '组合', run: jest.fn() }), busy: vue.ref(false), accountOptions: vue.ref([{ title: 'Account 2', value: 2 }]), scopeAccounts: vue.ref('Account 2'), fromInput: vue.ref(''), untilInput: vue.ref(''), feeOptions: vue.ref([{ title: '托管费', value: 8 }]),
        scopes: vue.ref([{ id: 1, name: '组合', accountIds: [2], startTime: 100, closedAt: null }]), selectedId: vue.ref(1), selectedScope: vue.ref({ id: 1, name: '组合', startTime: 100, currency: 'CNY', closedAt: null }),
        report: vue.ref({ summary: { profitMinorUnits: 5000, cashFlowsComplete: false, issues: [{ billId: 0, reason: 'scope_accounts_changed' }, { billId: 8, reason: 'fee_bill_unavailable' }], nativeCurrencyFlows: [{ currency: 'USD', contributionsMinorUnits: 100, withdrawalsMinorUnits: 80, internalTransfersMinorUnits: 20, investmentIncomeMinorUnits: 10, investmentExpensesMinorUnits: 2, deductedFeesMinorUnits: 1 }] }, snapshots: [snapshot], fees: [{ billId: 8, amountMinorUnits: 200, currency: 'CNY', alreadyIncluded: false, available: true, inPeriod: true }], closureHistory: [{ endTime: 190, reopenedAt: 200 }], missingEvidence: ['opening_total_assets_missing', 'closing_total_assets_missing'], profitBasis: 'period', movementCount: 1, movements: [{ billId: 1, occurredAt: 150, sourceAccountId: 1, destinationAccountId: 2, sourceCurrency: 'CNY', destinationCurrency: 'CNY', amountMinorUnits: 100, destinationAmountMinorUnits: 90 }] }),
        metrics: vue.ref([
            { key: 'contributions', label: 'External investment contributions', display: '100 CNY' },
            { key: 'withdrawals', label: 'External investment withdrawals', display: '20 CNY' },
            { key: 'netCashFlow', label: 'Investment net cash flow', display: '-80 CNY' },
            { key: 'customFallback', label: 'Custom metric', display: '0 CNY' }
        ]),
        profitFormula: vue.ref([
            { key: 'closingAssets', operator: '', labelKey: 'Closing total assets', label: 'Closing total assets', amountCents: 850000, display: '8500 CNY', kind: 'neutral' },
            { key: 'openingAssets', operator: '−', labelKey: 'Opening total assets', label: 'Opening total assets', amountCents: null, display: 'Unknown', kind: 'neutral' },
            { key: 'contributions', operator: '−', labelKey: 'External investment contributions', label: 'External investment contributions', amountCents: 1000000, display: '10000 CNY', kind: 'negative' },
            { key: 'withdrawals', operator: '+', labelKey: 'External investment withdrawals', label: 'External investment withdrawals', amountCents: 200000, display: '2000 CNY', kind: 'positive' },
            { key: 'deductedFees', operator: '−', labelKey: 'Additional external investment fees', label: 'Additional external investment fees', amountCents: 0, display: '0 CNY', kind: 'negative' },
            { key: 'profit', operator: '=', labelKey: 'Period investment profit or loss', label: 'Period investment profit or loss', amountCents: 5000, display: '50 CNY', kind: 'result' }
        ]),
        missingSnapshotActions: vue.ref([{ target: 'opening', labelKey: 'Opening total assets' }, { target: 'closing', labelKey: 'Closing total assets' }]),
        startTime: vue.ref(100), endTime: vue.ref(200), isRangeDirty: vue.ref(false), error: vue.ref('conflict'), loading: vue.ref(false), saving: vue.ref(false), searchingFees: vue.ref(false)
    };
    for (const name of ['load', 'create', 'editSnapshot', 'newSnapshot', 'saveSnapshot', 'confirmRemove', 'linkFee', 'toggleAccount', 'loadReport', 'selectScope', 'deleteSnapshot', 'setFee', 'removeFee', 'closeScope', 'reopenScope', 'deleteScope', 'searchFees', 'setScopeCurrency', 'applyQuickRange']) controller[name] = jest.fn().mockResolvedValue(true);
    controller.transactionRoute = jest.fn((options: { billId: number }) => ({ path: '/transaction/list', query: { keyword: String(options.billId) } }));
    controller.askRemove = jest.fn((_label: string, run: () => void) => run());
});
afterEach(() => warn.mockRestore());

function nodes(component: any) {
    const bindings = component.setup({}, { attrs: {}, slots: {}, emit: jest.fn(), expose: jest.fn() });
    const result: any[] = [];
    const seen = new Set();
    function visit(node: any) {
        if (Array.isArray(node)) { node.forEach(visit); return; }
        if (!node || typeof node !== 'object' || seen.has(node)) return;
        seen.add(node); result.push(node);
        if (Array.isArray(node.children)) node.children.forEach(visit);
        else if (node.children && typeof node.children === 'object') Object.values(node.children).forEach((slot: any) => { if (typeof slot === 'function') visit(slot({})); });
    }
    visit(component.render({}, [], {}, vue.proxyRefs(bindings), {}, {}));
    return result;
}

test('desktop separates initial loading, failed group fetch and empty groups', async () => {
    controller.scopes.value = [];
    controller.report.value = null;
    controller.showCreate.value = false;
    const stages = () => nodes(Desktop).filter(node => node.props?.class === 'finance-empty-stage');
    controller.loading.value = true;
    expect(stages().map(node => node.props.role)).toEqual(['status']);
    controller.loading.value = false;
    expect(stages().map(node => node.props.role)).toEqual(['alert']);
    const retry = nodes(Desktop).find(node => node.type === 'v-btn' && node.props?.onClick === controller.load);
    await retry.props.onClick();
    expect(controller.load).toHaveBeenCalledTimes(1);
    controller.error.value = '';
    expect(stages().map(node => node.props.role)).toEqual([undefined]);
    expect(nodes(Desktop).some(node => node.children === 'No investment account group')).toBe(true);
});

test('desktop shows exactly one report state and offers retry after failure', () => {
    controller.report.value = null;
    const reportStates = () => nodes(Desktop).map(node => node.props?.['data-testid'])
        .filter(id => id?.startsWith('investment.report.'));
    controller.loading.value = true;
    expect(reportStates()).toEqual(['investment.report.loading']);
    controller.loading.value = false;
    expect(reportStates()).toEqual(['investment.report.error']);
    const retry = nodes(Desktop).find(node => node.type === 'v-btn' && node.props?.onClick === controller.loadReport);
    retry.props.onClick();
    expect(controller.loadReport).toHaveBeenCalledTimes(1);
    controller.error.value = '';
    expect(reportStates()).toEqual(['investment.report.empty']);
});

test('desktop native Vuetify dashboard and horizontal tabs stay alert-free and contract-compliant', () => {
    const rendered = nodes(Desktop);
    expect(rendered.filter(node => node.type === 'v-alert')).toHaveLength(0);
    expect(rendered.filter(node => node.type === 'v-expansion-panels')).toHaveLength(0);
    expect(rendered[0]?.type).toBe('v-row');
    expect(rendered[0]?.props?.class).toContain('match-height');
    expect(rendered[0]?.props?.class).toContain('investment-workspace');
    expect(rendered[0]?.props?.['data-testid']).toBe('desktop.investment.page');
    expect(rendered.some(node => node.props?.class?.includes?.('ba-canvas-page'))).toBe(false);
    expect(rendered.some(node => node.props?.class?.includes?.('ba-page-hero'))).toBe(false);
    expect(rendered.some(node => node.props?.class?.includes?.('ba-surface-card'))).toBe(false);
    expect(rendered.some(node => node.props?.class?.includes?.('ba-icon-badge'))).toBe(false);
    expect(rendered.some(node => node.props?.class?.includes?.('ba-pill-toggle'))).toBe(false);
    expect(rendered.some(node => node.props?.class?.includes?.('title-and-toolbar'))).toBe(true);
    expect(rendered.some(node => node.type === 'v-btn-group' && node.props?.variant === 'outlined' && node.props?.density === 'compact')).toBe(true);
    expect(rendered.some(node => node.props?.class?.includes?.('finance-page-description'))).toBe(false);
    expect(rendered.some(node => node.type === 'v-tabs')).toBe(true);
    expect(rendered.some(node => node.type === 'v-tabs-window')).toBe(true);
    expect(rendered.some(node => node.props?.role === 'alert')).toBe(true);
    expect(rendered.some(node => node.props?.role === 'status')).toBe(true);
    expect(rendered.some(node => node.props?.['data-testid'] === 'investment.profit.formula')).toBe(true);
    expect(rendered.some(node => node.props?.['data-testid'] === 'investment.delete.dialog')).toBe(true);
    expect(rendered.some(node => node.type === 'v-toolbar' && node.props?.color === 'error')).toBe(false);
    expect(rendered.some(node => /finance-notice--(error|warning|success|info)/.test(String(node.props?.class ?? '')))).toBe(false);
    expect(rendered.some(node => node.props?.class?.includes?.('occurrence-editor-card'))).toBe(true);
    expect(rendered.some(node => node.props?.inputmode === 'decimal')).toBe(true);
    expect(rendered.some(node => node.props?.to?.path === '/transaction/list')).toBe(true);
    const texts = rendered.filter(node => typeof node.children === 'string').map(node => node.children).join(' ');
    expect(texts).toContain('conflict');
    expect(texts).toContain('opening_total_assets_missing');
    expect(texts).toContain('Active Group');
    expect(texts).toContain('Year to Date');
    expect(texts).toContain('Last 90 Days');
    expect(texts).toContain('Since Start');
    expect(texts).toContain('Investment total asset snapshots');
});

test.each([['desktop', Desktop], ['mobile', Mobile]])('%s page renders current evidence and forwards reporting-only actions', async (name, component) => {
    const rendered = nodes(component);
    const texts = rendered.filter(node => typeof node.children === 'string').map(node => node.children).join(' ');
    expect(texts).toContain('Period investment profit or loss');
    expect(texts).toContain('Net cash flow is not profit.');
    expect(rendered.some(node => node.props?.['data-testid'] === 'investment.profit')).toBe(true);
    expect(rendered.some(node => node.props?.['data-testid'] === (name === 'desktop' ? 'investment.profit.formula' : 'mobile.investment.profit.formula'))).toBe(true);
    // Exercise every real UI event with its expected event shape, including nested remove callbacks.
    for (const node of rendered) for (const [key, handler] of Object.entries(node.props ?? {})) {
        if (!key.startsWith('on') || typeof handler !== 'function') continue;
        if (key.startsWith('onUpdate:')) {
            if (node.type === 'v-tabs' || node.type === 'v-tabs-window') {
                (handler as any)('snapshots');
                (handler as any)('movements');
            } else if (node.type === 'v-dialog') {
                (handler as any)(true);
                (handler as any)(false);
            } else {
                (handler as any)(key === 'onUpdate:modelValue' ? false : '12.34');
            }
        } else if (key === 'onChange') (handler as any)({ target: { value: '2', checked: true } });
        else if (key === 'onKeyup') (handler as any)({ key: 'Enter' });
        else await (handler as any)();
    }
    for (const callback of hooks) callback();
    expect(controller.newSnapshot).toHaveBeenCalledWith(100);
    expect(controller.newSnapshot).toHaveBeenCalledWith(200);
    expect(controller.saveSnapshot).toHaveBeenCalled();
    expect(controller.askRemove).toHaveBeenCalled();
    expect(controller.deleteSnapshot).toHaveBeenCalled();
    expect(controller.removeFee).toHaveBeenCalledWith(8);
    expect(controller.closeScope).toHaveBeenCalled();
    expect(controller.load).toHaveBeenCalled();
    if (name === 'desktop') {
        expect(controller.applyQuickRange).toHaveBeenCalledWith('ytd');
        expect(controller.applyQuickRange).toHaveBeenCalledWith('last90d');
        expect(controller.applyQuickRange).toHaveBeenCalledWith('sinceStart');
        expect(controller.setScopeCurrency).toHaveBeenCalled();
        expect(controller.transactionRoute).toHaveBeenCalledWith(expect.objectContaining({ billId: 1 }));
        expect(controller.transactionRoute).toHaveBeenCalledWith(expect.objectContaining({ billId: 8 }));
    }
});

test('desktop quick range button group highlights active preset and snapshot prompt switches to snapshots tab', async () => {
    const bindings = Desktop.setup({}, { attrs: {}, slots: {}, emit: jest.fn(), expose: jest.fn() });
    const proxy = vue.proxyRefs(bindings);
    const collect = () => {
        const result: any[] = [];
        const seen = new Set();
        const visit = (node: any) => {
            if (Array.isArray(node)) { node.forEach(visit); return; }
            if (!node || typeof node !== 'object' || seen.has(node)) return;
            seen.add(node); result.push(node);
            if (Array.isArray(node.children)) node.children.forEach(visit);
            else if (node.children && typeof node.children === 'object') Object.values(node.children).forEach((slot: any) => { if (typeof slot === 'function') visit(slot({})); });
        };
        visit(Desktop.render({}, [], {}, proxy, {}, {}));
        return result;
    };
    const initial = collect();
    const ytdBtn = initial.find(node => node.props?.class?.includes?.('investment-range-btn'));
    expect(ytdBtn?.props?.active).toBe(false);
    expect(ytdBtn?.props?.color).toBe('default');
    await ytdBtn.props.onClick();
    const afterQuickRange = collect();
    const activeBtn = afterQuickRange.find(node => node.props?.class?.includes?.('investment-range-btn') && node.props?.active === true);
    expect(activeBtn?.props?.color).toBe('primary');
    const applyBtn = afterQuickRange.find(node => node.props?.class?.includes?.('investment-apply-btn'));
    expect(applyBtn?.props?.variant).toBe('outlined');
    expect(applyBtn?.props?.color).toBe('default');
    await applyBtn.props.onClick();
    const afterApply = collect();
    expect(afterApply.some(node => node.props?.class?.includes?.('investment-range-btn') && node.props?.active === true)).toBe(false);
    const promptBtn = afterApply.find(node => node.props?.class?.includes?.('investment-snapshot-prompt-btn'));
    expect(promptBtn?.props?.variant).toBe('outlined');
    expect(promptBtn?.props?.size).toBe('small');
    promptBtn.props.onClick();
    const afterPrompt = collect();
    const tabs = afterPrompt.find(node => node.type === 'v-tabs');
    expect(tabs?.props?.modelValue).toBe('snapshots');
});

test.each([Desktop, Mobile])('empty, loading, missing, positive, negative, closed and unavailable states remain renderable', async component => {
    controller.showCreate.value = false; controller.showSnapshot.value = false; controller.pendingRemoval.value = null;
    controller.scopes.value = []; controller.report.value = null; controller.error.value = null; controller.missingSnapshotActions.value = [];
    const emptyNodes = nodes(component);
    expect(emptyNodes.length).toBeGreaterThan(0);
    for (const node of emptyNodes) if (typeof node.props?.onClick === 'function') await node.props.onClick();
    controller.showCreate.value = false;
    controller.loading.value = true; expect(nodes(component).length).toBeGreaterThan(0);
    controller.scopes.value = [{ id: 1, name: '组合' }]; controller.selectedScope.value = undefined;
    expect(nodes(component).length).toBeGreaterThan(0);
    controller.selectedScope.value = { id: 1, startTime: 100, currency: 'CNY', closedAt: null };
    controller.report.value = { summary: { profitMinorUnits: 250, cashFlowsComplete: true, issues: [], nativeCurrencyFlows: [] }, missingEvidence: [], profitBasis: 'period', snapshots: [], fees: [], movements: [], movementCount: 0, closureHistory: [] };
    expect(nodes(component).length).toBeGreaterThan(0);
    controller.selectedScope.value = { id: 1, startTime: 100, currency: 'CNY', closedAt: 200 };
    for (const amount of [null, 100, -100]) {
        controller.report.value = { summary: { profitMinorUnits: amount, cashFlowsComplete: true, issues: [], nativeCurrencyFlows: [] }, missingEvidence: [], profitBasis: 'closed', snapshots: [], fees: [{ billId: 8, amountMinorUnits: null, currency: null, alreadyIncluded: true, available: false, inPeriod: false }, { billId: 9, amountMinorUnits: 500, currency: 'CNY', alreadyIncluded: true, available: true, inPeriod: true }, { billId: 10, amountMinorUnits: 300, currency: 'CNY', alreadyIncluded: false, available: false, inPeriod: true }], movements: [{ billId: 1, occurredAt: 100, sourceAccountId: null, destinationAccountId: 2, sourceCurrency: null, destinationCurrency: null, amountMinorUnits: 0, destinationAmountMinorUnits: null }], movementCount: 1, closureHistory: [] };
        const rendered = nodes(component);
        for (const node of rendered) if (typeof node.props?.onClick === 'function') await node.props.onClick();
        expect(rendered.some(node => node.props?.['data-testid'] === 'investment.profit')).toBe(true);
    }
    expect(controller.reopenScope).toHaveBeenCalled();
});

test.each([['desktop', Desktop], ['mobile', Mobile]])('%s page renders dirty range hint, stale_closure reopen, negative/zero formula terms, and error with preserved report', async (name, component) => {
    controller.isRangeDirty.value = true;
    controller.error.value = 'temporary network error';
    controller.selectedScope.value = { id: 1, name: '组合', startTime: 100, currency: 'CNY', closedAt: 200 };
    controller.report.value = {
        ...controller.report.value,
        profitBasis: 'stale_closure',
        missingEvidence: ['closure_evidence_changed'],
        summary: { ...controller.report.value.summary, profitMinorUnits: -500 }
    };
    controller.profitFormula.value = [
        { key: 'withdrawals', operator: '', labelKey: 'External investment withdrawals', label: 'External investment withdrawals', amountCents: 0, display: '0 CNY', kind: 'positive' },
        { key: 'contributions', operator: '−', labelKey: 'External investment contributions', label: 'External investment contributions', amountCents: 500, display: '5 CNY', kind: 'negative' },
        { key: 'deductedFees', operator: '−', labelKey: 'Additional external investment fees', label: 'Additional external investment fees', amountCents: 0, display: '0 CNY', kind: 'negative' },
        { key: 'profit', operator: '=', labelKey: 'Final investment profit or loss', label: 'Final investment profit or loss', amountCents: -500, display: '-5 CNY', kind: 'result' }
    ];
    const rendered = nodes(component);
    expect(rendered.some(node => node.props?.role === 'alert')).toBe(true);
    expect(rendered.some(node => node.props?.['data-testid'] === 'investment.profit')).toBe(true);
    expect(rendered.some(node => node.props?.['data-testid'] === (name === 'desktop' ? 'investment.range.dirty' : 'mobile.investment.range.dirty'))).toBe(true);
    const texts = rendered.filter(node => typeof node.children === 'string').map(node => node.children).join(' ');
    expect(texts).toContain('Date range changed. Click Apply to refresh the report.');
    expect(texts).toContain('Reopen investment group');
    expect(texts).toContain('temporary network error');
    // Reopen remains enabled when closed scope has report === null
    controller.report.value = null;
    controller.profitFormula.value = [];
    const withoutReport = nodes(component);
    expect(withoutReport.some(node => node.props?.role === 'alert')).toBe(true);
    const reopenBtns = withoutReport.filter(node =>
        (node.type === 'v-btn' || node.type === 'f7-button')
        && typeof node.props?.onClick === 'function'
        && JSON.stringify(typeof node.children?.default === 'function' ? node.children.default() : node.children ?? '').includes('Reopen investment group')
    );
    expect(reopenBtns.length).toBeGreaterThan(0);
    for (const btn of reopenBtns) {
        expect(btn.props?.disabled).not.toBe(true);
        await btn.props.onClick();
    }
    expect(controller.reopenScope).toHaveBeenCalled();
    if (name === 'desktop') {
        // Retry in top error banner falls back to load() when scopes is empty during create
        controller.scopes.value = [];
        controller.showCreate.value = true;
        const duringCreate = nodes(component);
        const retryBtn = duringCreate.find(node =>
            node.type === 'v-btn'
            && typeof node.props?.onClick === 'function'
            && JSON.stringify(typeof node.children?.default === 'function' ? node.children.default() : node.children ?? '').includes('Retry')
        );
        expect(retryBtn).toBeDefined();
        await retryBtn.props.onClick();
        expect(controller.load).toHaveBeenCalled();
    }
});

test.each([['desktop', Desktop], ['mobile', Mobile]])('%s snapshot buttons use the displayed report despite dirty and invalid dates', (name, component) => {
    controller.report.value.startTime = 100;
    controller.report.value.endTime = 200;
    controller.isRangeDirty.value = true;
    controller.missingSnapshotActions.value = [];
    for (const draft of [300, Number.NaN]) {
        controller.startTime.value = draft;
        controller.endTime.value = draft + 100;
        const rendered = nodes(component);
        const buttons = rendered.filter(node => node.type === (name === 'desktop' ? 'v-btn' : 'f7-button'));
        for (const [label, time] of [['Opening total assets', 100], ['Closing total assets', 200]]) {
            const button = buttons.find(node => {
                const children = node.children?.default?.() ?? node.children;
                return Array.isArray(children) ? children.some(child => child.children === label) : children === label;
            });
            button.props.onClick();
            expect(controller.newSnapshot).toHaveBeenLastCalledWith(time);
        }
        if (name === 'desktop') {
            expect(controller.transactionRoute).toHaveBeenCalledWith({ billId: 8, amountMinorUnits: 200, inPeriod: true, isFee: true });
        }
    }
});

test('desktop missing-snapshot CTA uses loaded report boundaries instead of dirty or NaN inputs', () => {
    const T1 = 1735689600;
    const T2 = 1735862400;
    const T3 = 1736035200;
    controller.startTime.value = T1;
    controller.endTime.value = T2;
    controller.report.value = {
        ...controller.report.value,
        startTime: T1,
        endTime: T2,
        missingEvidence: ['opening_total_assets_missing', 'closing_total_assets_missing']
    };
    controller.missingSnapshotActions.value = [
        { target: 'opening', labelKey: 'Opening total assets' },
        { target: 'closing', labelKey: 'Closing total assets' }
    ];

    const getPromptButtons = () => nodes(Desktop).filter(node => node.props?.class?.includes?.('investment-snapshot-prompt-btn'));

    // Edit endTime to T3 without clicking Apply (dirty range)
    controller.endTime.value = T3;
    controller.isRangeDirty.value = true;
    const [, closingBtnDirty] = getPromptButtons();
    closingBtnDirty.props.onClick();
    expect(controller.newSnapshot).toHaveBeenLastCalledWith(T2);

    // Edit endTime to NaN (partial/invalid datetime input) without clicking Apply
    controller.endTime.value = Number.NaN;
    const [, closingBtnNaN] = getPromptButtons();
    closingBtnNaN.props.onClick();
    expect(controller.newSnapshot).toHaveBeenLastCalledWith(T2);

    // Edit startTime to dirty and NaN without clicking Apply
    controller.startTime.value = T3;
    const [openingBtnDirty] = getPromptButtons();
    openingBtnDirty.props.onClick();
    expect(controller.newSnapshot).toHaveBeenLastCalledWith(T1);

    controller.startTime.value = Number.NaN;
    const [openingBtnNaN] = getPromptButtons();
    openingBtnNaN.props.onClick();
    expect(controller.newSnapshot).toHaveBeenLastCalledWith(T1);

    // Fallback to startTime/endTime if report becomes null before handler runs
    controller.startTime.value = T1;
    controller.endTime.value = T3;
    controller.report.value = null;
    openingBtnDirty.props.onClick();
    expect(controller.newSnapshot).toHaveBeenLastCalledWith(T1);
    closingBtnDirty.props.onClick();
    expect(controller.newSnapshot).toHaveBeenLastCalledWith(T3);
});
