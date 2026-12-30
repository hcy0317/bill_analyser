/* eslint-disable @typescript-eslint/no-require-imports, @typescript-eslint/no-explicit-any */
import { beforeEach, describe, expect, jest, test } from '@jest/globals';

let mockThemeName = 'light';
let mockMobileDark = false;
let mockPieItems: any[] = [];

const lightChartPalette = {
    primaryRgb: '25, 118, 210', onPrimary: '#fff', surface: '#fff', text: '#333', muted: '#666',
    grid: '#e1e6f2', border: '#ddd', tooltipBackground: '#fff', tooltipText: '#333',
    tooltipBorder: '#fff', inactive: '#aaa'
};
const darkChartPalette = {
    primaryRgb: '144, 202, 249', onPrimary: '#111', surface: '#222', text: '#eee', muted: '#888',
    grid: '#4f4f4f', border: '#555', tooltipBackground: '#333', tooltipText: '#eee',
    tooltipBorder: '#333', inactive: '#555'
};

jest.mock('vuetify', () => ({ useTheme: () => ({ global: { name: { get value() { return mockThemeName; } } } }) }));
jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({
        tt: (key: string) => `tt:${key}`,
        formatAmountToLocalizedNumeralsWithCurrency: (value: number, currency?: string) => `${currency || 'CNY'}:${value}`,
        formatPercentToLocalizedNumerals: (value: number, precision: number, low: string) => `percent:${value}:${precision}:${low}`
    })
}));
jest.mock('@/core/theme.ts', () => ({ isDarkApplicationTheme: (name: string) => name === 'dark' }));
jest.mock('@/stores/environment.ts', () => ({
    useEnvironmentsStore: () => ({ get framework7DarkMode() { return mockMobileDark; } })
}));
jest.mock('@/lib/settings.ts', () => ({ getTheme: () => 'auto' }));
jest.mock('@/lib/chartTheme.ts', () => ({
    getChartThemePalette: () => mockThemeName === 'dark' ? darkChartPalette : lightChartPalette,
    resolveMobileChartThemePalette: (_theme: string, darkMode: boolean) => darkMode ? darkChartPalette : lightChartPalette,
    truncateChartLabel: (value: string, maxLength: number) => value.length > maxLength ? value.slice(0, maxLength) + '…' : value,
    createScrollableLegendTheme: (palette: typeof lightChartPalette, options: { mobile?: boolean; fontSize?: number } = {}) => ({
        type: 'scroll', left: 4, right: 4, tooltip: { show: true },
        textStyle: { color: palette.text, fontSize: options.fontSize ?? (options.mobile ? 11 : 12) },
        pageIconColor: palette.muted, pageIconInactiveColor: palette.inactive,
        pageTextStyle: { color: palette.text }
    })
}));
jest.mock('@/consts/color.ts', () => ({ DEFAULT_CHART_COLORS: ['fallback-red', 'fallback-blue'] }));
jest.mock('@/lib/common.ts', () => ({
    isNumber: (value: unknown) => typeof value === 'number' && Number.isFinite(value)
}));
jest.mock('@/lib/color.ts', () => ({ getDisplayColor: (value: unknown) => `display:${String(value)}` }));
jest.mock('@/components/base/PieChartBase.ts', () => {
    const vue = jest.requireActual('vue') as any;
    return {
        usePieChartBase: () => ({
            selectedIndex: vue.ref(0),
            validItems: vue.computed(() => mockPieItems)
        })
    };
});

const RadarChart = require('@/components/desktop/RadarChart.vue').default as any;
const MobilePieChart = require('@/components/mobile/PieChart.vue').default as any;
const EChartsPieChart = require('@/components/mobile/EChartsPieChart.vue').default as any;
const { reactive } = jest.requireActual('vue') as any;
jest.spyOn(console, 'warn').mockImplementation(() => undefined);

function setup(component: any, props: Record<string, unknown>) {
    const emit = jest.fn();
    const exposed: any = {};
    const bindings = component.setup(props, {
        attrs: {}, slots: {}, emit,
        expose: (value: Record<string, any>) => Object.assign(exposed, value)
    });
    return { bindings, emit, exposed };
}

beforeEach(() => {
    jest.clearAllMocks();
    mockThemeName = 'light';
    mockMobileDark = false;
    mockPieItems = [];
    Object.defineProperty(globalThis, 'document', {
        configurable: true,
        value: {
            documentElement: { classList: { contains: () => false } },
            body: { classList: { contains: () => false } }
        }
    });
});

describe('RadarChart values, thresholds, display modes and themes', () => {
    function props(overrides: Record<string, unknown> = {}) {
        return reactive({
            skeleton: false,
            items: [
                { name: 'Food', value: 60, percent: 61, color: 'red', hidden: false },
                { name: 'Rent', value: 35, percent: undefined, color: '', hidden: false },
                { name: 'Tiny', value: 5, percent: -1, hidden: false },
                { name: 'Hidden', value: 100, hidden: true },
                { name: 'Zero', value: 0, hidden: false },
                { name: 'Invalid', value: Number.NaN, hidden: false }
            ],
            nameField: 'name', valueField: 'value', percentField: 'percent', colorField: 'color', hiddenField: 'hidden',
            minValidPercent: 0.05, defaultCurrency: 'USD', showValue: true, showPercent: true,
            ...overrides
        });
    }

    test('excludes hidden/invalid/threshold values and formats value-plus-percent tooltip', () => {
        const mounted = setup(RadarChart, props());
        expect(mounted.bindings.radarData.value).toEqual(expect.objectContaining({
            totalValidValue: 100,
            maxValue: 60,
            values: [60, 35]
        }));
        expect(mounted.bindings.radarData.value.indicators).toEqual([
            { name: 'Food', max: 60, color: '#333' },
            { name: 'Rent', max: 60, color: '#333' }
        ]);
        expect(mounted.bindings.radarData.value.tooltip).toContain('USD:60');
        expect(mounted.bindings.radarData.value.tooltip).toContain('percent:61');
        expect(mounted.bindings.radarData.value.tooltip).toContain('display:red');
        expect(mounted.bindings.radarData.value.tooltip).toContain('display:fallback-blue');
        expect(mounted.bindings.chartOptions.value.tooltip.formatter()).toBe(mounted.bindings.radarData.value.tooltip);
        expect(mounted.bindings.chartOptions.value.radar.splitNumber).toBe(5);
        expect(mounted.bindings.chartOptions.value.series[0].data[0].value).toEqual([60, 35]);
    });

    test.each([
        [true, false, 'USD:60', false],
        [false, true, 'percent:61', false],
        [false, false, '</div>', true]
    ])('supports showValue=%s and showPercent=%s', (showValue, showPercent, text, excludesCurrency) => {
        const mounted = setup(RadarChart, props({ showValue, showPercent, minValidPercent: undefined }));
        expect(mounted.bindings.radarData.value.tooltip).toContain(text);
        if (excludesCurrency) expect(mounted.bindings.radarData.value.tooltip).not.toContain('USD:60');
    });

    test('renders six empty skeleton axes and dark chart colors', () => {
        mockThemeName = 'dark';
        const mounted = setup(RadarChart, props({ skeleton: true, items: [] }));
        expect(mounted.bindings.chartTheme.value.tooltipBackground).toBe('#333');
        expect(mounted.bindings.radarData.value.indicators).toHaveLength(6);
        expect(mounted.bindings.radarData.value.values).toEqual([0, 0, 0, 0, 0, 0]);
        const option = mounted.bindings.chartOptions.value as any;
        expect(option.tooltip.backgroundColor).toBe('#333');
        expect(option.radar.splitNumber).toBe(1);
        expect(option.radar.splitArea.areaStyle.color).toEqual(['#555', '#555']);
        expect(option.series).toEqual([]);
    });

    test('renders signed account flow amounts as magnitudes and skips an empty effective series', () => {
        const signed = setup(RadarChart, props({
            minValidPercent: undefined,
            items: [
                { name: 'Expense account', value: -60, hidden: false },
                { name: 'Zero', value: 0, hidden: false },
                { name: 'Hidden', value: -90, hidden: true },
            ],
        }));

        expect(signed.bindings.radarData.value).toEqual(expect.objectContaining({
            totalValidValue: 60,
            maxValue: 60,
            values: [60],
        }));
        expect(signed.bindings.chartOptions.value.series[0].data[0].value).toEqual([60]);

        const noEffectiveItems = setup(RadarChart, props({
            items: [
                { name: 'Zero', value: 0, hidden: false },
                { name: 'Hidden', value: 100, hidden: true },
            ],
        }));
        expect(noEffectiveItems.bindings.radarData.value.indicators).toEqual([]);
        expect(noEffectiveItems.bindings.chartOptions.value.series).toEqual([]);
    });
});

describe('mobile SVG PieChart interaction and geometry', () => {
    function props(overrides: Record<string, unknown> = {}) {
        return reactive({
            items: [], valueField: 'value', nameField: 'name', colorField: 'color', hiddenField: 'hidden',
            skeleton: false, showValue: true, showPercent: true, enableClickItem: true,
            showCenterText: true, showSelectedItemInfo: true, centerTextBackground: 'purple',
            ...overrides
        });
    }

    test('computes segment geometry, selected item, wrap-around and click event', () => {
        mockPieItems = [
            { value: 60, actualPercent: 0.6, color: 'red', displayName: 'Food', displayValue: '60', displayPercent: '60%', sourceItem: { id: 'food' } },
            { value: 40, actualPercent: 0.4, color: 'blue', displayName: 'Rent', displayValue: '40', displayPercent: '40%', sourceItem: { id: 'rent' } }
        ];
        const mounted = setup(MobilePieChart, props());
        expect(mounted.bindings.totalValidValue.value).toBe(100);
        expect(mounted.bindings.selectedItem.value.sourceItem.id).toBe('food');
        expect(mounted.bindings.getColorStyle('red')).toEqual({ color: 'red' });
        expect(mounted.bindings.getColorStyle('red', '--border')).toEqual({ color: 'red', '--border': 'red' });
        const dash = mounted.bindings.getItemStrokeDash(mockPieItems[0]).split(' ').map(Number);
        expect(dash[0]).toBeCloseTo(60 * Math.PI);
        expect(dash[1]).toBeCloseTo(40 * Math.PI);
        expect(mounted.bindings.getItemDashOffset(mockPieItems[0], mockPieItems)).toBe(25 * Math.PI);
        expect(mounted.bindings.getItemDashOffset(mockPieItems[1], mockPieItems, 10)).toBeCloseTo(65 * Math.PI + 10);
        expect(mounted.bindings.itemCommonDashOffset.value).toBeCloseTo(-20 * Math.PI);

        mounted.bindings.switchSelectedItem(-1);
        expect(mounted.bindings.selectedIndex.value).toBe(1);
        expect(mounted.bindings.itemCommonDashOffset.value).toBeCloseTo(-70 * Math.PI);
        mounted.bindings.switchSelectedItem(1);
        expect(mounted.bindings.selectedIndex.value).toBe(0);
        mounted.bindings.switchSelectedIndex(99);
        expect(mounted.bindings.selectedItem.value.sourceItem.id).toBe('food');
        mounted.bindings.switchSelectedIndex(-1);
        expect(mounted.bindings.selectedItem.value.sourceItem.id).toBe('food');
        mounted.bindings.clickItem(mockPieItems[0]);
        expect(mounted.emit).toHaveBeenCalledWith('click', { id: 'food' });
    });

    test('handles empty/zero pies and disabled click', () => {
        mockPieItems = [];
        const empty = setup(MobilePieChart, props({ enableClickItem: false }));
        expect(empty.bindings.totalValidValue.value).toBe(0);
        expect(empty.bindings.itemCommonDashOffset.value).toBe(0);
        expect(empty.bindings.selectedItem.value).toBeNull();
        empty.bindings.clickItem({ sourceItem: { id: 'ignored' } });
        expect(empty.emit).not.toHaveBeenCalled();

        mockPieItems = [{ value: 0, actualPercent: 0, color: 'gray', sourceItem: {} }];
        const zero = setup(MobilePieChart, props());
        expect(zero.bindings.itemCommonDashOffset.value).toBe(0);
        expect(zero.bindings.getItemDashOffset(mockPieItems[0], mockPieItems, 0)).toBe(25 * Math.PI);
    });
});

describe('mobile EChartsPieChart tooltip, labels and click boundary', () => {
    function props(overrides: Record<string, unknown> = {}) {
        return reactive({
            items: [], valueField: 'value', nameField: 'name', colorField: 'color', hiddenField: 'hidden',
            skeleton: false, showValue: true, showPercent: true, enableClickItem: true,
            ...overrides
        });
    }

    test('projects display items and formats light tooltip and label thresholds', () => {
        mockPieItems = [
            { value: 60, actualPercent: 0.6, color: 'red', displayName: 'Food', displayValue: 'USD:60', displayPercent: '60%', sourceItem: { id: 'food' } },
            { value: 1, actualPercent: 0.01, color: 'gray', displayName: 'Tiny', displayValue: '', displayPercent: '', sourceItem: { id: 'tiny' } }
        ];
        const mounted = setup(EChartsPieChart, props());
        expect(mounted.bindings.chartTheme.value.tooltipBackground).toBe('#fff');
        expect(mounted.bindings.seriesData.value[0]).toEqual(expect.objectContaining({
            itemStyle: { color: 'red' }, selected: true
        }));
        const option = mounted.bindings.chartOptions.value as any;
        expect(option.tooltip.backgroundColor).toBe('#fff');
        expect(option.tooltip.formatter({ data: mounted.bindings.seriesData.value[0], value: 60, percent: 60 })).toBe('Food\nUSD:60 (60%)');
        expect(option.tooltip.formatter({ data: mounted.bindings.seriesData.value[1], value: 1, percent: 1 })).toBe('Tiny\nCNY:1 (1%)');
        expect(option.legend.formatter('Food')).toBe('Food');
        expect(option.legend.tooltip.formatter({ name: 'Food' })).toBe('Food');
        expect(option.series[0].label.formatter({ data: mounted.bindings.seriesData.value[0] })).toBe('Food');
        expect(option.series[0].label.formatter({ data: mounted.bindings.seriesData.value[1] })).toBe('');
        expect(option.series[0].label.formatter({ data: null })).toBe('');
    });

    test.each([
        [true, false, 'CNY:9'],
        [false, true, '9%'],
        [false, false, '']
    ])('formats fallback showValue=%s showPercent=%s', (showValue, showPercent, expected) => {
        mockPieItems = [];
        const mounted = setup(EChartsPieChart, props({ showValue, showPercent }));
        const formatter = mounted.bindings.chartOptions.value.tooltip.formatter;
        expect(formatter({ data: null, value: 9, percent: 9 })).toBe(expected);
    });

    test('uses active mobile dark theme and emits only valid pie-series source items', () => {
        mockMobileDark = true;
        Object.defineProperty(globalThis, 'document', {
            configurable: true,
            value: {
                documentElement: { classList: { contains: (name: string) => name === 'theme-dark' } },
                body: { classList: { contains: () => false } }
            }
        });
        mockPieItems = [{ value: 10, actualPercent: 1, color: 'red', displayName: 'One', sourceItem: { id: 'one' } }];
        const mounted = setup(EChartsPieChart, props({ skeleton: true }));
        expect(mounted.bindings.chartTheme.value.tooltipBackground).toBe('#333');
        expect(mounted.bindings.chartOptions.value.tooltip.backgroundColor).toBe('#333');
        expect(mounted.bindings.chartOptions.value.series[0].animation).toBe(false);

        for (const event of [
            { componentType: 'legend', seriesType: 'pie', data: mounted.bindings.seriesData.value[0] },
            { componentType: 'series', seriesType: 'line', data: mounted.bindings.seriesData.value[0] },
            { componentType: 'series', seriesType: 'pie', data: null },
            { componentType: 'series', seriesType: 'pie', data: { value: 1 } }
        ]) mounted.bindings.clickItem(event);
        expect(mounted.emit).not.toHaveBeenCalled();
        mounted.bindings.clickItem({ componentType: 'series', seriesType: 'pie', data: mounted.bindings.seriesData.value[0] });
        expect(mounted.emit).toHaveBeenCalledWith('click', { id: 'one' });

        const disabled = setup(EChartsPieChart, props({ enableClickItem: false }));
        disabled.bindings.clickItem({ componentType: 'series', seriesType: 'pie', data: { sourceItem: { id: 'ignored' } } });
        expect(disabled.emit).not.toHaveBeenCalled();
    });
});
