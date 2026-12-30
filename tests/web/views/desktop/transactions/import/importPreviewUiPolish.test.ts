import fs from 'node:fs';
import path from 'node:path';
import { describe, expect, jest, test } from '@jest/globals';
const { createSSRApp, h } = jest.requireActual<any>('vue');
const { renderToString } = jest.requireActual<any>('vue/server-renderer');
import { getCompleteLanguageMessages } from '@/locales/index.ts';

const completeLocaleMessages = getCompleteLanguageMessages() as Record<string, Record<string, unknown>>;
let activeLocale = 'en';

jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({
        tt: (key: string) => {
            const messages = completeLocaleMessages[activeLocale] ?? {};
            const value = messages[key];
            return typeof value === 'string' ? value : key;
        }
    })
}));

import ImportFlowProgress from '@/views/desktop/transactions/import/import-dialog/ImportFlowProgress.vue';
import BudgetForecastPanel from '@/views/desktop/budgets/components/BudgetForecastPanel.vue';

function readWebSource(relativePath: string): string {
    return fs.readFileSync(path.resolve(process.cwd(), relativePath), 'utf-8');
}

function stripAriaHiddenElements(html: string): string {
    return html
        .replace(/<([a-z0-9-]+)\b[^>]*\baria-hidden="true"[^>]*>[\s\S]*?<\/\1>/gi, '')
        .replace(/<([a-z0-9-]+)\b[^>]*\baria-hidden="true"[^>]*\/>/gi, '');
}

describe('frontend UI polish contracts', () => {
    test('ImportFlowProgress exposes title tooltips on step labels for narrow viewports', async () => {
        const stub = {
            inheritAttrs: false,
            setup(_: unknown, { attrs, slots }: any) {
                return () => h('div', attrs, slots.default?.());
            }
        };
        const items = [
            { key: 'select', title: 'Select File', active: false, complete: true },
            { key: 'check', title: 'Review Very Long Step Title', active: true, complete: false }
        ];
        const app = createSSRApp({
            render: () => h(ImportFlowProgress, {
                currentIndex: 1,
                currentItem: items[1],
                currentLabel: 'Step 2',
                detail: 'Checking preview rows',
                importLabel: 'Import',
                items,
                progressValue: 50,
                trailLabel: 'Progress'
            })
        });
        app.component('VChip', stub);
        app.component('VProgressLinear', stub);

        const html = await renderToString(app);
        expect(html).toContain('title="Select File"');
        expect(html).toContain('title="Review Very Long Step Title"');
    });

    test('BudgetForecastPanel renders localized screen-reader trend labels independent of aria-hidden icons', async () => {
        const vuetifyLikeIconStub = {
            inheritAttrs: false,
            setup(_: unknown, { attrs, slots }: any) {
                return () => {
                    const hasClick = Boolean(attrs.onClick || attrs.onClickOnce);
                    return h('i', {
                        ...attrs,
                        class: ['v-icon', attrs.class],
                        'aria-hidden': String(!hasClick)
                    }, slots.default?.());
                };
            }
        };
        const passThroughStub = {
            inheritAttrs: false,
            setup(_: unknown, { attrs, slots }: any) {
                return () => h('div', attrs, slots.default?.());
            }
        };
        const tableStub = {
            inheritAttrs: false,
            setup(_: unknown, { attrs, slots }: any) {
                return () => h('table', attrs, slots.default?.());
            }
        };

        const renderForLocale = async (locale: string): Promise<string> => {
            activeLocale = locale;
            const app = createSSRApp({
                render: () => h(BudgetForecastPanel, {
                    forecastLoading: false,
                    currentForecast: {
                        forecasts: [],
                        currency: 'CNY',
                        complete: true,
                        totalForecastCents: 6000,
                        periodStart: '2026-01-01',
                        periodEnd: '2026-01-31',
                        forecastStrategy: 'moving_average',
                        historyPeriods: 3,
                        avgBacktestMape: 8.5,
                    },
                    displayForecasts: [
                        {
                            categoryId: '1',
                            categoryName: 'Dining',
                            currency: 'CNY',
                            complete: true,
                            historicalAverageCents: 1000,
                            currentSpentCents: 1200,
                            projectedTotalCents: 2000,
                            budgetAmountCents: 1800,
                            trend: 'up',
                            projectedOverBudget: true,
                            confidence: 'high',
                            backtestMape: 5,
                            strategyExplanation: '',
                            samplePeriods: 3,
                        },
                        {
                            categoryId: '2',
                            categoryName: 'Transit',
                            currency: 'CNY',
                            complete: true,
                            historicalAverageCents: 1000,
                            currentSpentCents: 700,
                            projectedTotalCents: 900,
                            budgetAmountCents: 1500,
                            trend: 'down',
                            projectedOverBudget: false,
                            confidence: 'medium',
                            backtestMape: 10,
                            strategyExplanation: '',
                            samplePeriods: 3,
                        },
                        {
                            categoryId: '3',
                            categoryName: 'Utilities',
                            currency: 'CNY',
                            complete: true,
                            historicalAverageCents: 1000,
                            currentSpentCents: 1000,
                            projectedTotalCents: 1000,
                            budgetAmountCents: 1200,
                            trend: 'neutral',
                            projectedOverBudget: false,
                            confidence: 'low',
                            backtestMape: 18,
                            strategyExplanation: '',
                            samplePeriods: 3,
                        },
                    ],
                    forecastMonthsHistory: 3,
                    forecastRiskSummary: { lowConfidenceCount: 1, overBudgetCount: 1 },
                    getForecastConfidenceLabel: (confidence?: string | null) => confidence ?? 'none',
                    getForecastConfidenceClass: () => 'text-medium-emphasis',
                })
            });
            app.component('VIcon', vuetifyLikeIconStub);
            app.component('VTable', tableStub);
            app.component('VChip', passThroughStub);
            app.component('VTooltip', passThroughStub);
            app.component('VProgressCircular', passThroughStub);
            app.component('VEmptyState', passThroughStub);
            app.component('VSkeletonLoader', passThroughStub);
            return renderToString(app);
        };

        const expectations: Array<{ locale: string; labels: [string, string, string] }> = [
            { locale: 'en', labels: ['Increasing', 'Decreasing', 'Stable'] },
            { locale: 'zh-Hans', labels: ['上升', '下降', '持平'] },
            { locale: 'zh-Hant', labels: ['上升', '下降', '持平'] },
            { locale: 'ja', labels: ['Increasing', 'Decreasing', 'Stable'] },
        ];

        for (const { locale, labels } of expectations) {
            const html = await renderForLocale(locale);
            const trendCells = [...html.matchAll(/<td[^>]*class="[^"]*text-center[^"]*"[^>]*>([\s\S]*?)<\/td>/g)].map(match => match[1]!);
            expect(trendCells).toHaveLength(3);

            trendCells.forEach((cellHtml, index) => {
                expect(cellHtml).toContain('aria-hidden="true"');
                expect(cellHtml).toContain('class="d-sr-only"');
                const accessibleText = stripAriaHiddenElements(cellHtml).replace(/<[^>]+>/g, '').trim();
                expect(accessibleText).toBe(labels[index]);
                expect(accessibleText).not.toMatch(/^[+\-0]$/);
            });
        }
    });

    test('desktop import preview provides filtered empty recovery and truncation tooltips', () => {
        const source = readWebSource('src/views/desktop/transactions/import/tabs/ImportTransactionCheckDataTab.vue');

        expect(source).toContain('<template #no-data>');
        expect(source).toContain('hasActivePreviewFilters');
        expect(source).toContain('clearAllPreviewFilters');
        expect(source).toContain('import-preview-filtered-empty');
        expect(source).toContain('import-preview-clear-filters');
        expect(source).toContain('import-preview-cell-text--counterparty');
        expect(source).toContain('import-preview-cell-text--payment');
        expect(source).toContain('import-preview-cell-text--comment');
    });

    test('budget list, forecast panel, and statistics keep accessible focus, tabular numbers, and theme tokens', () => {
        const budgetTable = readWebSource('src/views/desktop/budgets/components/BudgetListTable.vue');
        const forecastPanel = readWebSource('src/views/desktop/budgets/components/BudgetForecastPanel.vue');
        const mobileBudgetTools = readWebSource('src/views/mobile/budgets/BudgetTools.vue');
        const desktopStatTpl = readWebSource('src/views/desktop/statistics/transaction/TransactionPage.template.html');
        const desktopStatCss = readWebSource('src/views/desktop/statistics/transaction/TransactionPage.css');
        const mobileStat = readWebSource('src/views/mobile/statistics/TransactionPage.vue');

        expect(budgetTable).toContain('.budget-list-row:focus-within .budget-row-actions');
        expect(budgetTable).toContain('bg-color="on-surface"');
        expect(budgetTable).not.toContain("#444444");
        expect(budgetTable).toContain(':aria-label="tt(\'Edit\')"');

        expect(forecastPanel).toContain('budget-forecast-category-name text-truncate');
        expect(forecastPanel).toContain('<span class="d-sr-only">{{ getForecastTrendLabel(forecast.trend) }}</span>');
        expect(forecastPanel).not.toContain(':aria-label="`${tt(\'Trend\')}: +`"');

        expect(mobileBudgetTools).toContain("<f7-list-item :title=\"tt('No forecast data')\" />");
        expect(mobileBudgetTools).toContain("<f7-list-item :title=\"tt('No budget history')\" />");

        expect(desktopStatTpl).toContain('bg-color="on-surface"');
        expect(desktopStatTpl).toContain('statistics-item-name text-truncate');
        expect(desktopStatCss).toContain('font-variant-numeric: tabular-nums');
        expect(mobileStat).toContain('font-variant-numeric: tabular-nums');
    });
});
