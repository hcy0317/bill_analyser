import { describe, expect, jest, test } from '@jest/globals';
import BudgetHistoryPanel from '@/views/desktop/budgets/components/BudgetHistoryPanel.vue';
import BudgetHistoryLegend from '@/views/desktop/budgets/components/BudgetHistoryLegend.vue';
import BudgetHistoryPeriodGroups from '@/views/desktop/budgets/components/BudgetHistoryPeriodGroups.vue';
import BudgetForecastPanel from '@/views/desktop/budgets/components/BudgetForecastPanel.vue';
import type { HistoricalBudgetCategoryRow, HistoricalBudgetPeriodGroup } from '@/views/desktop/budgets/historyGrouping.ts';
import type { HistoricalLegendGroup, HistoricalPolarChartModel } from '@/views/desktop/budgets/historyPolarChart.ts';
import type { BudgetForecastItem, BudgetForecastResponse } from '@/models/budget.ts';
import { mountWithHostRenderer, type HostNode } from '../../../../helpers/hostRenderer';

jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({
        tt: (key: string, params?: Record<string, unknown>) => params ? `${key}:${JSON.stringify(params)}` : key
    })
}));

const { createRenderer, defineComponent, h, nextTick } = jest.requireActual('vue') as {
    createRenderer(options: Record<string, unknown>): { createApp(comp: unknown, props?: Record<string, unknown>): any };
    defineComponent(options: Record<string, unknown>): unknown;
    h(component: unknown, props?: Record<string, unknown>, children?: unknown): unknown;
    nextTick(): Promise<void>;
};

const VUETIFY_STUBS = [
    'VRow', 'VCol', 'VCard', 'VCardTitle', 'VCardText', 'VDivider', 'VChip', 'VBtn', 'VIcon',
    'VTooltip', 'VTable', 'VProgressLinear', 'VExpansionPanels', 'VExpansionPanel',
    'VExpansionPanelTitle', 'VExpansionPanelText', 'VSkeletonLoader', 'VEmptyState',
    'VChart', 'ItemIcon'
];

function collectText(node: HostNode): string {
    const own = node.type === '#comment' ? '' : node.text;
    return own + node.children.map(collectText).join('');
}

function findNodes(node: HostNode, predicate: (candidate: HostNode) => boolean, out: HostNode[] = []): HostNode[] {
    if (predicate(node)) {
        out.push(node);
    }
    for (const child of node.children) {
        findNodes(child, predicate, out);
    }
    return out;
}

function hasClass(node: HostNode, className: string): boolean {
    const raw = node.props['class'];
    if (typeof raw === 'string') {
        return raw.split(/\s+/).includes(className);
    }
    return false;
}

function clickNode(node: HostNode): void {
    const handler = node.props['onClick'] as ((ev?: { stopPropagation: () => void }) => void) | undefined;
    if (!handler) {
        throw new Error(`Missing onClick on ${node.type}`);
    }
    handler({ stopPropagation: () => undefined });
}

function mountWithCustomComponents(
    component: unknown,
    props: Record<string, unknown>,
    customComponents: Record<string, unknown>
): { app: any; root: HostNode } {
    const makeNode = (type: string, text = ''): HostNode => ({
        type, text, children: [], parent: null, props: {}, style: {}
    });
    const renderer = createRenderer({
        patchProp(node: HostNode, key: string, _prev: unknown, value: unknown) { node.props[key] = value; },
        insert(child: HostNode, parent: HostNode, anchor: HostNode | null = null) {
            child.parent = parent;
            const idx = anchor ? parent.children.indexOf(anchor) : -1;
            if (idx < 0) parent.children.push(child); else parent.children.splice(idx, 0, child);
        },
        remove(child: HostNode) {
            const idx = child.parent?.children.indexOf(child) ?? -1;
            if (idx >= 0) child.parent?.children.splice(idx, 1);
        },
        createElement: (type: string) => makeNode(type),
        createText: (text: string) => makeNode('#text', text),
        createComment: (text: string) => makeNode('#comment', text),
        setText(node: HostNode, text: string) { node.text = text; },
        setElementText(node: HostNode, text: string) { node.text = text; node.children = []; },
        parentNode: (node: HostNode) => node.parent,
        nextSibling: (node: HostNode) => {
            const siblings = node.parent?.children ?? [];
            return siblings[siblings.indexOf(node) + 1] ?? null;
        },
        querySelector: () => null,
        setScopeId(node: HostNode, id: string) { node.props[id] = ''; },
        cloneNode: (node: HostNode) => ({ ...node, children: [...node.children], props: { ...node.props }, parent: null }),
        insertStaticContent(content: string, parent: HostNode, anchor: HostNode | null) {
            const node = makeNode('#static', content);
            node.parent = parent;
            const idx = anchor ? parent.children.indexOf(anchor) : -1;
            if (idx < 0) parent.children.push(node); else parent.children.splice(idx, 0, node);
            return [node, node];
        }
    });
    const SlotHost = defineComponent({
        name: 'SlotHost',
        inheritAttrs: false,
        setup: (_p: unknown, { attrs, slots }: any) => () => h(
            'stub',
            attrs,
            Object.values(slots).flatMap((slot: any) => {
                try { return slot?.({}) ?? []; } catch { return []; }
            })
        )
    });
    const app = renderer.createApp(component, props);
    app.config.warnHandler = () => undefined;
    for (const name of VUETIFY_STUBS) app.component(name, customComponents[name] ?? SlotHost);
    const root = makeNode('root');
    app.mount(root);
    return { app, root };
}

function createRow(overrides: Partial<HistoricalBudgetCategoryRow> = {}): HistoricalBudgetCategoryRow {
    return {
        key: 'Food',
        primaryCategory: 'Food',
        secondaryCategory: '',
        displayCategory: 'Food',
        isPrimaryRow: true,
        budgetAmountCents: 100_000,
        spentAmountCents: 60_000,
        remainingAmountCents: 40_000,
        executionRate: 60,
        color: '#c67e48',
        primaryColor: '#c67e48',
        primaryIcon: 'food-icon',
        primaryIconColor: 'c67e48',
        secondaryIcon: undefined,
        secondaryIconColor: undefined,
        childRows: [],
        ...overrides
    };
}

function createGroup(overrides: Partial<HistoricalBudgetPeriodGroup> = {}): HistoricalBudgetPeriodGroup {
    return {
        key: '2026-08',
        label: '2026-08',
        startDate: '2026-08-01',
        endDate: '2026-08-31',
        totalBudgetCents: 100_000,
        totalSpentCents: 60_000,
        totalExecutionRate: 60,
        itemCount: 2,
        rows: [createRow()],
        ...overrides
    };
}

function createLegendGroups(): HistoricalLegendGroup[] {
    return [
        {
            primaryKey: 'Food',
            primaryLabel: 'Food',
            color: '#c67e48',
            state: 'all',
            secondaryItems: [
                { key: 'Food::Dining', label: 'Dining', color: '#d4905c', selected: true },
                { key: 'Food::Cafe', label: 'Cafe', color: '#e2a878', selected: false }
            ]
        },
        {
            primaryKey: 'Travel',
            primaryLabel: 'Travel',
            color: '#5470c6',
            state: 'partial',
            secondaryItems: []
        },
        {
            primaryKey: 'Housing',
            primaryLabel: 'Housing',
            color: '#91cc75',
            state: 'none',
            secondaryItems: []
        }
    ];
}

function createChartModel(withBands = true): HistoricalPolarChartModel {
    return {
        categories: withBands ? ['Food'] : [],
        points: [],
        legendGroups: createLegendGroups(),
        primaryBands: withBands ? [{
            key: 'Food',
            label: 'Food',
            startIndex: 0,
            endIndex: 0,
            color: '#c67e48',
            selected: true
        }] : [],
        selectedPoints: []
    } as unknown as HistoricalPolarChartModel;
}

const helpers = {
    formatAmount: (amount: number) => `CNY ${amount.toFixed(2)}`,
    getExecutionRateColorClass: (rate: number) => (rate >= 100 ? 'text-error' : rate >= 80 ? 'text-warning' : 'text-success'),
    getExecutionRateTextClass: (rate: number) => (rate >= 100 ? 'text-error' : 'text-default'),
    getProgressColorByRate: (rate: number) => (rate >= 100 ? 'error' : rate >= 80 ? 'warning' : 'success'),
    isHistoricalPrimaryCollapsed: (_groupKey: string, _row: HistoricalBudgetCategoryRow) => false
};

describe('BudgetHistoryLegend', () => {
    test('renders primary pills with active/partial/none states and emits togglePrimary', () => {
        const onTogglePrimary = jest.fn();
        const onToggleSecondary = jest.fn();
        const { app, root } = mountWithHostRenderer(BudgetHistoryLegend, {
            legendGroups: createLegendGroups(),
            historicalBudgetLevel: 'primary',
            onTogglePrimary,
            onToggleSecondary
        }, VUETIFY_STUBS);

        const buttons = findNodes(root, n => n.type === 'button');
        expect(buttons).toHaveLength(3);
        expect(hasClass(buttons[0]!, 'is-active')).toBe(true);
        expect(hasClass(buttons[1]!, 'is-partial')).toBe(true);
        expect(hasClass(buttons[2]!, 'is-inactive')).toBe(true);
        clickNode(buttons[0]!);
        expect(onTogglePrimary).toHaveBeenCalledWith('Food');
        expect(onToggleSecondary).not.toHaveBeenCalled();
        app.unmount();
    });

    test('renders clustered secondary pills with selected counts and emits toggleSecondary', () => {
        const onTogglePrimary = jest.fn();
        const onToggleSecondary = jest.fn();
        const { app, root } = mountWithHostRenderer(BudgetHistoryLegend, {
            legendGroups: createLegendGroups(),
            historicalBudgetLevel: 'secondary',
            sidebar: true,
            onTogglePrimary,
            onToggleSecondary
        }, VUETIFY_STUBS);

        expect(findNodes(root, n => hasClass(n, 'budget-history-legend--sidebar'))).toHaveLength(1);
        const text = collectText(root);
        expect(text).toContain('1/2');
        expect(text).toContain('Dining');
        expect(text).toContain('Cafe');
        const secondaryBtns = findNodes(root, n => n.type === 'button' && hasClass(n, 'budget-history-legend-item--secondary'));
        expect(secondaryBtns).toHaveLength(2);
        expect(hasClass(secondaryBtns[0]!, 'is-active')).toBe(true);
        expect(hasClass(secondaryBtns[1]!, 'is-inactive')).toBe(true);
        clickNode(secondaryBtns[1]!);
        expect(onToggleSecondary).toHaveBeenCalledWith('Food::Cafe');
        app.unmount();
    });
});

describe('BudgetHistoryPeriodGroups', () => {
    test('renders nothing when there are no groups and no selected period', () => {
        const { app, root } = mountWithHostRenderer(BudgetHistoryPeriodGroups, {
            historicalBudgetGroups: [],
            visibleHistoricalBudgetGroups: [],
            selectedHistoricalPeriodKey: null,
            areAllHistoricalGroupsExpanded: false,
            historicalExpandedGroupKeys: [],
            isDarkMode: false,
            ...helpers
        }, VUETIFY_STUBS);

        expect(collectText(root)).toBe('');
        app.unmount();
    });

    test('renders period headers, primary/secondary rows, swatch fallbacks, and forwards all interactions', () => {
        const childWithIcon = createRow({
            key: 'Food::Dining',
            primaryCategory: 'Food',
            secondaryCategory: 'Dining',
            displayCategory: 'Dining',
            isPrimaryRow: false,
            budgetAmountCents: 50_000,
            spentAmountCents: 30_000,
            executionRate: 60,
            secondaryIcon: 'dining-icon',
            secondaryIconColor: 'c67e48'
        });
        const childWithSwatch = createRow({
            key: 'Food::Cafe',
            primaryCategory: 'Food',
            secondaryCategory: 'Cafe',
            displayCategory: 'Cafe',
            isPrimaryRow: false,
            budgetAmountCents: 50_000,
            spentAmountCents: 60_000,
            executionRate: 120,
            secondaryIcon: undefined
        });
        const primaryWithChildren = createRow({
            key: 'Food',
            childRows: [childWithIcon, childWithSwatch]
        });
        const primarySwatchOnly = createRow({
            key: 'Travel',
            primaryCategory: 'Travel',
            displayCategory: 'Travel',
            primaryIcon: undefined,
            childRows: []
        });
        const group1 = createGroup({ key: '2026-08', label: '2026-08', rows: [primaryWithChildren, primarySwatchOnly] });
        const group2 = createGroup({ key: '2026-09', label: '2026-09', totalExecutionRate: 110, rows: [primarySwatchOnly] });

        const onClearSelectedPeriod = jest.fn();
        const onToggleAllHistoricalGroups = jest.fn();
        const onToggleHistoricalPeriodFocus = jest.fn();
        const onToggleHistoricalPrimaryLegend = jest.fn();
        const onToggleHistoricalSecondaryLegend = jest.fn();
        const onToggleHistoricalPrimaryCollapse = jest.fn();
        const onUpdateExpanded = jest.fn();

        const { app, root } = mountWithHostRenderer(BudgetHistoryPeriodGroups, {
            historicalBudgetGroups: [group1, group2],
            visibleHistoricalBudgetGroups: [group1, group2],
            selectedHistoricalPeriodKey: '2026-08',
            areAllHistoricalGroupsExpanded: true,
            historicalExpandedGroupKeys: ['2026-08'],
            isDarkMode: true,
            ...helpers,
            onClearSelectedPeriod,
            onToggleAllHistoricalGroups,
            onToggleHistoricalPeriodFocus,
            onToggleHistoricalPrimaryLegend,
            onToggleHistoricalSecondaryLegend,
            onToggleHistoricalPrimaryCollapse,
            'onUpdate:historicalExpandedGroupKeys': onUpdateExpanded
        }, VUETIFY_STUBS);

        expect(findNodes(root, n => hasClass(n, 'bg-grey-lighten-4') || hasClass(n, 'bg-grey-darken-3'))).toHaveLength(0);
        expect(findNodes(root, n => n.props['bgColor'] === '#f0f0f0' || n.props['bgColor'] === '#444444')).toHaveLength(0);

        const text = collectText(root);
        expect(text).toContain('2026-08');
        expect(text).toContain('2026-08-01 — 2026-08-31');
        expect(text).toContain('Clear Selection');
        expect(text).toContain('Filter by Period');
        expect(text).toContain('Collapse All');

        const closableChips = findNodes(root, n => typeof n.props['onClick:close'] === 'function');
        expect(closableChips.length).toBeGreaterThan(0);
        (closableChips[0]!.props['onClick:close'] as () => void)();
        expect(onClearSelectedPeriod).toHaveBeenCalledTimes(1);

        const collapseAllBtn = findNodes(root, n => typeof n.props['onClick'] === 'function' && collectText(n).includes('Collapse All'))[0]!;
        clickNode(collapseAllBtn);
        expect(onToggleAllHistoricalGroups).toHaveBeenCalledTimes(1);

        const panels = findNodes(root, n => typeof n.props['onUpdate:modelValue'] === 'function')[0]!;
        (panels.props['onUpdate:modelValue'] as (keys: string[]) => void)(['2026-08', '2026-09']);
        expect(onUpdateExpanded).toHaveBeenCalledWith(['2026-08', '2026-09']);

        const focusBtn = findNodes(root, n => hasClass(n, 'budget-history-focus-btn'))[0]!;
        clickNode(focusBtn);
        expect(onToggleHistoricalPeriodFocus).toHaveBeenCalledWith('2026-08');

        const primaryIconBtn = findNodes(root, n => n.type === 'button' && hasClass(n, 'budget-history-row-icon-button') && !hasClass(n, 'budget-history-row-icon-button--secondary'))[0]!;
        clickNode(primaryIconBtn);
        expect(onToggleHistoricalPrimaryLegend).toHaveBeenCalledWith('Food');

        const primaryToggle = findNodes(root, n => hasClass(n, 'budget-history-primary-toggle'))[0]!;
        clickNode(primaryToggle);
        expect(onToggleHistoricalPrimaryCollapse).toHaveBeenCalledWith('2026-08', primaryWithChildren);

        const secondaryIconBtn = findNodes(root, n => n.type === 'button' && hasClass(n, 'budget-history-row-icon-button--secondary'))[0]!;
        clickNode(secondaryIconBtn);
        expect(onToggleHistoricalSecondaryLegend).toHaveBeenCalledWith('Food::Dining');

        app.unmount();

        const collapsedMount = mountWithHostRenderer(BudgetHistoryPeriodGroups, {
            historicalBudgetGroups: [group1],
            visibleHistoricalBudgetGroups: [group1],
            selectedHistoricalPeriodKey: null,
            areAllHistoricalGroupsExpanded: false,
            historicalExpandedGroupKeys: ['2026-08'],
            isDarkMode: false,
            ...helpers,
            isHistoricalPrimaryCollapsed: (_g: string, row: HistoricalBudgetCategoryRow) => row.key === 'Food'
        }, VUETIFY_STUBS);
        expect(collectText(collapsedMount.root)).toContain('Expand All');
        expect(findNodes(collapsedMount.root, n => hasClass(n, 'budget-sub-row'))).toHaveLength(0);
        collapsedMount.app.unmount();
    });
});

describe('BudgetHistoryPanel', () => {
    test('shows loading placeholder when loading and not ready', () => {
        const { app, root } = mountWithHostRenderer(BudgetHistoryPanel, {
            loading: true,
            isHistoricalHistoryReady: false,
            canShowHistoricalBudgetPanel: false,
            historicalChartModel: createChartModel(false),
            historicalChartRenderKey: 'k1',
            historicalChartOptions: {},
            historicalChartUpdateOptions: {},
            historicalLegendGroups: [],
            historicalBudgetLevel: 'primary',
            historicalBudgetGroups: [],
            visibleHistoricalBudgetGroups: [],
            selectedHistoricalPeriodKey: null,
            areAllHistoricalGroupsExpanded: false,
            historicalExpandedGroupKeys: [],
            isDarkMode: false,
            ...helpers
        }, VUETIFY_STUBS);

        expect(collectText(root)).toContain('Loading');
        app.unmount();
    });

    test.each([false, true])('retains four history summary placeholders with active filters: %s', hasActiveFilters => {
        const { app, root } = mountWithHostRenderer(BudgetHistoryPanel, {
            loading: false,
            isHistoricalHistoryReady: true,
            canShowHistoricalBudgetPanel: false,
            historicalChartModel: createChartModel(false),
            historicalChartRenderKey: 'k2',
            hasActiveFilters,
            historicalChartOptions: {},
            historicalChartUpdateOptions: {},
            historicalLegendGroups: [],
            historicalBudgetLevel: 'primary',
            historicalBudgetGroups: [],
            visibleHistoricalBudgetGroups: [],
            selectedHistoricalPeriodKey: null,
            areAllHistoricalGroupsExpanded: false,
            historicalExpandedGroupKeys: [],
            isDarkMode: false,
            ...helpers
        }, VUETIFY_STUBS);

        const summary = findNodes(root, n => hasClass(n, 'budget-history-summary'));
        expect(summary).toHaveLength(1);
        expect(findNodes(summary[0]!, n => hasClass(n, 'finance-summary-value')).map(collectText)).toEqual(['—', '—', '—', '—']);
        expect(collectText(summary[0]!)).toContain('Average Execution Rate');
        const title = findNodes(root, n => hasClass(n, 'finance-empty-stage__title'));
        expect(title.map(collectText)).toEqual([hasActiveFilters ? 'No results' : 'No historical budget data']);
        app.unmount();
    });

    test('aggregates KPI summary across periods, handles rate tiers, resize(), and forwards events', async () => {
        const chartResize = jest.fn();
        const nestedResize = jest.fn();
        const panelRefBox: { current: { resize: () => void } | null } = { current: null };

        const onClearSelectedPeriod = jest.fn();
        const onToggleAllHistoricalGroups = jest.fn();
        const onToggleHistoricalPeriodFocus = jest.fn();
        const onToggleHistoricalPrimaryLegend = jest.fn();
        const onToggleHistoricalSecondaryLegend = jest.fn();
        const onToggleHistoricalPrimaryCollapse = jest.fn();
        const onUpdateExpanded = jest.fn();

        const g1 = createGroup({ key: '2026-08', totalBudgetCents: 100_000, totalSpentCents: 60_000, itemCount: 2 });
        const g2 = createGroup({ key: '2026-09', totalBudgetCents: 100_000, totalSpentCents: 120_000, itemCount: 3 });

        const VChartStub = defineComponent({
            name: 'VChart',
            setup(_p: unknown, { expose, attrs }: { expose: (v: Record<string, unknown>) => void; attrs: Record<string, unknown> }) {
                expose({ resize: chartResize, chart: { resize: nestedResize } });
                return () => h('div', attrs);
            }
        });

        const mountPanel = (
            groups: HistoricalBudgetPeriodGroup[],
            withBands = true,
            selectedKey: string | null = '2026-08',
            legendGroups: HistoricalLegendGroup[] = createLegendGroups()
        ) => {
            const Wrapper = defineComponent({
                render: () => h(BudgetHistoryPanel as never, {
                    ref: (el: { resize: () => void } | null) => { panelRefBox.current = el; },
                    loading: false,
                    isHistoricalHistoryReady: true,
                    canShowHistoricalBudgetPanel: true,
                    historicalChartModel: createChartModel(withBands),
                    historicalChartRenderKey: 'k3',
                    historicalChartOptions: {},
                    historicalChartUpdateOptions: {},
                    historicalLegendGroups: legendGroups,
                    historicalBudgetLevel: 'secondary',
                    historicalBudgetGroups: groups,
                    visibleHistoricalBudgetGroups: groups,
                    selectedHistoricalPeriodKey: selectedKey,
                    areAllHistoricalGroupsExpanded: false,
                    historicalExpandedGroupKeys: ['2026-08'],
                    isDarkMode: false,
                    ...helpers,
                    onClearSelectedPeriod,
                    onToggleAllHistoricalGroups,
                    onToggleHistoricalPeriodFocus,
                    onToggleHistoricalPrimaryLegend,
                    onToggleHistoricalSecondaryLegend,
                    onToggleHistoricalPrimaryCollapse,
                    'onUpdate:historicalExpandedGroupKeys': onUpdateExpanded
                })
            });
            return mountWithCustomComponents(Wrapper, {}, { VChart: VChartStub });
        };

        const mWarn = mountPanel([g1, g2], true, '2026-08');
        await nextTick();
        const warnText = collectText(mWarn.root);
        expect(warnText).toContain('Periods');
        expect(warnText).toContain('CNY 2000.00');
        expect(warnText).toContain('CNY 1800.00');
        expect(warnText).toContain('90.0%');
        expect(findNodes(mWarn.root, n => hasClass(n, 'finance-summary-row') && hasClass(n, 'finance-summary-row--bordered'))).toHaveLength(1);
        expect(findNodes(mWarn.root, n => hasClass(n, 'ba-metric-ribbon') || hasClass(n, 'ba-icon-badge'))).toHaveLength(0);
        expect(findNodes(mWarn.root, n => hasClass(n, 'budget-history-stage'))).toHaveLength(1);
        expect(findNodes(mWarn.root, n => hasClass(n, 'text-warning'))).toHaveLength(1);
        expect(warnText).toContain('2/3');
        panelRefBox.current?.resize();
        expect(chartResize).toHaveBeenCalledTimes(1);
        expect(nestedResize).toHaveBeenCalledTimes(1);

        const closableChips = findNodes(mWarn.root, n => typeof n.props['onClick:close'] === 'function');
        for (const chip of closableChips) {
            (chip.props['onClick:close'] as () => void)();
        }
        expect(onClearSelectedPeriod).toHaveBeenCalledTimes(2);

        const primaryLegendBtn = findNodes(mWarn.root, n => n.type === 'button' && hasClass(n, 'budget-history-legend-item--primary'))[0]!;
        clickNode(primaryLegendBtn);
        expect(onToggleHistoricalPrimaryLegend).toHaveBeenCalledWith('Food');

        const secondaryLegendBtn = findNodes(mWarn.root, n => n.type === 'button' && hasClass(n, 'budget-history-legend-item--secondary'))[0]!;
        clickNode(secondaryLegendBtn);
        expect(onToggleHistoricalSecondaryLegend).toHaveBeenCalledWith('Food::Dining');

        const primaryRowIconBtn = findNodes(mWarn.root, n => n.type === 'button' && hasClass(n, 'budget-history-row-icon-button') && !hasClass(n, 'budget-history-row-icon-button--secondary'))[0]!;
        clickNode(primaryRowIconBtn);
        expect(onToggleHistoricalPrimaryLegend).toHaveBeenCalledTimes(2);

        const expandBtn = findNodes(mWarn.root, n => typeof n.props['onClick'] === 'function' && collectText(n).includes('Expand All'))[0]!;
        clickNode(expandBtn);
        expect(onToggleAllHistoricalGroups).toHaveBeenCalled();

        const focusBtn = findNodes(mWarn.root, n => hasClass(n, 'budget-history-focus-btn'))[0]!;
        clickNode(focusBtn);
        expect(onToggleHistoricalPeriodFocus).toHaveBeenCalledWith('2026-08');

        const expansionPanels = findNodes(mWarn.root, n => typeof n.props['onUpdate:modelValue'] === 'function')[0]!;
        (expansionPanels.props['onUpdate:modelValue'] as (keys: string[]) => void)(['2026-09']);
        expect(onUpdateExpanded).toHaveBeenCalledWith(['2026-09']);

        mWarn.app.unmount();

        const rowWithChild = createRow({ childRows: [createRow({ key: 'Food::Cafe', isPrimaryRow: false, secondaryCategory: 'Cafe' })] });
        const gOver = createGroup({ key: '2026-10', totalBudgetCents: 100_000, totalSpentCents: 120_000, totalExecutionRate: 120, rows: [rowWithChild] });
        const mOver = mountPanel([gOver], false, null);
        expect(collectText(mOver.root)).toContain('All categories hidden');
        expect(collectText(mOver.root)).toContain('120.0%');
        expect(findNodes(mOver.root, n => hasClass(n, 'text-error')).length).toBeGreaterThanOrEqual(3);
        expect(findNodes(mOver.root, n => hasClass(n, 'budget-history-metric--error'))).toHaveLength(0);
        const collapseBtn = findNodes(mOver.root, n => hasClass(n, 'budget-history-primary-toggle'))[0]!;
        clickNode(collapseBtn);
        expect(onToggleHistoricalPrimaryCollapse).toHaveBeenCalledWith('2026-10', rowWithChild);
        const subRowIconBtn = findNodes(mOver.root, n => n.type === 'button' && hasClass(n, 'budget-history-row-icon-button--secondary'))[0]!;
        clickNode(subRowIconBtn);
        expect(onToggleHistoricalSecondaryLegend).toHaveBeenCalledWith('Food::Cafe');
        panelRefBox.current?.resize();
        mOver.app.unmount();

        const mOk = mountPanel([g1], true, null);
        expect(findNodes(mOk.root, n => hasClass(n, 'finance-summary-row'))).toHaveLength(1);
        expect(findNodes(mOk.root, n => hasClass(n, 'budget-history-metric--primary'))).toHaveLength(0);
        mOk.app.unmount();

        const gZero = createGroup({ key: '2026-11', totalBudgetCents: 0, totalSpentCents: 0, totalExecutionRate: 0 });
        const mZero = mountPanel([gZero], true, null, []);
        expect(collectText(mZero.root)).toContain('—');
        expect(findNodes(mZero.root, n => hasClass(n, 'budget-history-legend-panel'))).toHaveLength(0);
        mZero.app.unmount();
    });
});

describe('BudgetForecastPanel', () => {
    const baseForecastItem = (overrides: Partial<BudgetForecastItem> = {}): BudgetForecastItem => ({
        categoryId: '1',
        categoryName: 'Food',
        currency: 'CNY',
        complete: true,
        unknownCount: 0,
        historicalAverageCents: 50_000,
        currentSpentCents: 40_000,
        projectedTotalCents: 80_000,
        budgetAmountCents: 100_000,
        projectedOverBudget: false,
        trend: 'down',
        samplePeriods: 6,
        strategyExplanation: '6-period average',
        backtestMape: 8.25,
        confidence: 'high',
        ...overrides
    });

    const baseForecast = (overrides: Partial<BudgetForecastResponse> = {}): BudgetForecastResponse => ({
        forecasts: [baseForecastItem()],
        currency: 'CNY',
        complete: true,
        totalForecastCents: 80_000,
        periodStart: '2026-08-01',
        periodEnd: '2026-08-31',
        daysRemaining: 10,
        daysElapsed: 21,
        forecastStrategy: 'historical_average',
        historyPeriods: 6,
        avgBacktestMape: 9.5,
        ...overrides
    });

    const forecastHelpers = {
        formatAmount: (amount: number) => `¥${amount.toFixed(2)}`,
        getForecastConfidenceLabel: (c?: 'high' | 'medium' | 'low' | null) => c === 'high' ? 'High Confidence' : c === 'medium' ? 'Medium Confidence' : 'Low Confidence',
        getForecastConfidenceClass: (c?: 'high' | 'medium' | 'low' | null) => c === 'high' ? 'text-success' : c === 'medium' ? 'text-warning' : 'text-error'
    };

    test('renders loading skeleton and empty state cleanly', () => {
        const loadingMount = mountWithHostRenderer(BudgetForecastPanel, {
            forecastLoading: true,
            currentForecast: null,
            displayForecasts: [],
            forecastMonthsHistory: 6,
            forecastRiskSummary: { lowConfidenceCount: 0, overBudgetCount: 0 },
            ...forecastHelpers
        }, VUETIFY_STUBS);
        expect(findNodes(loadingMount.root, n => n.props['type'] === 'text')).toHaveLength(5);
        loadingMount.app.unmount();

        const loadingEmptyForecastMount = mountWithHostRenderer(BudgetForecastPanel, {
            forecastLoading: true,
            currentForecast: baseForecast({ forecasts: [] }),
            displayForecasts: [],
            forecastMonthsHistory: 6,
            forecastRiskSummary: { lowConfidenceCount: 0, overBudgetCount: 0 },
            ...forecastHelpers
        }, VUETIFY_STUBS);
        expect(findNodes(loadingEmptyForecastMount.root, n => n.props['type'] === 'text')).toHaveLength(5);
        expect(findNodes(loadingEmptyForecastMount.root, n => n.type === 'th')).toHaveLength(7);
        expect(findNodes(loadingEmptyForecastMount.root, n => n.props['headline'] === 'No forecast data')).toHaveLength(0);
        loadingEmptyForecastMount.app.unmount();

        const emptyMount = mountWithHostRenderer(BudgetForecastPanel, {
            forecastLoading: false,
            currentForecast: baseForecast({ forecasts: [], avgBacktestMape: null, historyPeriods: 0, forecastStrategy: 'moving_average' }),
            displayForecasts: [],
            forecastMonthsHistory: 9,
            forecastRiskSummary: { lowConfidenceCount: 0, overBudgetCount: 0 },
            ...forecastHelpers
        }, VUETIFY_STUBS);
        const text = collectText(emptyMount.root);
        expect(text).toContain('Moving Average Strategy');
        expect(text).toContain('History Periods: 9');
        expect(findNodes(emptyMount.root, n => n.props['headline'] === 'No forecast data')).toHaveLength(1);
        emptyMount.app.unmount();
    });

    test.each([
        { count: 1, hint: 'Filtered Forecast Count' },
        { count: 0, hint: 'Clear Forecast Filters' }
    ])('distinguishes a filtered forecast from missing data with $count source rows', ({ count, hint }) => {
        const { root, app } = mountWithHostRenderer(BudgetForecastPanel, {
            forecastLoading: false, hasActiveFilters: count === 0,
            currentForecast: baseForecast({ forecasts: count ? [baseForecastItem({})] : [] }),
            displayForecasts: [], forecastMonthsHistory: 6,
            forecastRiskSummary: { lowConfidenceCount: 0, overBudgetCount: 0 },
            ...forecastHelpers
        }, VUETIFY_STUBS);
        const empty = findNodes(root, n => n.props['headline'] === 'No results');
        expect(empty).toHaveLength(1);
        expect(empty[0]!.props['text']).toContain(hint);
        app.unmount();
    });

    test('renders top KPI summary strip and rows for all trend/risk/confidence variants', () => {
        const items: BudgetForecastItem[] = [
            baseForecastItem({
                categoryId: '1',
                categoryName: 'Food',
                projectedOverBudget: true,
                trend: 'up',
                backtestMape: 12.34,
                confidence: 'low'
            }),
            baseForecastItem({
                categoryId: '2',
                categoryName: 'Transit',
                projectedOverBudget: false,
                trend: 'down',
                backtestMape: null,
                confidence: undefined,
                strategyExplanation: undefined,
                samplePeriods: undefined
            }),
            baseForecastItem({
                categoryId: '3',
                categoryName: 'Utilities',
                projectedOverBudget: false,
                trend: 'stable',
                backtestMape: 4.5,
                confidence: 'medium'
            })
        ];

        const { app, root } = mountWithHostRenderer(BudgetForecastPanel, {
            forecastLoading: false,
            currentForecast: baseForecast({ forecasts: items }),
            displayForecasts: items,
            forecastMonthsHistory: 6,
            forecastRiskSummary: { lowConfidenceCount: 1, overBudgetCount: 1 },
            ...forecastHelpers
        }, VUETIFY_STUBS);

        const text = collectText(root);
        expect(text).toContain('2026-08-01 — 2026-08-31');
        expect(text).toContain('Historical Average Strategy');
        expect(text).toContain('9.50%');
        expect(text).toContain('Over Budget');
        expect(text).toContain('On Track');
        expect(text).toContain('12.34%');
        expect(text).toContain('Low Confidence');
        expect(text).toContain('Medium Confidence');
        expect(findNodes(root, n => hasClass(n, 'finance-summary-row'))).toHaveLength(1);
        expect(findNodes(root, n => hasClass(n, 'ba-metric-ribbon'))).toHaveLength(0);
        expect(findNodes(root, n => hasClass(n, 'budget-forecast-metric--error') || hasClass(n, 'budget-forecast-metric--warning'))).toHaveLength(0);
        expect(findNodes(root, n => hasClass(n, 'finance-summary-value') && hasClass(n, 'text-error'))).toHaveLength(1);
        expect(findNodes(root, n => hasClass(n, 'finance-summary-value') && hasClass(n, 'text-warning'))).toHaveLength(1);
        expect(findNodes(root, n => hasClass(n, 'budget-forecast-mape-sub'))).toHaveLength(1);
        app.unmount();
    });

    test('renders currency badges, unknown/incomplete rows, and null mixed-currency summary safely', () => {
        const items = [
            baseForecastItem({
                categoryId: '1',
                categoryName: 'Food',
                currency: 'CNY',
                complete: true,
                projectedTotalCents: 80_000,
                projectedOverBudget: false
            }),
            baseForecastItem({
                categoryId: '1',
                categoryName: 'Food',
                currency: 'USD',
                complete: false,
                unknownCount: 2,
                historicalAverageCents: null,
                currentSpentCents: null,
                projectedTotalCents: null,
                budgetAmountCents: null,
                projectedOverBudget: null
            }),
            baseForecastItem({
                categoryId: '2',
                categoryName: 'Misc',
                currency: null,
                complete: false,
                unknownCount: 3,
                historicalAverageCents: null,
                currentSpentCents: null,
                projectedTotalCents: null,
                budgetAmountCents: null,
                projectedOverBudget: null
            })
        ];

        const { app, root } = mountWithHostRenderer(BudgetForecastPanel, {
            forecastLoading: false,
            currentForecast: baseForecast({ forecasts: items, currency: null, complete: false, totalForecastCents: null }),
            displayForecasts: items,
            forecastMonthsHistory: 6,
            forecastRiskSummary: { lowConfidenceCount: 0, overBudgetCount: 0 },
            ...forecastHelpers
        }, VUETIFY_STUBS);

        const text = collectText(root);
        expect(text).toContain('CNY 800.00');
        expect(text).toContain('Unknown Currency');
        expect(text).toContain('Incomplete');
        expect(text).toContain('Unknown Currency Records');
        expect(text).toContain('Mixed or unknown currency totals are not summed');
        app.unmount();
    });
});
