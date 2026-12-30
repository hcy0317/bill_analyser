import { afterEach, beforeEach, describe, expect, jest, test } from '@jest/globals';
import { createPinia, setActivePinia } from 'pinia';
jest.mock('@/views/desktop/templates/OccurrencePanel.vue', () => {
    const vue = jest.requireActual('vue') as any;
    return {
        __esModule: true,
        default: {
            props: { compact: Boolean, showScheduleLink: Boolean },
            setup(props: { compact?: boolean; showScheduleLink?: boolean }) {
                return () => vue.h('div', {
                    'data-testid': 'mock-occurrence-panel',
                    'data-compact': String(Boolean(props.compact)),
                    'data-show-schedule-link': String(Boolean(props.showScheduleLink))
                });
            }
        }
    };
});
jest.mock('@/views/mobile/templates/OccurrencePanel.vue', () => ({ __esModule: true, default: { render: () => null } }));

const actualVue = jest.requireActual('vue') as any;
const push = jest.fn();
const replace = jest.fn();
const mockRoute = actualVue.reactive({ query: {} as Record<string, unknown> });
const navigate = jest.fn();
const load = jest.fn<() => Promise<boolean>>();
const detectRecurring = jest.fn<() => Promise<boolean>>();
const acceptRecurring = jest.fn<(...args: any[]) => Promise<boolean>>();
const rejectRecurring = jest.fn<(...args: any[]) => Promise<boolean>>();
const confirmWriteRecovery = jest.fn<(...args: any[]) => Promise<boolean>>();
const dismissAnomaly = jest.fn<(key: string) => void>();
const restoreDismissedAnomalies = jest.fn<() => void>();
const mockUser = actualVue.reactive({ currentUserBasicInfo: { username: 'alice' } });
const mockOccurrences = jest.fn<(status: string, offset: number) => Promise<{ data: { success: boolean; result: unknown[] } }>>();
let consoleWarnSpy: jest.SpiedFunction<typeof console.warn>;

const anomaly = {
    key: 'large_transaction:41',
    type: 'large_transaction' as const,
    severity: 'warning' as const,
    billIds: [41],
    amountCents: 12_345,
    occurredOn: '2026-08-12',
    category: 'Dining',
    counterparty: '',
    description: 'Coffee',
    message: ''
};

const duplicateAnomaly = {
    ...anomaly,
    key: 'duplicate_charge:42:43',
    type: 'duplicate_charge' as const,
    severity: 'error' as const,
    billIds: [42, 43],
    counterparty: 'Coffee Shop',
    description: ''
};

const spikeAnomaly = {
    ...anomaly,
    key: 'category_spike:2026-08:Transport',
    type: 'category_spike' as const,
    severity: 'info' as const,
    billIds: [],
    amountCents: 88_000,
    occurredOn: '2026-08',
    category: 'Transport',
    description: ''
};

const recurringSuggestion = {
    id: 7,
    status: 'pending',
    name: 'Monthly Coffee',
    counterparty: 'Coffee Shop',
    description: 'Subscription',
    amountCents: 2_500,
    confidenceScore: 0.876,
    suggestedNextDate: '2026-09-01'
};

const controller = {
    months: actualVue.ref(6),
    loading: actualVue.ref(false),
    detecting: actualVue.ref(false),
    mutatingSuggestionId: actualVue.ref(null as number | null),
    error: actualVue.ref(null as string | null),
    detectResult: actualVue.ref(null),
    anomalyData: actualVue.ref({
        items: [anomaly], totalCount: 1, analyzedBills: 10, analyzedMonths: 6,
        startDate: '2026-03-01', endDate: '2026-08-12'
    }),
    dismissedKeys: actualVue.ref([] as string[]),
    visibleAnomalies: actualVue.computed(() => {
        const dismissed = new Set(controller.dismissedKeys.value);
        return controller.anomalyData.value.items.filter((item: any) => !dismissed.has(item.key));
    }),
    dismissedAnomalyCount: actualVue.computed(() => Math.max(
        0,
        controller.anomalyData.value.items.length - controller.visibleAnomalies.value.length
    )),
    dismissAnomaly,
    restoreDismissedAnomalies,
    recurringSuggestions: actualVue.ref([] as any[]),
    recurringHistory: actualVue.ref([] as any[]),
    importActions: actualVue.ref([] as any[]),
    writeRecoveryItems: actualVue.ref([] as any[]),
    reviewingWriteKey: actualVue.ref(null as string | null),
    anomalyError: actualVue.ref(null), pendingError: actualVue.ref(null), importError: actualVue.ref(null), writeRecoveryError: actualVue.ref(null),
    sourcesLoaded: actualVue.ref(true), hasSourceErrors: actualVue.ref(false),
    pendingTotal: actualVue.ref(100),
    pendingHasMore: actualVue.ref(true),
    pendingLoading: actualVue.ref(false),
    historyLoaded: actualVue.ref(false),
    historyLoading: actualVue.ref(false),
    historyError: actualVue.ref(null as string | null),
    historyTotal: actualVue.ref(null as number | null),
    historyHasMore: actualVue.ref(true),
    loadMorePending: jest.fn(),
    loadHistory: jest.fn(),
    summary: actualVue.computed(() => {
        const anomalyCount = controller.visibleAnomalies.value.length;
        const recurringCount = controller.recurringSuggestions.value.length;
        const importCount = controller.importActions.value.length;
        const writeRecoveryCount = controller.writeRecoveryItems.value.length;
        return {
            total: writeRecoveryCount + importCount + anomalyCount + recurringCount,
            importCount,
            writeRecoveryCount,
            anomalyCount,
            recurringCount,
            hasWork: writeRecoveryCount + importCount + anomalyCount + recurringCount > 0
        };
    }),
    load,
    detectRecurring,
    acceptRecurring,
    rejectRecurring,
    confirmWriteRecovery
};

jest.mock('vue-router', () => ({
    useRoute: () => mockRoute,
    useRouter: () => ({ push, replace })
}));
jest.mock('@/views/desktop/transactions/import/ImportDialog.vue', () => ({ __esModule: true, default: { name: 'ImportDialog', render: () => null } }));
jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({
        tt: (key: string) => `tt:${key}`,
        formatAmountToLocalizedNumerals: (value: number) => {
            if (!Number.isSafeInteger(value)) throw new Error('expected integer minor units');
            return `amount:${(value / 100).toFixed(2)}`;
        }
    })
}));
jest.mock('@/views/base/action-center/useActionCenter.ts', () => ({
    useActionCenter: () => controller
}));
jest.mock('@/stores/user.ts', () => ({ useUserStore: () => mockUser }));
jest.mock('@/lib/services.ts', () => ({
    __esModule: true, default: { getScheduleOccurrences: mockOccurrences }
}));
import { useActionCenterBadgeStore } from '@/stores/actionCenterBadge.ts';

const DesktopPage = jest.requireActual<{ default: any }>('@/views/desktop/insights/InsightsPage.vue').default;
const MobilePage = jest.requireActual<{ default: any }>('@/views/mobile/action-center/ActionCenterPage.vue').default;

beforeEach(() => {
    setActivePinia(createPinia());
    mockUser.currentUserBasicInfo = { username: 'alice' };
    mockOccurrences.mockResolvedValue({ data: { success: true, result: [] } });
    consoleWarnSpy = jest.spyOn(console, 'warn').mockImplementation(() => undefined);
    jest.clearAllMocks();
    controller.months.value = 6;
    controller.loading.value = false;
    controller.detecting.value = false;
    controller.mutatingSuggestionId.value = null;
    controller.error.value = null;
    controller.detectResult.value = null;
    controller.anomalyData.value = {
        items: [anomaly], totalCount: 1, analyzedBills: 10, analyzedMonths: 6,
        startDate: '2026-03-01', endDate: '2026-08-12'
    };
    controller.dismissedKeys.value = [];
    controller.recurringSuggestions.value = [];
    controller.recurringHistory.value = [];
    controller.importActions.value = [];
    controller.writeRecoveryItems.value = [];
    controller.reviewingWriteKey.value = null;
    controller.anomalyError.value = null;
    controller.pendingError.value = null;
    controller.importError.value = null;
    controller.writeRecoveryError.value = null;
    controller.hasSourceErrors.value = false;
    controller.pendingTotal.value = 100;
    controller.pendingHasMore.value = true;
    controller.pendingLoading.value = false;
    controller.historyLoaded.value = false;
    controller.historyLoading.value = false;
    controller.historyError.value = null;
    controller.historyTotal.value = null;
    controller.historyHasMore.value = true;
    mockRoute.query = {};
    load.mockResolvedValue(true);
    detectRecurring.mockResolvedValue(true);
    acceptRecurring.mockResolvedValue(true);
    rejectRecurring.mockResolvedValue(true);
    confirmWriteRecovery.mockResolvedValue(true);
});

afterEach(() => {
    consoleWarnSpy.mockRestore();
});

function renderAndCollectHandlers(component: any, bindings: any, props: Record<string, unknown> = {}): {
    vnode: any;
    handlers: Array<(value?: unknown) => unknown>;
} {
    const handlers: Array<(value?: unknown) => unknown> = [];
    const seen = new Set<any>();
    const visit = (node: any): void => {
        if (node == null) return;
        if (Array.isArray(node)) {
            node.forEach(visit);
            return;
        }
        if (typeof node !== 'object' || seen.has(node)) return;
        seen.add(node);
        for (const [name, value] of Object.entries(node.props ?? {})) {
            if (!name.startsWith('on')) continue;
            for (const candidate of Array.isArray(value) ? value : [value]) {
                if (typeof candidate === 'function') handlers.push(candidate as (value?: unknown) => unknown);
            }
        }
        if (Array.isArray(node.children)) {
            node.children.forEach(visit);
        } else if (node.children && typeof node.children === 'object') {
            for (const slot of Object.values(node.children)) {
                if (typeof slot === 'function') visit((slot as (scope?: unknown) => unknown)({}));
            }
        }
    };
    const exposed = actualVue.proxyRefs(bindings);
    const vnode = component.render({}, [], props, exposed, {}, {});
    visit(vnode);
    return { vnode, handlers };
}

async function renderDesktopWithExpandedSlots() {
    const { createSSRApp, defineComponent, h } = actualVue;
    const { renderToString } = jest.requireActual('vue/server-renderer') as any;
    const handlers: Array<(value?: unknown) => unknown> = [];
    const Stub = defineComponent({
        inheritAttrs: false,
        setup: (_props: unknown, { attrs, slots }: any) => () => {
            for (const [name, value] of Object.entries(attrs)) {
                if (!name.startsWith('on')) continue;
                for (const candidate of Array.isArray(value) ? value : [value]) {
                    if (typeof candidate === 'function') handlers.push(candidate as (value?: unknown) => unknown);
                }
            }
            return h('div', attrs, Object.values(slots).flatMap((slot: any) => slot?.({}) ?? []));
        }
    });
    const app = createSSRApp(DesktopPage);
    for (const name of [
        'v-row', 'v-col', 'v-card', 'v-card-title', 'v-card-text', 'v-card-actions', 'v-icon', 'v-chip', 'v-spacer',
        'v-select', 'v-btn', 'v-progress-linear', 'v-progress-circular', 'v-tooltip', 'v-alert', 'v-list', 'v-divider',
        'v-list-item', 'v-avatar', 'v-list-item-title', 'v-list-item-subtitle',
        'v-tabs', 'v-tab', 'v-tabs-window', 'v-tabs-window-item', 'v-empty-state'
    ]) app.component(name, Stub);
    app.config.warnHandler = () => undefined;
    const html: string = await renderToString(app);
    return { html, handlers };
}

describe('action center desktop and mobile pages', () => {
    test('desktop distinguishes pending and history empty states from loading and populated suggestions', async () => {
        const render = async () => (await renderDesktopWithExpandedSlots()).html;
        controller.loading.value = true;
        expect(await render()).not.toContain('No pending recurring suggestions');
        controller.loading.value = false;
        expect(await render()).toContain('No pending recurring suggestions');
        controller.recurringSuggestions.value = [{ ...recurringSuggestion, name: '', counterparty: '' }];
        const pending = await render();
        expect(pending).toContain('Subscription');
        expect(pending).not.toContain('No pending recurring suggestions');

        mockRoute.query = { recurring: 'history' };
        controller.historyLoaded.value = true;
        expect(await render()).toContain('No recurring suggestion history');
        controller.recurringHistory.value = [
            { ...recurringSuggestion, status: 'accepted' },
            { ...recurringSuggestion, id: 8, status: 'rejected' }
        ];
        const history = await render();
        expect(history).toContain('tt:Accepted');
        expect(history).toContain('tt:Rejected');
        expect(history).not.toContain('No recurring suggestion history');
    });

    test('import work opens the canonical source UI and refreshes source state after closing', async () => {
        const action = { key: 'import:a/b', sessionId: 'a/b', version: 1, previewCount: 3, createdAt: 'today' };
        controller.importActions.value = [action];
        const desktop = DesktopPage.setup({}, { attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined });
        const mobile = MobilePage.setup({ f7router: { navigate } }, { attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined });
        await desktop.reviewImport(action);
        expect(load).not.toHaveBeenCalled();
        const open = jest.fn<(...args: any[]) => Promise<void>>().mockResolvedValue(undefined);
        desktop.importDialog.value = { open };
        desktop.openingImport.value = true;
        await desktop.reviewImport(action);
        expect(open).not.toHaveBeenCalled();
        desktop.openingImport.value = false;
        await desktop.reviewImport(action);
        expect(open).toHaveBeenCalledWith('a/b');
        expect(load).toHaveBeenCalled();
        open.mockRejectedValueOnce(new Error('source deleted'));
        await desktop.reviewImport(action);
        expect(controller.error.value).toBe('source deleted');
        mobile.reviewImport(action);
        expect(navigate).toHaveBeenCalledWith('/transaction/import/preview?sessionId=a%2Fb');
        const desktopRender = renderAndCollectHandlers(DesktopPage, desktop);
        const mobileRender = renderAndCollectHandlers(MobilePage, mobile, { f7router: { navigate } });
        expect(desktopRender.vnode).toBeTruthy();
        expect(mobileRender.vnode).toBeTruthy();
        await Promise.allSettled([...desktopRender.handlers, ...mobileRender.handlers].map(async handler => handler()));
    });
    test('both clients expose bounded page actions and distinguish unknown history from empty history', async () => {
        mockRoute.query = { recurring: 'history' };
        controller.historyError.value = 'history unavailable';
        const desktop = DesktopPage.setup({}, { attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined });
        const mobile = MobilePage.setup({ f7router: { navigate } }, { attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined });
        mobile.recurringView.value = 'history';
        for (const [component, bindings] of [[DesktopPage, desktop], [MobilePage, mobile]]) {
            expect(bindings.historyTotal.value).toBeNull();
            const rendered = renderAndCollectHandlers(component, bindings, { f7router: { navigate } });
            await Promise.allSettled(rendered.handlers.map(handler => Promise.resolve(handler())));
            bindings.recurringView.value = 'history';
            controller.historyLoaded.value = true;
            controller.historyTotal.value = 0;
            controller.historyError.value = null;
            controller.historyHasMore.value = false;
            expect(renderAndCollectHandlers(component, bindings, { f7router: { navigate } }).vnode).toBeTruthy();
            controller.historyLoaded.value = false;
            controller.historyTotal.value = null;
            controller.historyError.value = 'history unavailable';
        }
        expect(controller.loadHistory).toHaveBeenCalled();
        controller.historyError.value = null;
    });
    test('desktop formats cents and navigates to the supported transaction-list query', () => {
        const bindings = DesktopPage.setup({}, {
            attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined
        });

        expect(bindings.formatAmount(12_345)).toBe('amount:123.45');
        expect(bindings.anomalyContext(anomaly)).toBe('Coffee');
        bindings.reviewAnomaly(anomaly);
        expect(push).toHaveBeenCalledWith({
            path: '/transaction/list',
            query: { keyword: 'Coffee' }
        });
    });

    test('desktop opens legacy recurring discovery links on the history view', () => {
        mockRoute.query = { recurring: 'history' };
        controller.recurringHistory.value = [{ ...recurringSuggestion, status: 'accepted' }];

        const bindings = DesktopPage.setup({}, {
            attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined
        });

        expect(bindings.recurringView.value).toBe('history');
        expect(bindings.recurringHistory.value).toEqual([
            expect.objectContaining({ id: recurringSuggestion.id, status: 'accepted' })
        ]);
    });

    test('desktop recurring tabs keep the canonical query in sync without losing other filters', async () => {
        mockRoute.query = { source: 'direct' };
        const bindings = DesktopPage.setup({}, {
            attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined
        });

        bindings.recurringView.value = 'history';
        await actualVue.nextTick();
        expect(replace).toHaveBeenLastCalledWith({
            query: { source: 'direct', recurring: 'history' }
        });

        mockRoute.query = { source: 'legacy', recurring: 'history' };
        await actualVue.nextTick();
        bindings.recurringView.value = 'pending';
        await actualVue.nextTick();
        expect(replace).toHaveBeenLastCalledWith({ query: { source: 'legacy' } });
    });

    test('mobile exposes pending and terminal recurring views', () => {
        controller.recurringSuggestions.value = [recurringSuggestion];
        controller.recurringHistory.value = [
            { ...recurringSuggestion, id: 8, status: 'accepted' },
            { ...recurringSuggestion, id: 9, status: 'rejected' }
        ];
        const bindings = MobilePage.setup({ f7router: { navigate } }, {
            attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined
        });

        expect(bindings.recurringView.value).toBe('pending');
        bindings.recurringView.value = 'history';
        expect(bindings.recurringStatusLabel(controller.recurringHistory.value[0])).toBe('tt:Accepted');
        expect(bindings.recurringStatusLabel(controller.recurringHistory.value[1])).toBe('tt:Rejected');
        expect(bindings.recurringStatusLabel({ ...recurringSuggestion, status: 'archived' })).toBe('');
        expect(renderAndCollectHandlers(
            MobilePage,
            bindings,
            { f7router: { navigate } }
        ).vnode).toBeTruthy();
    });

    test('mobile overview never reports a zero count before load or on a partial source failure', async () => {
        const { createSSRApp, defineComponent, h } = actualVue;
        const { renderToString } = jest.requireActual('vue/server-renderer') as any;
        const Stub = defineComponent({
            inheritAttrs: false,
            setup: (_props: unknown, { attrs, slots }: any) => () => h('div', attrs, slots.default?.())
        });
        async function renderMobile() {
            const app = createSSRApp(MobilePage, { f7router: { navigate } });
            for (const name of ['f7-page', 'f7-navbar', 'f7-nav-left', 'f7-nav-title', 'f7-block', 'f7-button', 'f7-preloader', 'f7-list', 'f7-list-item', 'f7-block-title', 'f7-icon', 'f7-segmented', 'list-item-selection-popup']) app.component(name, Stub);
            app.config.warnHandler = () => undefined;
            return renderToString(app);
        }
        controller.anomalyData.value.items = [];
        controller.sourcesLoaded.value = false;
        try {
            const initial = await renderMobile();
            expect(initial).toContain('tt:Loading');
            expect(initial).not.toContain('tt:No pending analysis or import actions');
            controller.sourcesLoaded.value = true;
            controller.hasSourceErrors.value = true;
            controller.anomalyError.value = 'anomaly source unavailable';
            const partial = await renderMobile();
            expect(partial).toContain('anomaly source unavailable');
            expect(partial).toMatch(/data-testid="action-center[.]pending-count"[^>]*>—</);
            expect(partial).not.toContain('tt:No pending analysis or import actions');
            controller.hasSourceErrors.value = false;
            controller.anomalyError.value = null;
            const empty = await renderMobile();
            expect(empty).toContain('tt:No pending analysis or import actions');
            expect(empty).toMatch(/data-testid="action-center[.]pending-count"[^>]*>0</);
        } finally {
            controller.sourcesLoaded.value = true;
        }
    });

    test('mobile refresh completes the pull-to-refresh callback and uses its own route syntax', async () => {
        const bindings = MobilePage.setup({ f7router: { navigate } }, {
            attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined
        });
        const done = jest.fn();

        await bindings.refresh(done);
        expect(load).toHaveBeenCalledTimes(1);
        expect(done).toHaveBeenCalledTimes(1);
        expect(bindings.anomalyDetails(anomaly)).toBe('2026-08-12 · amount:123.45');

        bindings.reviewAnomaly(anomaly);
        expect(navigate).toHaveBeenCalledWith('/transaction/list?keyword=Coffee');
    });

    test('formats every anomaly, severity, and recurring-detail branch', () => {
        const desktop = DesktopPage.setup({}, {
            attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined
        });
        const mobile = MobilePage.setup({ f7router: { navigate } }, {
            attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined
        });

        expect(['error', 'warning', 'info'].map(desktop.severityColor)).toEqual(['error', 'warning', 'info']);
        expect([
            desktop.anomalyIcon(anomaly.type),
            desktop.anomalyIcon(duplicateAnomaly.type),
            desktop.anomalyIcon(spikeAnomaly.type)
        ]).toEqual(expect.arrayContaining([expect.any(String), expect.any(String), expect.any(String)]));
        expect([
            desktop.anomalyTitle(anomaly.type),
            desktop.anomalyTitle(duplicateAnomaly.type),
            desktop.anomalyTitle(spikeAnomaly.type)
        ]).toEqual(['Large Transaction', 'Possible Duplicate', 'Category Spike']);
        expect(desktop.anomalyContext(duplicateAnomaly)).toBe('Coffee Shop');
        expect(desktop.anomalyContext({ ...anomaly, description: '', category: 'Dining' })).toBe('Dining');
        expect(desktop.anomalyContext({ ...anomaly, description: '', category: '' })).toBe('tt:Transaction');
        expect(desktop.formatPercent(0.876)).toBe('88%');
        expect(desktop.monthOptions.value.map((item: any) => item.value)).toEqual([3, 6, 12]);

        expect([
            mobile.anomalyIcon(anomaly.type),
            mobile.anomalyIcon(duplicateAnomaly.type),
            mobile.anomalyIcon(spikeAnomaly.type)
        ]).toEqual(['exclamationmark_circle', 'doc_on_doc', 'chart_bar_alt_fill']);
        expect([
            mobile.anomalyTitle(anomaly.type),
            mobile.anomalyTitle(duplicateAnomaly.type),
            mobile.anomalyTitle(spikeAnomaly.type)
        ]).toEqual(['Large Transaction', 'Possible Duplicate', 'Category Spike']);
        expect(mobile.anomalyContext({ ...anomaly, description: '', category: '' })).toBe('tt:Transaction');
        expect(mobile.anomalyDetails({ ...anomaly, occurredOn: '', amountCents: 0 })).toBe('');
        expect(mobile.recurringDetails(recurringSuggestion)).toBe(
            'amount:25.00 · tt:Confidence 88% · tt:Next Date: 2026-09-01'
        );
        expect(mobile.recurringDetails({ ...recurringSuggestion, suggestedNextDate: '' })).toBe(
            'amount:25.00 · tt:Confidence 88%'
        );
    });

    test('renders populated, empty, busy, error, and detection states and wires page actions', async () => {
        controller.anomalyData.value = {
            items: [anomaly, duplicateAnomaly, spikeAnomaly],
            totalCount: 3,
            analyzedBills: 10,
            analyzedMonths: 6,
            startDate: '2026-03-01',
            endDate: '2026-08-12'
        };
        controller.recurringSuggestions.value = [recurringSuggestion];
        controller.error.value = 'Failed to load action center';
        controller.detectResult.value = { detected: 2, created: 1, updated: 1, skipped: 0 };
        controller.mutatingSuggestionId.value = recurringSuggestion.id;

        const desktopBindings = DesktopPage.setup({}, {
            attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined
        });
        const mobileBindings = MobilePage.setup({ f7router: { navigate } }, {
            attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined
        });
        const populatedDesktop = renderAndCollectHandlers(DesktopPage, desktopBindings);
        const populatedMobile = renderAndCollectHandlers(
            MobilePage,
            mobileBindings,
            { f7router: { navigate } }
        );
        expect(populatedDesktop.vnode).toBeTruthy();
        expect(populatedMobile.vnode).toBeTruthy();
        expect(populatedDesktop.handlers.length).toBeGreaterThanOrEqual(3);
        expect(populatedMobile.handlers.length).toBeGreaterThan(4);

        const { handlers: expandedDesktopHandlers } = await renderDesktopWithExpandedSlots();
        expect(expandedDesktopHandlers.length).toBeGreaterThan(4);

        await Promise.allSettled([
            ...populatedDesktop.handlers.map(handler => Promise.resolve(handler())),
            ...populatedMobile.handlers.map(handler => Promise.resolve(handler())),
            ...expandedDesktopHandlers.map(handler => Promise.resolve(handler()))
        ]);
        expect(load).toHaveBeenCalled();
        expect(detectRecurring).toHaveBeenCalled();
        expect(acceptRecurring).toHaveBeenCalledWith(recurringSuggestion.id);
        expect(rejectRecurring).toHaveBeenCalledWith(recurringSuggestion.id);

        controller.anomalyData.value = {
            items: [], totalCount: 0, analyzedBills: 0, analyzedMonths: 6,
            startDate: '', endDate: ''
        };
        controller.recurringSuggestions.value = [];
        controller.error.value = null;
        controller.detectResult.value = null;
        controller.mutatingSuggestionId.value = null;
        expect(renderAndCollectHandlers(DesktopPage, desktopBindings).vnode).toBeTruthy();
        expect(renderAndCollectHandlers(MobilePage, mobileBindings, { f7router: { navigate } }).vnode).toBeTruthy();

        controller.loading.value = true;
        controller.detecting.value = true;
        expect(renderAndCollectHandlers(DesktopPage, desktopBindings).vnode).toBeTruthy();
        expect(renderAndCollectHandlers(MobilePage, mobileBindings, { f7router: { navigate } }).vnode).toBeTruthy();

        controller.months.value = 12;
        await actualVue.nextTick();
        expect(load).toHaveBeenCalled();
    });

    test('partial panel counts only trigger a scoped pending refresh, including after switching users', async () => {
        const page = DesktopPage.setup({}, { attrs: {}, slots: {}, emit: jest.fn(), expose: jest.fn() });
        const badge = useActionCenterBadgeStore();
        const pending = (id: number) => ({ id, status: 'pending' });
        const ok = (result: unknown[]) => ({ data: { success: true, result } });
        mockOccurrences.mockResolvedValueOnce(ok(Array.from({ length: 50 }, (_, id) => pending(id))))
            .mockResolvedValueOnce(ok([pending(50)]));
        await page.onOccurrencePendingCount(0);
        expect(mockOccurrences.mock.calls).toEqual([['pending', 0], ['pending', 50]]);
        expect(badge.pendingOccurrenceCount).toBe(51);
        expect(page.totalPendingCount.value).toBe(controller.summary.value.total + 51);

        mockUser.currentUserBasicInfo = { username: 'bob' };
        badge.$reset();
        mockOccurrences.mockResolvedValueOnce(ok([pending(99)]));
        await page.onOccurrencePendingCount(42);
        expect(badge.pendingOccurrenceCount).toBe(1);
        expect(page.pendingOccurrenceCount.value).toBe(1);
    });

    test('desktop integrates occurrence pending count, refreshAll, handleAcceptRecurring, and focus/error branches', async () => {
        const refreshOccurrences = jest.fn<() => Promise<void>>().mockResolvedValue(undefined);
        const desktopBindings = DesktopPage.setup({}, {
            attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined
        });

        expect(desktopBindings.pendingOccurrenceCount.value).toBeNull();
        expect(desktopBindings.totalPendingCount.value).toBe(controller.summary.value.total);

        mockOccurrences.mockResolvedValueOnce({ data: { success: true, result: Array.from({ length: 4 }, (_, id) => ({ id, status: 'pending' })) } });
        await desktopBindings.onOccurrencePendingCount(4);
        expect(desktopBindings.pendingOccurrenceCount.value).toBe(4);
        expect(desktopBindings.totalPendingCount.value).toBe(controller.summary.value.total + 4);
        expect(mockOccurrences).toHaveBeenCalledWith('pending', 0);

        load.mockClear();
        await desktopBindings.refreshAll();
        expect(load).toHaveBeenCalledTimes(1);
        desktopBindings.occurrencePanel.value = { refresh: refreshOccurrences };
        await desktopBindings.refreshAll();
        expect(load).toHaveBeenCalledTimes(2);
        expect(refreshOccurrences).toHaveBeenCalledTimes(1);

        let resolveLoad!: (value: boolean) => void;
        let resolveOccurrences!: () => void;
        load.mockImplementationOnce(() => new Promise<boolean>(resolve => { resolveLoad = resolve; }));
        refreshOccurrences.mockImplementationOnce(() => new Promise<void>(resolve => { resolveOccurrences = resolve; }));
        const parallelRefresh = desktopBindings.refreshAll();
        expect(load).toHaveBeenCalledTimes(3);
        expect(refreshOccurrences).toHaveBeenCalledTimes(2);
        resolveLoad(true);
        resolveOccurrences();
        await parallelRefresh;

        acceptRecurring.mockResolvedValueOnce(false);
        await desktopBindings.handleAcceptRecurring(7);
        expect(acceptRecurring).toHaveBeenCalledWith(7);
        expect(refreshOccurrences).toHaveBeenCalledTimes(2);

        acceptRecurring.mockResolvedValueOnce(true);
        await desktopBindings.handleAcceptRecurring(7);
        expect(refreshOccurrences).toHaveBeenCalledTimes(3);

        controller.anomalyData.value = {
            items: [{ ...anomaly, severity: 'error', message: '3x monthly average', amountCents: 0, occurredOn: '' }],
            totalCount: 1,
            analyzedBills: 5,
            analyzedMonths: 6,
            startDate: '2026-03-01',
            endDate: '2026-08-12'
        };
        expect(renderAndCollectHandlers(DesktopPage, desktopBindings).vnode).toBeTruthy();

        controller.anomalyData.value = {
            items: [], totalCount: 0, analyzedBills: 0, analyzedMonths: 6, startDate: '', endDate: ''
        };
        controller.importActions.value = [
            { key: 'import:1', sessionId: 's1', version: 1, previewCount: 2, createdAt: '2026-10-01 10:00:00' },
            { key: 'import:2', sessionId: 's2', version: 1, previewCount: 5, createdAt: '2026-10-02 11:00:00' }
        ];
        controller.importError.value = 'import source unavailable';
        const openImport = jest.fn<(...args: any[]) => Promise<void>>().mockResolvedValue(undefined);
        desktopBindings.importDialog.value = { open: openImport };
        const importRendered = renderAndCollectHandlers(DesktopPage, desktopBindings);
        for (const handler of importRendered.handlers) {
            await Promise.resolve(handler()).catch(() => undefined);
        }
        const { handlers: importExpanded } = await renderDesktopWithExpandedSlots();
        await Promise.allSettled(importExpanded.map(handler => Promise.resolve(handler())));
        expect(openImport).toHaveBeenCalledWith('s1');

        controller.importActions.value = [];
        controller.importError.value = null;
        controller.recurringSuggestions.value = [
            { ...recurringSuggestion, name: '', counterparty: 'Gym Club', description: 'Membership', suggestedNextDate: '' },
            { ...recurringSuggestion, id: 8, name: 'Cloud Drive', counterparty: '', description: 'Storage' }
        ];
        const recurringRendered = renderAndCollectHandlers(DesktopPage, desktopBindings);
        await Promise.allSettled(recurringRendered.handlers.map(handler => Promise.resolve(handler())));
        expect(acceptRecurring).toHaveBeenCalledWith(7);
        expect(rejectRecurring).toHaveBeenCalledWith(7);

        desktopBindings.recurringView.value = 'history';
        controller.historyLoaded.value = true;
        controller.historyTotal.value = 2;
        controller.recurringHistory.value = [
            { ...recurringSuggestion, id: 10, status: 'accepted', name: '', counterparty: 'Landlord', suggestedNextDate: '2026-11-01' },
            { ...recurringSuggestion, id: 11, status: 'rejected', name: 'Music', counterparty: '', description: 'Streaming', suggestedNextDate: '' }
        ];
        expect(renderAndCollectHandlers(DesktopPage, desktopBindings).vnode).toBeTruthy();

        controller.recurringSuggestions.value = [];
        controller.recurringHistory.value = [];
        desktopBindings.recurringView.value = 'pending';
        controller.hasSourceErrors.value = true;
        controller.anomalyError.value = 'anomaly source unavailable';
        controller.pendingError.value = 'pending unavailable';
        controller.importError.value = 'import unavailable';
        controller.sourcesLoaded.value = false;
        desktopBindings.onOccurrencePendingCount(0);
        const errorRendered = renderAndCollectHandlers(DesktopPage, desktopBindings);
        await Promise.allSettled(errorRendered.handlers.map(handler => Promise.resolve(handler())));
        expect(renderAndCollectHandlers(DesktopPage, desktopBindings).vnode).toBeTruthy();

        controller.sourcesLoaded.value = true;
        controller.hasSourceErrors.value = false;
        controller.anomalyError.value = null;
        controller.pendingError.value = null;
        controller.importError.value = null;
        controller.loading.value = false;
        const emptyRendered = renderAndCollectHandlers(DesktopPage, desktopBindings);
        await Promise.allSettled(emptyRendered.handlers.map(handler => Promise.resolve(handler())));
        expect(detectRecurring).toHaveBeenCalled();

        const { createSSRApp, defineComponent, h } = actualVue;
        const { renderToString } = jest.requireActual('vue/server-renderer') as any;
        const Stub = defineComponent({
            inheritAttrs: false,
            setup: (_props: unknown, { attrs, slots }: any) => () => h(
                'div',
                attrs,
                Object.values(slots).flatMap((slot: any) => slot?.({}) ?? [])
            )
        });
        const app = createSSRApp(DesktopPage);
        for (const name of [
            'v-row', 'v-col', 'v-card', 'v-card-title', 'v-card-text', 'v-icon', 'v-chip', 'v-spacer',
            'v-select', 'v-btn', 'v-progress-linear', 'v-progress-circular', 'v-tooltip', 'v-list', 'v-divider',
            'v-list-item', 'v-list-item-title', 'v-list-item-subtitle', 'v-tabs', 'v-tab', 'v-empty-state'
        ]) app.component(name, Stub);
        app.config.warnHandler = () => undefined;
        const html = await renderToString(app);
        expect(html).toContain('match-height finance-workspace action-center');
        expect(html).toContain('finance-summary-row');
        expect(html).toContain('action-center-focus-bar');
        expect(html).not.toContain('ba-canvas-page');
        expect(html).not.toContain('ba-page-hero');
        expect(html).not.toContain('ba-surface-card');
        expect(html).not.toContain('ba-icon-badge');
        expect(html).toContain('data-compact="true"');
        expect(html).toContain('data-show-schedule-link="true"');
        expect(html).not.toContain('tt:Manage Scheduled Plans');
    });

    test('renders desktop and mobile write-recovery cards, focus priority, navigation, and review actions', async () => {
        const completedItem = {
            key: 'receipt-completed-0001',
            owner: 'user:alice',
            method: 'POST',
            path: '/api/bills',
            createdAt: 100,
            state: 'completed' as const,
            statusCode: 200,
            source: 'local' as const,
            errorMessage: null
        };
        const unverifiedItem = {
            key: 'receipt-unverified-002',
            owner: 'user:alice',
            method: 'PATCH',
            path: '/api/budgets/9',
            createdAt: 200,
            state: 'unverified' as const,
            statusCode: null,
            source: 'local' as const,
            errorMessage: 'offline'
        };
        controller.writeRecoveryItems.value = [completedItem, unverifiedItem];
        controller.writeRecoveryError.value = 'receipt server busy';
        const desktop = DesktopPage.setup({}, { attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined });
        const mobile = MobilePage.setup({ f7router: { navigate } }, { attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined });

        desktop.inspectWriteRecovery(completedItem);
        expect(push).toHaveBeenCalledWith({ path: '/transaction/list' });
        mobile.inspectWriteRecovery(unverifiedItem);
        expect(navigate).toHaveBeenCalledWith('/budgets');
        expect(desktop.formatWriteState(completedItem)).toBe('tt:Write receipt completed');
        expect(mobile.formatWriteState(unverifiedItem)).toBe('tt:Write receipt unverified');

        const { html, handlers } = await renderDesktopWithExpandedSlots();
        expect(html).toContain('data-testid="action-center.write-recovery"');
        expect(html).toContain('POST /api/bills');
        expect(html).toContain('tt:Mark Reviewed');
        await Promise.allSettled(handlers.map(handler => Promise.resolve(handler())));
        expect(confirmWriteRecovery).toHaveBeenCalledWith('receipt-completed-0001');

        const mobileRendered = renderAndCollectHandlers(MobilePage, mobile, { f7router: { navigate } });
        expect(mobileRendered.vnode).toBeTruthy();
        await Promise.allSettled(mobileRendered.handlers.map(handler => Promise.resolve(handler())));
        expect(confirmWriteRecovery).toHaveBeenCalledWith('receipt-completed-0001');
    });

    test('desktop and mobile render anomaly dismiss and restore-dismissed actions from visibleAnomalies', async () => {
        controller.anomalyData.value = {
            items: [anomaly, duplicateAnomaly],
            totalCount: 2,
            analyzedBills: 10,
            analyzedMonths: 6,
            startDate: '2026-03-01',
            endDate: '2026-08-12'
        };
        controller.dismissedKeys.value = [anomaly.key];

        const desktop = DesktopPage.setup({}, { attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined });
        expect(desktop.prioritizedAnomalies.value.map((item: { key: string }) => item.key)).toEqual([duplicateAnomaly.key]);

        const { html: desktopHtml, handlers: desktopHandlers } = await renderDesktopWithExpandedSlots();
        expect(desktopHtml).toContain('data-testid="action-center.anomalies.dismiss"');
        expect(desktopHtml).toContain('data-testid="action-center.anomalies.restore-dismissed"');
        expect(desktopHtml).toContain('tt:Dismiss');
        expect(desktopHtml).toContain('tt:Restore dismissed ({count})');
        await Promise.allSettled(desktopHandlers.map(handler => Promise.resolve(handler())));
        expect(dismissAnomaly).toHaveBeenCalledWith(duplicateAnomaly.key);
        expect(restoreDismissedAnomalies).toHaveBeenCalled();

        dismissAnomaly.mockClear();
        restoreDismissedAnomalies.mockClear();

        const { createSSRApp, defineComponent, h } = actualVue;
        const { renderToString } = jest.requireActual('vue/server-renderer') as any;
        const mobileHandlers: Array<(...args: any[]) => unknown> = [];
        const Stub = defineComponent({
            inheritAttrs: false,
            setup: (_props: unknown, { attrs, slots }: any) => () => {
                if (typeof attrs.onClick === 'function') mobileHandlers.push(attrs.onClick);
                return h('div', attrs, Object.values(slots).flatMap((slot: any) => slot?.({}) ?? []));
            }
        });
        const app = createSSRApp(MobilePage, { f7router: { navigate } });
        for (const name of [
            'f7-page', 'f7-navbar', 'f7-nav-left', 'f7-nav-title', 'f7-block', 'f7-button',
            'f7-preloader', 'f7-list', 'f7-list-item', 'f7-block-title', 'f7-icon',
            'f7-segmented', 'list-item-selection-popup'
        ]) app.component(name, Stub);
        app.config.warnHandler = () => undefined;
        const mobileHtml = await renderToString(app);
        expect(mobileHtml).toContain('data-testid="action-center.anomalies.dismiss"');
        expect(mobileHtml).toContain('data-testid="action-center.anomalies.restore-dismissed"');
        expect(mobileHtml).toContain('tt:Dismiss');
        expect(mobileHtml).toContain('tt:Restore dismissed ({count})');
        await Promise.allSettled(mobileHandlers.map(handler => Promise.resolve(handler())));
        expect(dismissAnomaly).toHaveBeenCalledWith(duplicateAnomaly.key);
        expect(restoreDismissedAnomalies).toHaveBeenCalled();
    });
});
