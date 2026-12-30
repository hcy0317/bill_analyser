import { describe, expect, test } from '@jest/globals';

import { Budget } from '@/models/budget.ts';
import { buildBudgetExecutionQuery, mapBudgetRequestToRest, mapImportedBudgetToRest, mapRestExecutionToFrontend, mapRestHistoryToFrontend } from '@/lib/services/budget.ts';
import { applyExecutionData } from '@/stores/budget/execution.ts';
import { comparableBudgetHistoryCurrency, formatBudgetCurrencyAmount, formatBudgetExecutionRate, getBudgetSummaryRate, summarizeBudgetGroup, summarizeBudgetGroups } from '@/views/base/budgets/currencyPresentation.ts';

const actual = { complete: false, currencies: [{ currency: 'USD', amount_cents: 4321, count: 1 }], unknown_count: 2, excluded_count: 3, reason: 'actual_currency_incomplete' };

describe('same-currency budgets', () => {
    test('opts in without dropping account or tag filters', () => {
        const query = new URLSearchParams(buildBudgetExecutionQuery({ accountIds: ['3'], tagIds: ['8'] }));
        expect(query.get('currency_contract')).toBe('1');
        expect(query.get('account_ids')).toBe('3');
        expect(query.get('tag_ids')).toBe('8');
    });

    test('keeps missing metrics separate from genuine zero and preserves original-currency evidence', () => {
        const { categories, totalSpentCents, totalExecutionRate } = mapRestExecutionToFrontend({ summary: { currency: null, complete: false }, items: [
            { id: 1, currency: 'CNY', actual_breakdown: actual, budget_amount_cents: 10000, spent_amount_cents: null, remaining_amount_cents: null, execution_rate: null },
            { id: 2, currency: 'USD', actual_breakdown: { ...actual, complete: true, currencies: [], unknown_count: 0, excluded_count: 0, reason: null }, budget_amount_cents: 5000, spent_amount_cents: 0, remaining_amount_cents: 5000, execution_rate: 0, is_over_budget: false },
            { id: 3, budget_amount_cents: 10000, spent_amount_cents: 9000, remaining_amount_cents: 1000, execution_rate: 90 }
        ] });
        expect([totalSpentCents, totalExecutionRate]).toEqual([null, null]);
        expect(categories[0]).toMatchObject({ currency: 'CNY', spentAmountCents: null, remainingAmountCents: null, executionRate: null, isOverBudget: null, alertTriggered: null, actualBreakdown: { complete: false, unknownCount: 2, excludedCount: 3, currencies: [{ currency: 'USD', amountCents: 4321, count: 1 }] } });
        expect(categories[1]).toMatchObject({ currency: 'USD', spentAmountCents: 0, remainingAmountCents: 5000, executionRate: 0, isOverBudget: false, alertTriggered: false });
        expect(categories[2]).toMatchObject({ currency: null, spentAmountCents: null, remainingAmountCents: null, executionRate: null });
    });

    test('does not reuse another row’s execution or present an unmatched budget as zero', () => {
        const input = mapRestExecutionToFrontend({ items: [{ id: '41', category_id: '9', currency: 'CNY', spent_amount_cents: 5000, remaining_amount_cents: 5000, execution_rate: 50, actual_breakdown: { complete: true } }] });
        const budgets = [Object.assign(new Budget(), { id: '41', categoryId: '9', currency: 'CNY', amountCents: 10000 }), Object.assign(new Budget(), { id: '42', categoryId: '9', currency: 'USD', amountCents: 10000 })];
        applyExecutionData(budgets, input);
        expect(budgets[0]?.spentAmountCents).toBe(5000);
        expect(budgets[1]?.spentAmountCents).toBeNull();
        expect(budgets[1]?.executionRateText).toBe('—');
    });

    test('a missing primary metric cannot be replaced by its child or added to different currencies', () => {
        const eur = Object.assign(new Budget(), { currency: 'EUR', amountCents: 5000, spentAmountCents: 1234 });
        const parent = Object.assign(new Budget(), { currency: 'CNY', amountCents: 30000 });
        const child = Object.assign(new Budget(), { currency: 'CNY', amountCents: 20000, spentAmountCents: 4100 });
        const incomplete = summarizeBudgetGroup([parent], [child]);
        expect(incomplete).toEqual({ currency: 'CNY', totalAmountCents: 30000, totalSpentCents: null });
        expect(getBudgetSummaryRate(incomplete)).toBeNull();
        expect(summarizeBudgetGroup([parent], [eur]).totalAmountCents).toBeNull();
        parent.spentAmountCents = 0;
        const local = summarizeBudgetGroup([parent], [child]);
        expect(getBudgetSummaryRate(local)).toBe(0);
        expect(formatBudgetCurrencyAmount(local.totalSpentCents, local.currency)).toBe('CNY 0.00');
        expect(formatBudgetCurrencyAmount(1234, 'EUR')).toBe('EUR 12.34');
        expect(formatBudgetCurrencyAmount(1234, null)).toBe('—');
        expect(formatBudgetExecutionRate(null)).toBe('—');
        expect(formatBudgetExecutionRate(0)).toBe('0.0%');
        expect(summarizeBudgetGroups([local, summarizeBudgetGroup([], [eur])]).totalSpentCents).toBeNull();
        expect(summarizeBudgetGroups([local, incomplete]).totalSpentCents).toBeNull();
        expect(summarizeBudgetGroups([local, local]).totalAmountCents).toBe(60000);
    });

    test('a chart receives only one established history currency across all its rows', () => {
        const rows = mapRestHistoryToFrontend({ items: [{ currency: 'USD', spent_amount_cents: 0 }, { currency: 'CNY', spent_amount_cents: 3000 }] }).items;
        expect(comparableBudgetHistoryCurrency(rows)).toBeNull();
        expect(comparableBudgetHistoryCurrency(rows.slice(0, 1))).toBe('USD');
        expect(comparableBudgetHistoryCurrency([{ ...rows[0], spentAmountCents: null }])).toBeNull();
        expect(comparableBudgetHistoryCurrency([])).toBeNull();
    });

    test('write adapters round trip an explicit currency and never infer one for a legacy import', () => {
        const budget = new Budget();
        budget.currency = 'USD';
        expect(mapBudgetRequestToRest(budget.toCreateRequest())).toMatchObject({ currency: 'USD' });
        expect(mapImportedBudgetToRest({ currency: 'EUR', amount_cents: 1234 })).toMatchObject({ currency: 'EUR', amount_cents: 1234 });
        expect(mapImportedBudgetToRest({ amount_cents: 1234 })).toMatchObject({ currency: null, end_date: null, amount_cents: 1234 });
        budget.currency = null;
        expect(mapBudgetRequestToRest(budget.toModifyRequest())).toMatchObject({ currency: null, end_date: null });
    });

    test('does not give a missing history snapshot a synthetic amount, balance or rate', () => {
        const result = mapRestHistoryToFrontend({ items: [{ currency: null, spent_amount_cents: null, remaining_amount_cents: null, execution_rate: null }] });
        expect(result.items[0]).toMatchObject({ currency: null, spentAmountCents: null, remainingAmountCents: null, executionRate: null });
    });
});
