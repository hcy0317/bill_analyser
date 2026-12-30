import { describe, expect, test } from '@jest/globals';

import { BudgetForecastStrategy, BudgetPeriodType, BudgetType } from '@/models/budget.ts';
import {
    buildBudgetExecutionQuery,
    buildBudgetForecastQuery,
    buildBudgetHistoryQuery,
    buildBudgetListQuery,
    mapBudgetRequestToRest,
    mapImportedBudgetToRest,
    mapRestBudgetToFrontend,
    mapRestExecutionToFrontend,
    mapRestForecastToFrontend,
    mapRestHistoryToFrontend
} from '@/lib/services/budget.ts';

describe('budget service adapter fallback behavior', () => {
    test('omits absent query fields while preserving meaningful zero and boolean values', () => {
        expect(buildBudgetExecutionQuery({
            type: 0,
            periodType: '',
            year: 0,
            month: 0,
            quarter: 0,
            startDate: '',
            endDate: ''
        })).toBe('?currency_contract=1&budget_type=0&year=0&month=0&quarter=0');
        expect(buildBudgetListQuery()).toBe('');
        expect(buildBudgetListQuery({ type: 0, periodType: '', enabled: true, category: '' }))
            .toBe('?budget_type=0&enabled=true');
        expect(buildBudgetHistoryQuery({ accountIds: [], tagIds: [] })).toBe('?currency_contract=1');
        expect(buildBudgetForecastQuery({ monthsHistory: 0 })).toBe('?months_history=0');
        expect(buildBudgetForecastQuery()).toBe('');
    });

    test('maps empty, camel-case, and malformed budget values without inventing minor units', () => {
        expect(mapRestBudgetToFrontend(null, BudgetType.Investment)).toEqual(expect.objectContaining({
            id: '',
            name: '',
            periodType: BudgetPeriodType.Monthly,
            amountCents: 0,
            type: BudgetType.Investment,
            enabled: true
        }));

        expect(mapRestBudgetToFrontend({
            id: 0,
            currency: 'CNY',
            name: 'Camel',
            subCategory: 'Sub',
            categoryId: 'cat-camel',
            periodType: BudgetPeriodType.Yearly,
            amountCents: Number.MAX_SAFE_INTEGER,
            startDate: '2026-01-01',
            endDate: '2026-12-31',
            alertThreshold: 0,
            enabled: false,
            type: BudgetType.Investment,
            createdAt: 'created-camel',
            updatedAt: 'updated-camel',
            spentAmountCents: -1,
            remainingAmountCents: 1,
            executionRate: 0,
            categoryName: 'Category camel',
            categoryIcon: 'icon-camel',
            categoryColor: '#123456'
        })).toEqual(expect.objectContaining({
            id: '0',
            subCategory: 'Sub',
            categoryId: 'cat-camel',
            amountCents: Number.MAX_SAFE_INTEGER,
            spentAmountCents: -1,
            remainingAmountCents: 1,
            alertThreshold: 0,
            enabled: false
        }));

        expect(mapRestBudgetToFrontend({ amount_cents: '9007199254740992' }).amountCents).toBe(0);
        expect(mapRestBudgetToFrontend({ amount_cents: {} }).amountCents).toBe(0);
    });

    test('maps sparse execution and forecast responses through every supported fallback shape', () => {
        expect(mapRestExecutionToFrontend(null)).toEqual(expect.objectContaining({
            totalBudgetCents: null,
            totalSpentCents: null,
            totalExecutionRate: null,
            categories: [],
            periodStart: '',
            periodEnd: ''
        }));

        const execution = mapRestExecutionToFrontend({
            summary: { totalBudgetCents: 500, totalSpentCents: 100 },
            items: [{
                id: 0,
                category_id: '',
                category_info: {},
                category: 'Food',
                budgetAmountCents: 500,
                spentAmountCents: 100,
                remainingAmountCents: 400,
                execution_rate: 20,
                alert_threshold: 80
            }],
            periodStart: 'start-camel',
            periodEnd: 'end-camel'
        });
        expect(execution.categories[0]).toEqual(expect.objectContaining({
            budgetId: '0',
            categoryName: 'Food',
            isOverBudget: null,
            alertTriggered: null
        }));

        const forecast = mapRestForecastToFrontend({
            items: [
                {
                    categoryId: 'direct',
                    categoryName: 'Direct',
                    currency: 'CNY',
                    forecastAmountCents: 300,
                    averageAmountCents: 200,
                    currentSpentCents: 100,
                    budgetAmountCents: 500,
                    projectedOverBudget: false,
                    periods: null
                },
                {
                    currency: 'CNY',
                    current_spent_cents: 101,
                    projected_total_cents: 0,
                    periods: [{ period: 'p1', amountCents: 7 }]
                },
                {
                    currency: 'CNY',
                    periods: [{ period: 'p2', amount_cents: 8 }]
                },
                { currency: 'CNY', totalAmountCents: 9 },
                { currency: 'CNY', total_amount_cents: 10 },
                { currency: 'CNY', forecastAmountCents: 500, budgetAmountCents: 400 }
            ],
            periodStart: 'camel-start',
            periodEnd: 'camel-end',
            daysRemaining: 0,
            daysElapsed: 0,
            summary: {
                currency: 'CNY',
                totalForecastCents: 800,
                forecastStrategy: BudgetForecastStrategy.MovingAverage,
                historyPeriods: 0,
                avgBacktestMape: 0
            }
        });

        expect(forecast.forecasts.map((item: { currentSpentCents: number | null }) => item.currentSpentCents))
            .toEqual([100, 101, 8, 9, 10, null]);
        expect(forecast.forecasts[5]?.projectedOverBudget).toBe(true);
        expect(forecast.forecasts[1]?.projectedOverBudget).toBeNull();
        expect(forecast.forecasts[0]).toEqual(expect.objectContaining({
            categoryId: 'direct',
            categoryName: 'Direct',
            currency: 'CNY',
            complete: true,
            projectedOverBudget: false,
            trend: 'stable',
            confidence: 'low',
            periods: []
        }));
        expect(forecast).toEqual(expect.objectContaining({
            currency: 'CNY',
            complete: true,
            totalForecastCents: 800,
            forecastStrategy: BudgetForecastStrategy.MovingAverage,
            historyPeriods: 0,
            avgBacktestMape: 0
        }));
        expect(mapRestForecastToFrontend(null)).toEqual(expect.objectContaining({
            forecasts: [],
            forecastStrategy: BudgetForecastStrategy.HistoricalAverage
        }));
        expect(mapRestForecastToFrontend({
            summary: { currency: null, complete: true, total_forecast_cents: 0 },
            items: []
        })).toEqual(expect.objectContaining({
            currency: null,
            complete: true,
            totalForecastCents: 0,
            forecasts: []
        }));
    });

    test('maps history and mutation payload defaults from both naming conventions', () => {
        expect(mapRestHistoryToFrontend(null)).toEqual({
            items: [],
            count: 0,
            periodStart: '',
            periodEnd: ''
        });

        const history = mapRestHistoryToFrontend({
            items: [{
                id: 0,
                budgetId: 0,
                budgetType: null,
                subCategory: 'sub',
                periodType: BudgetPeriodType.Quarterly,
                periodStart: 'start',
                periodEnd: 'end',
                budgetAmountCents: 1,
                spentAmountCents: 2,
                remainingAmountCents: -1,
                executionRate: 200,
                filterSummary: 'filter',
                calculatedAt: 'calculated',
                alertThreshold: 0,
                enabled: false
            }],
            summary: { count: 0, periodStart: 'summary-start', periodEnd: 'summary-end' }
        });
        expect(history.items[0]).toEqual(expect.objectContaining({
            id: '0',
            budgetId: '0',
            subCategory: 'sub',
            alertThreshold: 0,
            enabled: false
        }));

        expect(mapBudgetRequestToRest(null)).toEqual(expect.objectContaining({
            name: '',
            category: '',
            amount_cents: 0,
            period_type: BudgetPeriodType.Monthly
        }));
        expect(mapBudgetRequestToRest({
            subCategory: 'camel-sub',
            periodType: BudgetPeriodType.Yearly,
            amountCents: -5,
            alertThreshold: 0,
            enabled: false
        })).toEqual(expect.objectContaining({
            sub_category: 'camel-sub',
            period_type: BudgetPeriodType.Yearly,
            amount_cents: -5,
            alert_threshold: 0,
            enabled: false
        }));

        expect(mapImportedBudgetToRest(null)).toEqual(expect.objectContaining({
            amount_cents: null,
            period_type: BudgetPeriodType.Monthly,
            enabled: true
        }));
        expect(mapImportedBudgetToRest({})).toEqual(expect.objectContaining({
            amount_cents: null
        }));
        expect(mapImportedBudgetToRest({ amountCents: 0 })).toEqual(expect.objectContaining({
            amount_cents: 0
        }));
        expect(mapImportedBudgetToRest({ amount_cents: '0' })).toEqual(expect.objectContaining({
            amount_cents: 0
        }));
        expect(mapImportedBudgetToRest({ amount_cents: null })).toEqual(expect.objectContaining({
            amount_cents: null
        }));
        expect(mapImportedBudgetToRest({ amount_cents: 12.34 })).toEqual(expect.objectContaining({
            amount_cents: null
        }));
        expect(mapImportedBudgetToRest({ amount_cents: '12.34' })).toEqual(expect.objectContaining({
            amount_cents: null
        }));
        expect(mapImportedBudgetToRest({ amount_cents: 'abc' })).toEqual(expect.objectContaining({
            amount_cents: null
        }));
        expect(mapImportedBudgetToRest({ amount_cents: true })).toEqual(expect.objectContaining({
            amount_cents: null
        }));
        expect(mapImportedBudgetToRest({
            subCategory: 'camel-sub',
            periodType: BudgetPeriodType.Yearly,
            amountCents: 5,
            startDate: 'camel-start',
            endDate: 'camel-end',
            alertThreshold: 0,
            enabled: false
        })).toEqual(expect.objectContaining({
            sub_category: 'camel-sub',
            period_type: BudgetPeriodType.Yearly,
            amount_cents: 5,
            start_date: 'camel-start',
            end_date: 'camel-end',
            alert_threshold: 0,
            enabled: false
        }));
    });
});
