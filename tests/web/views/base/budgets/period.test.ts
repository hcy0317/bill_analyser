import { describe, expect, test } from '@jest/globals';

import { Budget, BudgetPeriodType, BudgetType, type BudgetForecastItem } from '@/models/budget.ts';
import {
    budgetIntersectsPeriod,
    budgetPeriodRequest,
    buildCopyPreviousPeriodPreview,
    findCascadeDeletedChildBudgets,
    formatBudgetImportResult,
    formatLocalBudgetDateFromMs,
    intersectBudgetDrilldownDateRange,
    localBudgetDate,
    parseLocalBudgetDateMs,
    previousBudgetPeriodRequest,
    resolvePeriodDateRange,
    shiftBudgetDateToNextPeriod
} from '@/views/base/budgets/period.ts';
import { filterAndSortForecasts, summarizeForecastRisks } from '@/views/desktop/budgets/forecastDisplay.ts';
import { isDateInRange } from '@/views/desktop/budgets/list/budgetAmountFilters.ts';

function makeBudget(overrides: Partial<Budget> = {}): Budget {
    return Object.assign(new Budget(), {
        id: '1',
        name: 'Food',
        category: 'Food',
        subCategory: '',
        periodType: BudgetPeriodType.Monthly,
        amountCents: 10_000,
        currency: 'CNY',
        startDate: '2026-03-01',
        endDate: '2026-03-31',
        alertThreshold: 80,
        enabled: true,
        type: BudgetType.Expense,
        ...overrides
    });
}

describe('budget period local-calendar, drilldown, cascade, and copy-previous helpers', () => {
    test('parseLocalBudgetDateMs and formatLocalBudgetDateFromMs round-trip without UTC shift', () => {
        const ms = parseLocalBudgetDateMs('2026-04-01');
        expect(ms).toBe(new Date(2026, 3, 1, 0, 0, 0, 0).getTime());
        expect(formatLocalBudgetDateFromMs(ms)).toBe('2026-04-01');
        expect(parseLocalBudgetDateMs('')).toBe(0);
        expect(parseLocalBudgetDateMs('not-a-date')).toBe(0);
        expect(parseLocalBudgetDateMs('0000-01-01')).toBe(0);
        expect(parseLocalBudgetDateMs('2026-02-30')).toBe(0);
        expect(formatLocalBudgetDateFromMs(0)).toBe('');
        expect(formatLocalBudgetDateFromMs(-100)).toBe('');
        expect(formatLocalBudgetDateFromMs(Number.NaN)).toBe('');
        expect(localBudgetDate(new Date(2026, 11, 25))).toBe('2026-12-25');
    });

    test('resolvePeriodDateRange resolves all bounded period shapes and returns null for unbounded/invalid', () => {
        expect(resolvePeriodDateRange({ startDate: '2026-01-05', endDate: '2026-01-15' })).toEqual({
            startDate: '2026-01-05',
            endDate: '2026-01-15'
        });
        expect(resolvePeriodDateRange({ periodType: BudgetPeriodType.Monthly, year: 2026, month: 2 })).toEqual({
            startDate: '2026-02-01',
            endDate: '2026-02-28'
        });
        expect(resolvePeriodDateRange({ periodType: BudgetPeriodType.Quarterly, year: 2026, quarter: 2 })).toEqual({
            startDate: '2026-04-01',
            endDate: '2026-06-30'
        });
        expect(resolvePeriodDateRange({ periodType: BudgetPeriodType.Quarterly, year: 2026, quarter: 5 })).toBeNull();
        expect(resolvePeriodDateRange({ periodType: BudgetPeriodType.Yearly, year: 2026 })).toEqual({
            startDate: '2026-01-01',
            endDate: '2026-12-31'
        });
        expect(resolvePeriodDateRange({ periodType: BudgetPeriodType.Weekly, startDate: '2026-04-08' })).toEqual({
            startDate: '2026-04-06',
            endDate: '2026-04-12'
        });
        expect(resolvePeriodDateRange({ periodType: BudgetPeriodType.Daily, startDate: '2026-04-08' })).toEqual({
            startDate: '2026-04-08',
            endDate: '2026-04-08'
        });
        expect(resolvePeriodDateRange({ periodType: BudgetPeriodType.Monthly, year: 2026, month: 99 })).toBeNull();
        expect(resolvePeriodDateRange({ periodType: BudgetPeriodType.Monthly })).toBeNull();
    });

    test('intersectBudgetDrilldownDateRange handles clamped, open-ended, partial, and non-overlapping ranges', () => {
        const aprilScope = { periodType: BudgetPeriodType.Monthly, year: 2026, month: 4 };
        expect(intersectBudgetDrilldownDateRange({ startDate: '2026-01-01', endDate: '2026-12-31' }, aprilScope)).toEqual({
            startDate: '2026-04-01',
            endDate: '2026-04-30'
        });
        expect(intersectBudgetDrilldownDateRange({ startDate: '2026-04-10', endDate: '2026-04-20' }, aprilScope)).toEqual({
            startDate: '2026-04-10',
            endDate: '2026-04-20'
        });
        expect(intersectBudgetDrilldownDateRange({ startDate: '2026-01-01', endDate: '' }, aprilScope)).toEqual({
            startDate: '2026-04-01',
            endDate: '2026-04-30'
        });
        expect(intersectBudgetDrilldownDateRange({ startDate: '2026-01-01', endDate: '2026-01-31' }, aprilScope)).toBeNull();
        expect(intersectBudgetDrilldownDateRange(null, { periodType: BudgetPeriodType.Monthly })).toBeNull();
        expect(budgetIntersectsPeriod({ startDate: '2026-04-01', endDate: '2026-04-30' }, budgetPeriodRequest(BudgetPeriodType.Monthly, '2026-04-15'))).toBe(true);
    });

    test('previousBudgetPeriodRequest handles Jan->Dec, Q1->Q4, Year, Weekly, Daily, and invalid scopes', () => {
        expect(previousBudgetPeriodRequest({ periodType: BudgetPeriodType.Monthly, year: 2026, month: 1, type: BudgetType.Expense })).toEqual(expect.objectContaining({
            periodType: BudgetPeriodType.Monthly, year: 2025, month: 12, startDate: '2025-12-01', endDate: '2025-12-31', type: BudgetType.Expense
        }));
        expect(previousBudgetPeriodRequest({ periodType: BudgetPeriodType.Monthly, year: 2026, month: 5 })).toEqual(expect.objectContaining({
            year: 2026, month: 4, startDate: '2026-04-01', endDate: '2026-04-30'
        }));
        expect(previousBudgetPeriodRequest({ periodType: BudgetPeriodType.Quarterly, year: 2026, quarter: 1 })).toEqual(expect.objectContaining({
            year: 2025, quarter: 4, startDate: '2025-10-01', endDate: '2025-12-31'
        }));
        expect(previousBudgetPeriodRequest({ periodType: BudgetPeriodType.Quarterly, year: 2026, quarter: 3 })).toEqual(expect.objectContaining({
            year: 2026, quarter: 2, startDate: '2026-04-01', endDate: '2026-06-30'
        }));
        expect(previousBudgetPeriodRequest({ periodType: BudgetPeriodType.Yearly, year: 2026 })).toEqual(expect.objectContaining({
            year: 2025, startDate: '2025-01-01', endDate: '2025-12-31'
        }));
        expect(previousBudgetPeriodRequest({ periodType: BudgetPeriodType.Weekly, startDate: '2026-04-06', endDate: '2026-04-12' })).toEqual(expect.objectContaining({
            startDate: '2026-03-30', endDate: '2026-04-05'
        }));
        expect(previousBudgetPeriodRequest({ periodType: BudgetPeriodType.Daily, startDate: '2026-04-01', endDate: '2026-04-01' })).toEqual(expect.objectContaining({
            startDate: '2026-03-31', endDate: '2026-03-31'
        }));
        expect(previousBudgetPeriodRequest({ periodType: BudgetPeriodType.Yearly, year: 1 })).toBeNull();
        expect(previousBudgetPeriodRequest({ periodType: BudgetPeriodType.Monthly, year: 1, month: 1 })).toBeNull();
        expect(previousBudgetPeriodRequest({ periodType: BudgetPeriodType.Quarterly, year: 1, quarter: 1 })).toBeNull();
        expect(previousBudgetPeriodRequest({})).toBeNull();
        expect(previousBudgetPeriodRequest({ periodType: BudgetPeriodType.Monthly })).toBeNull();
        expect(previousBudgetPeriodRequest({ periodType: 'unknown' as BudgetPeriodType, startDate: '2026-04-01', endDate: '2026-04-30' })).toBeNull();
        expect(previousBudgetPeriodRequest({ periodType: BudgetPeriodType.Daily, startDate: 'bad', endDate: 'bad' })).toBeNull();
    });

    test('findCascadeDeletedChildBudgets matches same category/periodType/startDate/currency only for primary budgets', () => {
        const primary = makeBudget({ id: 'p1', category: 'Food', subCategory: '', startDate: '2026-04-01', currency: 'CNY' });
        const matchingChild = makeBudget({ id: 'c1', category: 'Food', subCategory: 'Dining', startDate: '2026-04-01', currency: 'CNY' });
        const diffCurrency = makeBudget({ id: 'c2', category: 'Food', subCategory: 'Coffee', startDate: '2026-04-01', currency: 'USD' });
        const diffDate = makeBudget({ id: 'c3', category: 'Food', subCategory: 'Snacks', startDate: '2026-03-01', currency: 'CNY' });
        expect(findCascadeDeletedChildBudgets(primary, [primary, matchingChild, diffCurrency, diffDate]).map(b => b.id)).toEqual(['c1']);
        expect(findCascadeDeletedChildBudgets(matchingChild, [primary, matchingChild])).toEqual([]);
        expect(findCascadeDeletedChildBudgets(primary, undefined as unknown as Budget[])).toEqual([]);
    });

    test('buildCopyPreviousPeriodPreview excludes auto-derived rollups, shifts dates, and deduplicates existing keys', () => {
        const currentScope = { periodType: BudgetPeriodType.Monthly, year: 2026, month: 4 };
        const allBudgets = [
            // Auto-derived rollup with sub-budgets -> excluded
            makeBudget({ id: 'p-food', category: 'Food', subCategory: '', autoDerived: true, amountCents: 30_000 }),
            makeBudget({ id: 'c-dining', category: 'Food', subCategory: 'Dining', amountCents: 20_000 }),
            makeBudget({ id: 'c-coffee', category: 'Food', subCategory: 'Coffee', amountCents: 10_000, endDate: '' }),
            // Duplicate in source -> deduplicated
            makeBudget({ id: 'c-dining-dup', category: 'Food', subCategory: 'Dining', amountCents: 20_000 }),
            // Already exists in April -> counted as skippedExistingCount
            makeBudget({ id: 'm-transit', category: 'Transit', subCategory: '', amountCents: 5_000 }),
            makeBudget({ id: 'a-transit', category: 'Transit', subCategory: '', startDate: '2026-04-01', endDate: '2026-04-30', amountCents: 5_000 }),
            // Different budget type -> excluded
            makeBudget({ id: 'm-inv', category: 'Fund', type: BudgetType.Investment, amountCents: 50_000 }),
        ];

        const preview = buildCopyPreviousPeriodPreview(allBudgets, currentScope, BudgetType.Expense);
        expect(preview.sourcePeriod).toEqual({ periodType: BudgetPeriodType.Monthly, startDate: '2026-03-01', endDate: '2026-03-31' });
        expect(preview.targetPeriod).toEqual({ periodType: BudgetPeriodType.Monthly, startDate: '2026-04-01', endDate: '2026-04-30' });
        expect(preview.skippedExistingCount).toBe(1);
        expect(preview.candidates).toEqual([
            expect.objectContaining({ category: 'Food', subCategory: 'Dining', startDate: '2026-04-01', endDate: '2026-04-30', amountCents: 20_000 }),
            expect.objectContaining({ category: 'Food', subCategory: 'Coffee', startDate: '2026-04-01', endDate: '', amountCents: 10_000 })
        ]);

        expect(buildCopyPreviousPeriodPreview(allBudgets, { periodType: BudgetPeriodType.Monthly })).toEqual({
            sourcePeriod: null, targetPeriod: null, candidates: [], skippedExistingCount: 0
        });
    });

    test('filterAndSortForecasts sorts nullable projectedTotalCents with nulls last and risk summary ignores null', () => {
        const items: BudgetForecastItem[] = [
            { categoryId: '1', categoryName: 'NullRow', currency: null, complete: false, unknownCount: 1, historicalAverageCents: null, currentSpentCents: null, projectedTotalCents: null, budgetAmountCents: null, projectedOverBudget: null, trend: 'stable', confidence: 'low' },
            { categoryId: '2', categoryName: 'Low', currency: 'CNY', complete: true, unknownCount: 0, historicalAverageCents: 100, currentSpentCents: 100, projectedTotalCents: 200, budgetAmountCents: 500, projectedOverBudget: false, trend: 'stable', confidence: 'high' },
            { categoryId: '3', categoryName: 'High', currency: 'CNY', complete: true, unknownCount: 0, historicalAverageCents: 400, currentSpentCents: 450, projectedTotalCents: 900, budgetAmountCents: 500, projectedOverBudget: true, trend: 'up', confidence: 'medium' },
        ];
        const sorted = filterAndSortForecasts(items, { sortBy: 'projected_total' });
        expect(sorted.map(i => i.categoryName)).toEqual(['High', 'Low', 'NullRow']);
        expect(summarizeForecastRisks(items, sorted.length)).toEqual({
            totalCount: 3, lowConfidenceCount: 1, overBudgetCount: 1, filteredCount: 3
        });
    });

    test('shiftBudgetDateToNextPeriod preserves offsets and clamps month-end and leap dates locally', () => {
        expect(shiftBudgetDateToNextPeriod('2026-01-31', BudgetPeriodType.Monthly)).toBe('2026-02-28');
        expect(shiftBudgetDateToNextPeriod('2028-01-31', BudgetPeriodType.Monthly)).toBe('2028-02-29');
        expect(shiftBudgetDateToNextPeriod('2026-01-15', BudgetPeriodType.Monthly)).toBe('2026-02-15');
        expect(shiftBudgetDateToNextPeriod('2025-12-31', BudgetPeriodType.Monthly)).toBe('2026-01-31');
        expect(shiftBudgetDateToNextPeriod('2026-01-31', BudgetPeriodType.Quarterly)).toBe('2026-04-30');
        expect(shiftBudgetDateToNextPeriod('2028-02-29', BudgetPeriodType.Yearly)).toBe('2029-02-28');
        expect(shiftBudgetDateToNextPeriod('2026-01-05', BudgetPeriodType.Weekly)).toBe('2026-01-12');
        expect(shiftBudgetDateToNextPeriod('2026-01-31', BudgetPeriodType.Daily)).toBe('2026-02-01');
        expect(shiftBudgetDateToNextPeriod('not-a-date', BudgetPeriodType.Monthly)).toBe('not-a-date');
        expect(shiftBudgetDateToNextPeriod('2026-01-15', 'unknown' as BudgetPeriodType)).toBe('2026-01-15');
    });

    test('buildCopyPreviousPeriodPreview shifts exact offsets, clamps month-ends, scopes rollup keys by startDate, skips mid-period duplicates, and keeps blank remarks', () => {
        const febPreview = buildCopyPreviousPeriodPreview([
            makeBudget({ id: 'jan-1', name: '', category: 'Food', subCategory: '', startDate: '2026-01-01', endDate: '2026-01-31', amountCents: 10_000 }),
            makeBudget({ id: 'jan-15', name: undefined as unknown as string, category: 'Food', subCategory: '', startDate: '2026-01-15', endDate: '2026-01-25', amountCents: 5_000 }),
            // Sub-budget on 2026-01-15 must NOT suppress the primary budget on 2026-01-01, only the primary on 2026-01-15
            makeBudget({ id: 'jan-15-sub', name: 'Lunch', category: 'Food', subCategory: 'Dining', startDate: '2026-01-15', endDate: '2026-01-25', amountCents: 3_000 }),
            // Same category distinct startDates (no sub-budgets) stay distinct
            makeBudget({ id: 'jan-31', name: '', category: 'Rent', subCategory: '', startDate: '2026-01-31', endDate: '2026-01-31', amountCents: 20_000 }),
            makeBudget({ id: 'jan-10', name: '', category: 'Transit', subCategory: '', startDate: '2026-01-01', endDate: '2026-01-31', amountCents: 2_000 }),
            makeBudget({ id: 'jan-15-t', name: '', category: 'Transit', subCategory: '', startDate: '2026-01-15', endDate: '2026-01-20', amountCents: 1_500 }),
            // Already exists on 2026-02-15 -> must be skipped
            makeBudget({ id: 'feb-15-existing', name: '', category: 'Transit', subCategory: '', startDate: '2026-02-15', endDate: '2026-02-20', amountCents: 1_500 }),
        ], { periodType: BudgetPeriodType.Monthly, year: 2026, month: 2 }, BudgetType.Expense);

        expect(febPreview.skippedExistingCount).toBe(1);
        expect(febPreview.candidates).toEqual([
            expect.objectContaining({ category: 'Food', subCategory: '', name: '', startDate: '2026-02-01', endDate: '2026-02-28' }),
            expect.objectContaining({ category: 'Food', subCategory: 'Dining', name: 'Lunch', startDate: '2026-02-15', endDate: '2026-02-25' }),
            expect.objectContaining({ category: 'Rent', subCategory: '', name: '', startDate: '2026-02-28', endDate: '2026-02-28' }),
            expect.objectContaining({ category: 'Transit', subCategory: '', name: '', startDate: '2026-02-01', endDate: '2026-02-28' }),
        ]);

        // Leap year 2028-01-31 -> 2028-02-29 and Feb full-period end 2026-02-28 -> Mar 2026-03-31
        const leapPreview = buildCopyPreviousPeriodPreview([
            makeBudget({ id: 'leap-jan-31', name: '', category: 'Rent', startDate: '2028-01-31', endDate: '2028-01-31' }),
        ], { periodType: BudgetPeriodType.Monthly, year: 2028, month: 2 }, BudgetType.Expense);
        expect(leapPreview.candidates).toEqual([
            expect.objectContaining({ category: 'Rent', name: '', startDate: '2028-02-29', endDate: '2028-02-29' }),
        ]);

        const marPreview = buildCopyPreviousPeriodPreview([
            makeBudget({ id: 'feb-full', name: '', category: 'Utilities', startDate: '2026-02-01', endDate: '2026-02-28' }),
        ], { periodType: BudgetPeriodType.Monthly, year: 2026, month: 3 }, BudgetType.Expense);
        expect(marPreview.candidates).toEqual([
            expect.objectContaining({ category: 'Utilities', startDate: '2026-03-01', endDate: '2026-03-31' }),
        ]);
    });

    test('formatBudgetImportResult reports row failures and first error detail alongside skipped counts', () => {
        const tt = (key: string, params?: Record<string, unknown>) => params ? `${key}:${JSON.stringify(params)}` : key;
        expect(formatBudgetImportResult({ importedCount: 2, updatedCount: 1 }, tt)).toEqual({
            isError: false,
            message: expect.stringContaining('Imported {imported} budgets, updated {updated} budgets')
        });
        expect(formatBudgetImportResult({ importedCount: 2, updatedCount: 0, skippedCount: 1 }, tt)).toEqual({
            isError: false,
            message: expect.stringContaining('skipped {skipped}')
        });
        expect(formatBudgetImportResult({ importedCount: 1, updatedCount: 0, failedCount: 2, errors: ['  ', 'Row 2: invalid amount'] }, tt)).toEqual({
            isError: true,
            message: expect.stringContaining('failed {failed} budgets:{"imported":1,"updated":0,"failed":2}: Row 2: invalid amount')
        });
        expect(formatBudgetImportResult({ importedCount: 1, updatedCount: 0, skippedCount: 1, failedCount: 1, errors: [] }, tt)).toEqual({
            isError: true,
            message: expect.stringContaining('skipped {skipped} budgets, failed {failed} budgets')
        });
    });

    test('isDateInRange uses pure local YYYY-MM-DD overlap and excludes future open-ended budgets', () => {
        const aprilStart = new Date(2026, 3, 1, 0, 0, 0, 0);
        const aprilEnd = new Date(2026, 3, 30, 23, 59, 59, 999);
        expect(isDateInRange(makeBudget({ startDate: '', endDate: '' }), aprilStart, aprilEnd)).toBe(true);
        expect(isDateInRange(makeBudget({ startDate: '2026-04-01', endDate: '' }), aprilStart, aprilEnd)).toBe(true);
        expect(isDateInRange(makeBudget({ startDate: '2026-05-01', endDate: '' }), aprilStart, aprilEnd)).toBe(false);
        expect(isDateInRange(makeBudget({ startDate: '2026-04-30', endDate: '2026-04-30' }), aprilStart, aprilEnd)).toBe(true);
        expect(isDateInRange(makeBudget({ startDate: '2026-03-01', endDate: '2026-03-31' }), aprilStart, aprilEnd)).toBe(false);
        expect(isDateInRange(makeBudget({ startDate: '2026-05-01', endDate: '2026-05-31' }), aprilStart, aprilEnd)).toBe(false);
    });
});
