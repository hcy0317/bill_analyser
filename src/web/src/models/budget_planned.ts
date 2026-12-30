export interface BudgetPlannedCurrency { currency: string | null; remainingAmountCents: number | null; sourceCount: number; unknownCount: number }
export interface BudgetPlannedSource { occurrenceId: number | null; planId: number | null; expectedDate: string; name: string; sourceKind: string; currency: string | null; remainingAmountCents: number | null }
export interface BudgetPlannedBreakdown {
    complete: boolean; reason: string | null; currencies: BudgetPlannedCurrency[]; sources: BudgetPlannedSource[];
    sourceCount: number; unknownCount: number; hasMoreSources: boolean;
}
const object = (value: unknown): Record<string, unknown> => value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : {};
const amount = (value: unknown): number | null => typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : null;
const currency = (value: unknown): string | null => typeof value === 'string' && /^[A-Z]{3}$/.test(value) ? value : null;
const text = (value: unknown): string => typeof value === 'string' ? value : '';

export function normalizeBudgetPlanned(value: unknown): BudgetPlannedBreakdown | undefined {
    if (value === undefined || value === null) return undefined;
    const raw = object(value);
    const currencies = (Array.isArray(raw['currencies']) ? raw['currencies'] : []).map(value => {
        const row = object(value), unit = currency(row['currency']);
        return { currency: unit, remainingAmountCents: unit ? amount(row['remaining_amount_cents']) : null, sourceCount: amount(row['source_count']) ?? 0, unknownCount: amount(row['unknown_count']) ?? 0 };
    });
    const sources = (Array.isArray(raw['sources']) ? raw['sources'] : []).map(value => {
        const row = object(value), unit = currency(row['currency']);
        return { occurrenceId: amount(row['occurrence_id']), planId: amount(row['plan_id']), expectedDate: text(row['expected_date']), name: text(row['name']), sourceKind: text(row['source_kind']), currency: unit, remainingAmountCents: unit ? amount(row['remaining_amount_cents']) : null };
    });
    return { complete: raw['complete'] === true && Array.isArray(raw['currencies']) && currencies.every(row => row.remainingAmountCents !== null) && !(amount(raw['unknown_count']) ?? 0),
        reason: text(raw['reason']) || null, currencies, sources, sourceCount: amount(raw['source_count']) ?? 0, unknownCount: amount(raw['unknown_count']) ?? 0, hasMoreSources: raw['has_more_sources'] === true };
}
