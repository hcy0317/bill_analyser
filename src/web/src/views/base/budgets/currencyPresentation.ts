import type { Budget, BudgetHistoryItem } from '@/models/budget.ts';

export interface BudgetCurrencySummary {
    currency: string | null;
    totalAmountCents: number | null;
    totalSpentCents: number | null;
}

export function formatBudgetCurrencyAmount(cents: number | null, currency: string | null | undefined): string {
    return currency && cents !== null ? `${currency} ${(cents / 100).toFixed(2)}` : '—';
}

export function formatBudgetExecutionRate(rate: number | null): string {
    return rate === null ? '—' : `${rate.toFixed(1)}%`;
}

export function summarizeBudgetGroup(primary: readonly Budget[], children: readonly Budget[]): BudgetCurrencySummary {
    const all = [...primary, ...children];
    const currency = all[0]?.currency ?? null;
    if (!currency || all.some(budget => budget.currency !== currency)) {
        return { currency: null, totalAmountCents: null, totalSpentCents: null };
    }
    const selected = primary.length === 1 ? primary : all;
    const sum = (read: (budget: Budget) => number | null): number | null => {
        let total = 0;
        for (const budget of selected) {
            const cents = read(budget);
            if (cents === null || !Number.isSafeInteger(total + cents)) return null;
            total += cents;
        }
        return total;
    };
    return { currency, totalAmountCents: sum(budget => budget.amountCents), totalSpentCents: sum(budget => budget.spentAmountCents) };
}

export function summarizeBudgetGroups(groups: readonly BudgetCurrencySummary[]): BudgetCurrencySummary {
    const currency = groups[0]?.currency ?? null;
    if (!currency || groups.some(group => group.currency !== currency)) {
        return { currency: null, totalAmountCents: null, totalSpentCents: null };
    }
    const sum = (key: 'totalAmountCents' | 'totalSpentCents'): number | null => {
        let total = 0;
        for (const group of groups) {
            const cents = group[key];
            if (cents === null || !Number.isSafeInteger(total + cents)) return null;
            total += cents;
        }
        return total;
    };
    return { currency, totalAmountCents: sum('totalAmountCents'), totalSpentCents: sum('totalSpentCents') };
}

export function getBudgetSummaryRate(summary: BudgetCurrencySummary): number | null {
    const { totalSpentCents, totalAmountCents } = summary;
    return totalSpentCents === null || totalAmountCents === null || totalAmountCents <= 0
        ? null : (totalSpentCents / totalAmountCents) * 100;
}

/** A mixed or incomplete range is allowed as original rows, not as one chart. */
export function comparableBudgetHistoryCurrency(items: readonly BudgetHistoryItem[]): string | null {
    const currency = items[0]?.currency ?? null;
    return currency && items.every(item => item.currency === currency && item.spentAmountCents !== null) ? currency : null;
}
