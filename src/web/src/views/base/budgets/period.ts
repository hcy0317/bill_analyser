import { BudgetPeriodType, type Budget, type BudgetHistoryRequest, type BudgetType } from '@/models/budget.ts';

export interface BudgetDateRange {
    readonly startDate: string;
    readonly endDate: string;
}

export interface BudgetPeriodWindow extends BudgetDateRange {
    readonly periodType: BudgetPeriodType;
}

export interface CopyPreviousPeriodCandidate {
    readonly name: string;
    readonly category: string;
    readonly subCategory: string;
    readonly periodType: BudgetPeriodType;
    readonly amountCents: number;
    readonly currency: string | null;
    readonly startDate: string;
    readonly endDate: string;
    readonly alertThreshold: number;
    readonly enabled: boolean;
    readonly type: BudgetType;
}

export interface CopyPreviousPeriodPreview {
    readonly sourcePeriod: BudgetPeriodWindow | null;
    readonly targetPeriod: BudgetPeriodWindow | null;
    readonly candidates: CopyPreviousPeriodCandidate[];
    readonly skippedExistingCount: number;
}

function pad2(value: number): string {
    return String(value).padStart(2, '0');
}

function pad4(value: number): string {
    return String(value).padStart(4, '0');
}

function parseLocalDateParts(dateStr: string): [number, number, number] | null {
    if (!/^\d{4}-\d{2}-\d{2}$/.test(dateStr)) return null;
    const [year, month, day] = dateStr.split('-').map(Number) as [number, number, number];
    if (year < 1) return null;
    const date = new Date(year, month - 1, day);
    date.setFullYear(year, month - 1, day);
    date.setHours(0, 0, 0, 0);
    if (date.getFullYear() !== year || date.getMonth() !== month - 1 || date.getDate() !== day) {
        return null;
    }
    return [year, month, day];
}

function createLocalDate(year: number, month: number, day: number): Date {
    const date = new Date(year, month - 1, day);
    date.setFullYear(year, month - 1, day);
    date.setHours(0, 0, 0, 0);
    return date;
}

function daysInLocalMonth(year: number, month: number): number {
    const lastDay = new Date(year, month, 0);
    lastDay.setFullYear(year, month, 0);
    return lastDay.getDate();
}

function shiftLocalDateDays(dateStr: string, deltaDays: number): string | null {
    const parts = parseLocalDateParts(dateStr);
    if (!parts) return null;
    const [year, month, day] = parts;
    const date = createLocalDate(year, month, day);
    date.setDate(date.getDate() + deltaDays);
    if (date.getFullYear() < 1) return null;
    return localBudgetDate(date);
}

function addLocalMonthsClamped(year: number, month: number, day: number, deltaMonths: number): string {
    const totalMonths = (year * 12) + (month - 1) + deltaMonths;
    const targetYear = Math.floor(totalMonths / 12);
    const targetMonth = (totalMonths % 12) + 1;
    const clampedDay = Math.min(day, daysInLocalMonth(targetYear, targetMonth));
    return localBudgetDate(createLocalDate(targetYear, targetMonth, clampedDay));
}

export function localBudgetDate(date = new Date()): string {
    return `${pad4(date.getFullYear())}-${pad2(date.getMonth() + 1)}-${pad2(date.getDate())}`;
}

/** Parse YYYY-MM-DD as local midnight ms with zero UTC shift; returns 0 on invalid/empty input. */
export function parseLocalBudgetDateMs(dateStr: string): number {
    const trimmed = typeof dateStr === 'string' ? dateStr.trim() : '';
    if (!/^\d{4}-\d{2}-\d{2}$/.test(trimmed)) return 0;
    const [year, month, day] = trimmed.split('-').map(Number) as [number, number, number];
    if (year < 1) return 0;
    const date = new Date(year, month - 1, day);
    date.setFullYear(year, month - 1, day);
    date.setHours(0, 0, 0, 0);
    if (date.getFullYear() !== year || date.getMonth() !== month - 1 || date.getDate() !== day) {
        return 0;
    }
    return date.getTime();
}

/** Format epoch ms as local calendar YYYY-MM-DD (never toISOString). */
export function formatLocalBudgetDateFromMs(ms: number): string {
    if (!Number.isFinite(ms) || ms <= 0) return '';
    return localBudgetDate(new Date(ms));
}

export function budgetIntersectsPeriod(budget: { startDate: string; endDate: string }, scope: BudgetHistoryRequest): boolean {
    return !(budget.startDate && scope.endDate && budget.startDate > scope.endDate)
        && !(budget.endDate && scope.startDate && budget.endDate < scope.startDate);
}

/** Date-only windows match the backend calendar; no transaction timestamp or cash conversion. */
export function budgetPeriodRequest(periodType: BudgetPeriodType, anchor: string): BudgetHistoryRequest {
    const parts = parseLocalDateParts(anchor);
    if (!parts) throw new Error('Invalid budget date');
    const [year, month, day] = parts;
    const start = createLocalDate(year, month, day);
    const end = createLocalDate(year, month, day);
    const quarter = Math.floor((month - 1) / 3) + 1;
    switch (periodType) {
        case BudgetPeriodType.Daily: break;
        case BudgetPeriodType.Weekly:
            start.setDate(start.getDate() - (start.getDay() + 6) % 7);
            end.setFullYear(start.getFullYear(), start.getMonth(), start.getDate() + 6); break;
        case BudgetPeriodType.Monthly:
            start.setDate(1); end.setMonth(month, 0); break;
        case BudgetPeriodType.Quarterly:
            start.setMonth((quarter - 1) * 3, 1); end.setMonth(quarter * 3, 0); break;
        case BudgetPeriodType.Yearly:
            start.setMonth(0, 1); end.setMonth(11, 31); break;
        default: throw new Error('Invalid budget period');
    }
    return { periodType, year, month, quarter, startDate: localBudgetDate(start), endDate: localBudgetDate(end) };
}

/** Shift a local YYYY-MM-DD budget date forward by one period, clamping month-end days in local calendar. */
export function shiftBudgetDateToNextPeriod(dateStr: string, periodType: BudgetPeriodType): string {
    const parts = parseLocalDateParts(dateStr);
    if (!parts) return dateStr;
    const [year, month, day] = parts;
    switch (periodType) {
        case BudgetPeriodType.Monthly:
            return addLocalMonthsClamped(year, month, day, 1);
        case BudgetPeriodType.Quarterly:
            return addLocalMonthsClamped(year, month, day, 3);
        case BudgetPeriodType.Yearly:
            return addLocalMonthsClamped(year, month, day, 12);
        case BudgetPeriodType.Weekly:
            return shiftLocalDateDays(dateStr, 7) ?? dateStr;
        case BudgetPeriodType.Daily:
            return shiftLocalDateDays(dateStr, 1) ?? dateStr;
        default:
            return dateStr;
    }
}

/** Resolve a BudgetHistoryRequest into a concrete [startDate, endDate] range if bounded. */
export function resolvePeriodDateRange(req: BudgetHistoryRequest): BudgetDateRange | null {
    if (req.startDate && req.endDate) {
        return { startDate: req.startDate, endDate: req.endDate };
    }
    try {
        if (req.periodType === BudgetPeriodType.Monthly && req.year && req.month) {
            const resolved = budgetPeriodRequest(BudgetPeriodType.Monthly, `${pad4(req.year)}-${pad2(req.month)}-01`);
            return { startDate: resolved.startDate!, endDate: resolved.endDate! };
        }
        if (req.periodType === BudgetPeriodType.Quarterly && req.year && req.quarter) {
            if (req.quarter < 1 || req.quarter > 4) return null;
            const month = (req.quarter - 1) * 3 + 1;
            const resolved = budgetPeriodRequest(BudgetPeriodType.Quarterly, `${pad4(req.year)}-${pad2(month)}-01`);
            return { startDate: resolved.startDate!, endDate: resolved.endDate! };
        }
        if (req.periodType === BudgetPeriodType.Yearly && req.year) {
            const resolved = budgetPeriodRequest(BudgetPeriodType.Yearly, `${pad4(req.year)}-01-01`);
            return { startDate: resolved.startDate!, endDate: resolved.endDate! };
        }
        if ((req.periodType === BudgetPeriodType.Weekly || req.periodType === BudgetPeriodType.Daily) && req.startDate) {
            const resolved = budgetPeriodRequest(req.periodType, req.startDate);
            return { startDate: resolved.startDate!, endDate: resolved.endDate! };
        }
    } catch {
        return null;
    }
    return null;
}

/** Compute [max(scope.start, budget.start), min(scope.end, budget.end)] safely for drilldown navigation. */
export function intersectBudgetDrilldownDateRange(
    budget: { startDate?: string; endDate?: string } | null,
    scope: BudgetHistoryRequest
): BudgetDateRange | null {
    const scopeRange = resolvePeriodDateRange(scope);
    const scopeStart = scopeRange?.startDate || scope.startDate || '';
    const scopeEnd = scopeRange?.endDate || scope.endDate || '';
    const budgetStart = budget?.startDate || '';
    const budgetEnd = budget?.endDate || '';

    const startDate = scopeStart && budgetStart
        ? (scopeStart > budgetStart ? scopeStart : budgetStart)
        : (scopeStart || budgetStart);
    const endDate = scopeEnd && budgetEnd
        ? (scopeEnd < budgetEnd ? scopeEnd : budgetEnd)
        : (scopeEnd || budgetEnd);

    if (!startDate || !endDate || startDate > endDate) {
        return null;
    }
    return { startDate, endDate };
}

/** Compute the immediately preceding period request for a bounded budget period scope. */
export function previousBudgetPeriodRequest(scope: BudgetHistoryRequest): BudgetHistoryRequest | null {
    const periodType = scope.periodType;
    if (!periodType) return null;
    const currentRange = resolvePeriodDateRange(scope);
    if (!currentRange) return null;

    const typePart = scope.type !== undefined ? { type: scope.type } : {};

    try {
        switch (periodType) {
            case BudgetPeriodType.Monthly: {
                const year = scope.year ?? Number(currentRange.startDate.slice(0, 4));
                const month = scope.month ?? Number(currentRange.startDate.slice(5, 7));
                const prevYear = month === 1 ? year - 1 : year;
                const prevMonth = month === 1 ? 12 : month - 1;
                if (prevYear < 1) return null;
                return { ...budgetPeriodRequest(BudgetPeriodType.Monthly, `${pad4(prevYear)}-${pad2(prevMonth)}-01`), ...typePart };
            }
            case BudgetPeriodType.Quarterly: {
                const year = scope.year ?? Number(currentRange.startDate.slice(0, 4));
                const quarter = scope.quarter ?? (Math.floor((Number(currentRange.startDate.slice(5, 7)) - 1) / 3) + 1);
                const prevYear = quarter === 1 ? year - 1 : year;
                const prevQuarter = quarter === 1 ? 4 : quarter - 1;
                if (prevYear < 1) return null;
                const prevMonth = (prevQuarter - 1) * 3 + 1;
                return { ...budgetPeriodRequest(BudgetPeriodType.Quarterly, `${pad4(prevYear)}-${pad2(prevMonth)}-01`), ...typePart };
            }
            case BudgetPeriodType.Yearly: {
                const year = scope.year ?? Number(currentRange.startDate.slice(0, 4));
                const prevYear = year - 1;
                if (prevYear < 1) return null;
                return { ...budgetPeriodRequest(BudgetPeriodType.Yearly, `${pad4(prevYear)}-01-01`), ...typePart };
            }
            case BudgetPeriodType.Weekly: {
                const prevStart = shiftLocalDateDays(currentRange.startDate, -7);
                if (!prevStart) return null;
                return { ...budgetPeriodRequest(BudgetPeriodType.Weekly, prevStart), ...typePart };
            }
            case BudgetPeriodType.Daily: {
                const prevStart = shiftLocalDateDays(currentRange.startDate, -1);
                if (!prevStart) return null;
                return { ...budgetPeriodRequest(BudgetPeriodType.Daily, prevStart), ...typePart };
            }
            default:
                return null;
        }
    } catch {
        return null;
    }
}

/** Find child sub-category budgets that will be cascade-deleted when deleting a primary budget. */
export function findCascadeDeletedChildBudgets<T extends {
    id: string;
    category: string;
    subCategory?: string;
    periodType: BudgetPeriodType;
    startDate?: string;
    currency?: string | null;
}>(target: T, allBudgets: readonly T[]): T[] {
    if (target.subCategory || !Array.isArray(allBudgets)) {
        return [];
    }
    const targetCurrency = target.currency ?? null;
    const targetStartDate = target.startDate || '';
    return allBudgets.filter(item =>
        item.id !== target.id
        && Boolean(item.subCategory)
        && item.category === target.category
        && item.periodType === target.periodType
        && (item.startDate || '') === targetStartDate
        && (item.currency ?? null) === targetCurrency
    );
}

function budgetCompositeKey(budget: {
    category: string;
    subCategory?: string;
    periodType: BudgetPeriodType;
    startDate?: string;
    currency?: string | null;
}): string {
    return `${budget.category}\0${budget.subCategory || ''}\0${budget.periodType}\0${budget.startDate || ''}\0${budget.currency ?? ''}`;
}

function budgetRollupGroupKey(budget: {
    category: string;
    periodType: BudgetPeriodType;
    startDate?: string;
    currency?: string | null;
}): string {
    return `${budget.category}\0${budget.periodType}\0${budget.startDate || ''}\0${budget.currency ?? ''}`;
}

export interface BudgetImportFeedback {
    readonly isError: boolean;
    readonly message: string;
}

/** Format budget import/copy outcome including failed row counts and first error detail. */
export function formatBudgetImportResult(
    result: {
        importedCount: number;
        updatedCount: number;
        skippedCount?: number;
        failedCount?: number;
        errors?: string[];
    },
    tt: (key: string, params?: Record<string, unknown>) => string
): BudgetImportFeedback {
    const skipped = result.skippedCount ?? 0;
    const failed = result.failedCount ?? 0;
    const firstError = Array.isArray(result.errors)
        ? (result.errors.find(err => typeof err === 'string' && err.trim().length > 0)?.trim() || '')
        : '';

    if (failed > 0) {
        const base = skipped > 0
            ? tt('Imported {imported} budgets, updated {updated} budgets, skipped {skipped} budgets, failed {failed} budgets', {
                imported: result.importedCount,
                updated: result.updatedCount,
                skipped,
                failed
            })
            : tt('Imported {imported} budgets, updated {updated} budgets, failed {failed} budgets', {
                imported: result.importedCount,
                updated: result.updatedCount,
                failed
            });
        return {
            isError: true,
            message: firstError ? `${base}: ${firstError}` : base
        };
    }

    const message = skipped > 0
        ? tt('Imported {imported} budgets, updated {updated} budgets, skipped {skipped} budgets', {
            imported: result.importedCount,
            updated: result.updatedCount,
            skipped
        })
        : tt('Imported {imported} budgets, updated {updated} budgets', {
            imported: result.importedCount,
            updated: result.updatedCount
        });
    return { isError: false, message };
}

/** Build a preview of previous-period budgets eligible to copy into the current period. */
export function buildCopyPreviousPeriodPreview(
    allBudgets: readonly Budget[],
    currentScope: BudgetHistoryRequest,
    budgetType?: BudgetType
): CopyPreviousPeriodPreview {
    const periodType = currentScope.periodType;
    const targetRange = resolvePeriodDateRange(currentScope);
    if (!periodType || !targetRange) {
        return { sourcePeriod: null, targetPeriod: null, candidates: [], skippedExistingCount: 0 };
    }

    const prevScope = previousBudgetPeriodRequest({
        ...currentScope,
        startDate: targetRange.startDate,
        endDate: targetRange.endDate
    });
    if (!prevScope?.startDate || !prevScope?.endDate) {
        return { sourcePeriod: null, targetPeriod: null, candidates: [], skippedExistingCount: 0 };
    }

    const sourcePeriod: BudgetPeriodWindow = {
        periodType,
        startDate: prevScope.startDate,
        endDate: prevScope.endDate
    };
    const targetPeriod: BudgetPeriodWindow = {
        periodType,
        startDate: targetRange.startDate,
        endDate: targetRange.endDate
    };

    const scopedBudgets = (Array.isArray(allBudgets) ? allBudgets : []).filter(budget =>
        budget.periodType === periodType
        && (budgetType === undefined || budget.type === budgetType)
    );

    const existingTargetKeys = new Set<string>(
        scopedBudgets
            .map(budgetCompositeKey)
    );

    const sourceBudgets = scopedBudgets.filter(budget =>
        Boolean(budget.startDate)
        && budget.startDate >= sourcePeriod.startDate
        && budget.startDate <= sourcePeriod.endDate
    );

    const groupsWithSubBudgets = new Set<string>(
        sourceBudgets
            .filter(budget => Boolean(budget.subCategory))
            .map(budgetRollupGroupKey)
    );

    const seenCandidateKeys = new Set<string>();
    const candidates: CopyPreviousPeriodCandidate[] = [];
    let skippedExistingCount = 0;

    for (const budget of sourceBudgets) {
        const groupKey = budgetRollupGroupKey(budget);
        if (budget.autoDerived === true || (!budget.subCategory && groupsWithSubBudgets.has(groupKey))) {
            continue;
        }

        const rawShiftedStart = shiftBudgetDateToNextPeriod(budget.startDate, periodType);
        const shiftedStart = rawShiftedStart < targetPeriod.startDate
            ? targetPeriod.startDate
            : (rawShiftedStart > targetPeriod.endDate ? targetPeriod.endDate : rawShiftedStart);

        let shiftedEnd = '';
        if (budget.endDate) {
            if (budget.endDate === sourcePeriod.endDate) {
                shiftedEnd = targetPeriod.endDate;
            } else {
                const rawShiftedEnd = shiftBudgetDateToNextPeriod(budget.endDate, periodType);
                shiftedEnd = rawShiftedEnd < shiftedStart ? shiftedStart : rawShiftedEnd;
            }
        }

        const candidate: CopyPreviousPeriodCandidate = {
            name: budget.name ?? '',
            category: budget.category,
            subCategory: budget.subCategory,
            periodType: budget.periodType,
            amountCents: budget.amountCents,
            currency: budget.currency,
            startDate: shiftedStart,
            endDate: shiftedEnd,
            alertThreshold: budget.alertThreshold,
            enabled: budget.enabled,
            type: budget.type
        };

        const key = budgetCompositeKey(candidate);
        if (existingTargetKeys.has(key)) {
            skippedExistingCount += 1;
            continue;
        }
        if (seenCandidateKeys.has(key)) {
            continue;
        }
        seenCandidateKeys.add(key);
        candidates.push(candidate);
    }

    return { sourcePeriod, targetPeriod, candidates, skippedExistingCount };
}
