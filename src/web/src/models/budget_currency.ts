export interface BudgetActualBreakdown {
    readonly complete: boolean;
    readonly currencies: readonly { currency: string; amountCents: number; count: number }[];
    readonly unknownCount: number;
    readonly excludedCount: number;
    readonly comparableSubtotalCents: number | null;
    readonly reason: 'budget_currency_unknown' | 'actual_currency_incomplete' | null;
}

export function budgetCurrency(value: unknown): string | null {
    return typeof value === 'string' && /^[A-Z]{3}$/.test(value) ? value : null;
}

export function nullableBudgetCents(value: unknown): number | null {
    const candidate = typeof value === 'string' && /^[+-]?\d+$/.test(value.trim()) ? Number(value) : value;
    return typeof candidate === 'number' && Number.isSafeInteger(candidate) ? candidate : null;
}

export function nullableBudgetRate(value: unknown): number | null {
    return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

type RawActual = { complete?: unknown; currencies?: unknown; unknown_count?: unknown; excluded_count?: unknown; comparable_subtotal_cents?: unknown; reason?: unknown };

export function normalizeBudgetActual(value: RawActual | null | undefined): BudgetActualBreakdown | undefined {
    if (!value || typeof value !== 'object' || typeof value.complete !== 'boolean') return undefined;
    const currencies: BudgetActualBreakdown['currencies'][number][] = [];
    if (Array.isArray(value.currencies)) {
        for (const item of value.currencies) {
            const currency = budgetCurrency(item?.currency);
            const amountCents = nullableBudgetCents(item?.amount_cents);
            const count = nullableBudgetCents(item?.count);
            if (currency && amountCents !== null && count !== null && count > 0) currencies.push({ currency, amountCents, count });
        }
    }
    return {
        complete: value.complete,
        currencies,
        unknownCount: nullableBudgetCents(value.unknown_count) ?? 0,
        excludedCount: nullableBudgetCents(value.excluded_count) ?? 0,
        comparableSubtotalCents: nullableBudgetCents(value.comparable_subtotal_cents),
        reason: value.reason === 'budget_currency_unknown' || value.reason === 'actual_currency_incomplete' ? value.reason : null
    };
}
