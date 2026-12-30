import {
    DEFAULT_BUDGET_ALERT_THRESHOLD,
    DEFAULT_BUDGET_ENABLED,
    DEFAULT_BUDGET_FORECAST_HISTORY_PERIODS
} from '@/config/budget.ts';
import {
    type BudgetExecutionResponse,
    BudgetForecastStrategy,
    BudgetPeriodType,
    BudgetType
} from '@/models/budget.ts';
import { normalizeBudgetPlanned } from '@/models/budget_planned.ts';
import { budgetCurrency, normalizeBudgetActual, nullableBudgetCents, nullableBudgetRate } from '@/models/budget_currency.ts';

interface BudgetExecutionQueryRequest {
    accountIds?: string[],
    tagIds?: string[],
    type?: number,
    periodType?: string,
    year?: number,
    month?: number,
    quarter?: number,
    startDate?: string,
    endDate?: string
}

interface BudgetListQueryRequest {
    type?: number,
    periodType?: string,
    enabled?: boolean,
    category?: string
}

interface BudgetHistoryQueryRequest extends BudgetExecutionQueryRequest {
    budgetId?: string,
    categoryId?: string,
    accountIds?: string[],
    tagIds?: string[]
}

interface BudgetForecastQueryRequest extends BudgetExecutionQueryRequest {
    monthsHistory?: number,
    forecastStrategy?: string
}

function toBudgetAmountCents(value: unknown): number {
    if (value === null || value === undefined || typeof value === 'boolean') {
        return 0;
    }

    if (typeof value === 'number') {
        return Number.isSafeInteger(value) ? value : 0;
    }

    if (typeof value === 'string') {
        const normalized = value.trim();
        if (!/^[+-]?\d+$/.test(normalized)) {
            return 0;
        }
        const parsed = Number(normalized);
        return Number.isSafeInteger(parsed) ? parsed : 0;
    }

    return 0;
}

function normalizeRestBudgetType(value: unknown): BudgetType | null {
    if (value === BudgetType.Expense || value === BudgetType.Investment) {
        return value;
    }

    const normalizedText = String(value ?? '').trim().toLowerCase();
    if (normalizedText === 'expense') {
        return BudgetType.Expense;
    }
    if (normalizedText === 'investment') {
        return BudgetType.Investment;
    }

    const numericValue = Number(value);
    if (numericValue === BudgetType.Expense || numericValue === 1) {
        return BudgetType.Expense;
    }
    if (numericValue === BudgetType.Investment) {
        return BudgetType.Investment;
    }

    return null;
}

export function mapRestBudgetToFrontend(item: any, fallbackType = BudgetType.Expense): any {
    const categoryInfo = item?.category_info || {};
    const currency = budgetCurrency(item?.currency);

    return {
        id: String(item?.id ?? ''),
        name: item?.name || '',
        category: item?.category || '',
        subCategory: item?.subCategory || item?.sub_category || '',
        categoryId: String(item?.categoryId || item?.category_id || categoryInfo?.id || ''),
        periodType: item?.periodType || item?.period_type || BudgetPeriodType.Monthly,
        amountCents: toBudgetAmountCents(item?.amountCents ?? item?.amount_cents ?? 0),
        currency,
        startDate: item?.startDate || item?.start_date || '',
        endDate: item?.endDate || item?.end_date || '',
        alertThreshold: item?.alertThreshold ?? item?.alert_threshold ?? DEFAULT_BUDGET_ALERT_THRESHOLD,
        enabled: item?.enabled ?? DEFAULT_BUDGET_ENABLED,
        type: item?.type ?? fallbackType,
        autoDerived: Boolean(item?.auto_derived ?? item?.autoDerived),
        createdAt: item?.createdAt || item?.created_at || '',
        updatedAt: item?.updatedAt || item?.updated_at || '',
        spentAmountCents: currency ? nullableBudgetCents(item?.spentAmountCents ?? item?.spent_amount_cents) : null,
        remainingAmountCents: currency ? nullableBudgetCents(item?.remainingAmountCents ?? item?.remaining_amount_cents) : null,
        executionRate: currency ? nullableBudgetRate(item?.executionRate ?? item?.execution_rate) : null,
        categoryName: item?.categoryName || item?.category || '',
        categoryIcon: item?.categoryIcon || categoryInfo?.icon || '',
        categoryColor: item?.categoryColor || categoryInfo?.color || ''
    };
}

export function buildBudgetExecutionQuery(req?: BudgetExecutionQueryRequest): string {
    const queryParams = ['currency_contract=1'];

    if (req?.type !== undefined) {
        queryParams.push(`budget_type=${req.type}`);
    }
    if (req?.periodType) {
        queryParams.push(`period_type=${req.periodType}`);
    }
    if (req?.year !== undefined) {
        queryParams.push(`year=${req.year}`);
    }
    if (req?.month !== undefined) {
        queryParams.push(`month=${req.month}`);
    }
    if (req?.quarter !== undefined) {
        queryParams.push(`quarter=${req.quarter}`);
    }
    if (req?.startDate) {
        queryParams.push(`start_date=${encodeURIComponent(req.startDate)}`);
    }
    if (req?.endDate) {
        queryParams.push(`end_date=${encodeURIComponent(req.endDate)}`);
    }

    if (req?.accountIds?.length) queryParams.push(`account_ids=${encodeURIComponent(req.accountIds.join(','))}`);
    if (req?.tagIds?.length) queryParams.push(`tag_ids=${encodeURIComponent(req.tagIds.join(','))}`);
    return queryParams.length > 0 ? `?${queryParams.join('&')}` : '';
}

export function buildBudgetListQuery(req?: BudgetListQueryRequest): string {
    const queryParams: string[] = [];

    if (req?.type !== undefined) {
        queryParams.push(`budget_type=${req.type}`);
    }
    if (req?.periodType) {
        queryParams.push(`period_type=${req.periodType}`);
    }
    if (req?.enabled !== undefined) {
        queryParams.push(`enabled=${req.enabled ? 'true' : 'false'}`);
    }
    if (req?.category) {
        queryParams.push(`category=${encodeURIComponent(req.category)}`);
    }

    return queryParams.length > 0 ? `?${queryParams.join('&')}` : '';
}

export function buildBudgetHistoryQuery(req?: BudgetHistoryQueryRequest): string {
    const queryParams = ['currency_contract=1'];

    if (req?.type !== undefined) {
        queryParams.push(`budget_type=${req.type}`);
    }
    if (req?.periodType) {
        queryParams.push(`period_type=${req.periodType}`);
    }
    if (req?.year !== undefined) {
        queryParams.push(`year=${req.year}`);
    }
    if (req?.month !== undefined) {
        queryParams.push(`month=${req.month}`);
    }
    if (req?.quarter !== undefined) {
        queryParams.push(`quarter=${req.quarter}`);
    }
    if (req?.startDate) {
        queryParams.push(`start_date=${encodeURIComponent(req.startDate)}`);
    }
    if (req?.endDate) {
        queryParams.push(`end_date=${encodeURIComponent(req.endDate)}`);
    }
    if (req?.budgetId) {
        queryParams.push(`budget_id=${encodeURIComponent(req.budgetId)}`);
    }
    if (req?.categoryId) {
        queryParams.push(`category_id=${encodeURIComponent(req.categoryId)}`);
    }
    if (req?.accountIds?.length) {
        queryParams.push(`account_ids=${encodeURIComponent(req.accountIds.join(','))}`);
    }
    if (req?.tagIds?.length) {
        queryParams.push(`tag_ids=${encodeURIComponent(req.tagIds.join(','))}`);
    }

    return queryParams.length > 0 ? `?${queryParams.join('&')}` : '';
}

export function buildBudgetForecastQuery(req?: BudgetForecastQueryRequest): string {
    const queryParams: string[] = [];

    if (req?.type !== undefined) {
        queryParams.push(`budget_type=${req.type}`);
    }
    if (req?.periodType) {
        queryParams.push(`period_type=${req.periodType}`);
    }
    if (req?.year !== undefined) {
        queryParams.push(`year=${req.year}`);
    }
    if (req?.month !== undefined) {
        queryParams.push(`month=${req.month}`);
    }
    if (req?.quarter !== undefined) {
        queryParams.push(`quarter=${req.quarter}`);
    }
    if (req?.monthsHistory !== undefined) {
        queryParams.push(`months_history=${req.monthsHistory}`);
    }
    if (req?.forecastStrategy) {
        queryParams.push(`forecast_strategy=${encodeURIComponent(req.forecastStrategy)}`);
    }
    if (req?.startDate) {
        queryParams.push(`start_date=${encodeURIComponent(req.startDate)}`);
    }
    if (req?.endDate) {
        queryParams.push(`end_date=${encodeURIComponent(req.endDate)}`);
    }

    return queryParams.length > 0 ? `?${queryParams.join('&')}` : '';
}

export function mapRestExecutionToFrontend(restResult: any): BudgetExecutionResponse {
    const items = Array.isArray(restResult?.items) ? restResult.items : [];
    const summary = restResult?.summary;
    const currency = budgetCurrency(summary?.currency);
    const complete = Boolean(currency && summary?.complete === true);

    return {
        currency,
        totalBudgetCents: currency ? nullableBudgetCents(summary?.total_budget_cents) : null,
        totalSpentCents: complete ? nullableBudgetCents(summary?.total_spent_cents) : null,
        totalExecutionRate: complete ? nullableBudgetRate(summary?.overall_execution_rate) : null,
        categories: items.map((item: any) => {
            const currency = budgetCurrency(item?.currency);
            const actualBreakdown = normalizeBudgetActual(item?.actual_breakdown);
            const complete = Boolean(currency && actualBreakdown?.complete);
            const executionRate = complete ? nullableBudgetRate(item?.execution_rate) : null;
            const alertThreshold = nullableBudgetRate(item?.alert_threshold) ?? DEFAULT_BUDGET_ALERT_THRESHOLD;
            return {
                currency,
                actualBreakdown,
                plannedBreakdown: normalizeBudgetPlanned(item?.planned_breakdown),
                budgetId: String(item?.id ?? ''),
                categoryId: String(item?.category_id || item?.category_info?.id || ''),
                categoryName: item?.sub_category ? [item.category, item.sub_category].join('-') : (item?.category || ''),
                categoryIcon: item?.category_info?.icon || '',
                categoryColor: item?.category_info?.color || '',
                budgetAmountCents: toBudgetAmountCents(item?.budgetAmountCents ?? item?.budget_amount_cents),
                spentAmountCents: complete ? nullableBudgetCents(item?.spent_amount_cents) : null,
                remainingAmountCents: complete ? nullableBudgetCents(item?.remaining_amount_cents) : null,
                executionRate,
                alertThreshold,
                isOverBudget: complete && typeof item?.is_over_budget === 'boolean' ? item.is_over_budget : null,
                alertTriggered: executionRate === null ? null : executionRate >= alertThreshold
            };
        }),
        periodStart: restResult?.periodStart || restResult?.period_start || '',
        periodEnd: restResult?.periodEnd || restResult?.period_end || ''
    };
}

export function mapRestForecastToFrontend(restResult: any): any {
    const items = Array.isArray(restResult?.items) ? restResult.items : [];
    const summary = restResult?.summary || {};
    const summaryCurrency = budgetCurrency(summary?.currency);
    const summaryComplete = typeof summary?.complete === 'boolean'
        ? summary.complete
        : Boolean(summaryCurrency);
    const totalForecastCents = summaryComplete
        ? nullableBudgetCents(summary?.total_forecast_cents ?? summary?.totalForecastCents)
        : null;

    return {
        forecasts: items.map((item: any) => {
            const currency = budgetCurrency(item?.currency);
            const unknownCount = nullableBudgetCents(item?.unknown_count ?? item?.unknownCount) ?? 0;
            const complete = typeof item?.complete === 'boolean'
                ? (item.complete && Boolean(currency))
                : Boolean(currency);
            const projectedTotalCents = complete
                ? nullableBudgetCents(item?.forecastAmountCents ?? item?.forecast_amount_cents)
                : null;
            const historicalAverageCents = complete
                ? nullableBudgetCents(item?.averageAmountCents ?? item?.average_amount_cents)
                : null;
            const currentSpentCents = complete
                ? nullableBudgetCents(
                    item?.currentSpentCents
                        ?? item?.current_spent_cents
                        ?? item?.periods?.[item?.periods?.length - 1]?.amountCents
                        ?? item?.periods?.[item?.periods?.length - 1]?.amount_cents
                        ?? item?.totalAmountCents
                        ?? item?.total_amount_cents
                )
                : null;
            const budgetAmountCents = complete
                ? nullableBudgetCents(item?.budgetAmountCents ?? item?.budget_amount_cents)
                : null;
            const rawOverBudget = item?.projected_over_budget ?? item?.projectedOverBudget;
            const projectedOverBudget = !complete
                ? null
                : typeof rawOverBudget === 'boolean'
                    ? rawOverBudget
                    : (budgetAmountCents !== null && projectedTotalCents !== null
                        ? budgetAmountCents > 0 && projectedTotalCents > budgetAmountCents
                        : null);

            return {
                categoryId: String(item?.category_info?.id || item?.categoryId || ''),
                categoryName: item?.category || item?.categoryName || '',
                currency,
                complete,
                unknownCount,
                historicalAverageCents,
                currentSpentCents,
                projectedTotalCents,
                budgetAmountCents,
                projectedOverBudget,
                trend: item?.trend || 'stable',
                samplePeriods: item?.sample_periods ?? item?.samplePeriods ?? 0,
                strategyExplanation: item?.strategy_explanation || item?.strategyExplanation || '',
                backtestMape: item?.backtest_mape ?? item?.backtestMape ?? null,
                confidence: item?.confidence || 'low',
                periods: Array.isArray(item?.periods) ? item.periods.map((period: any) => ({
                    period: period?.period || '',
                    amountCents: complete
                        ? nullableBudgetCents(period?.amountCents ?? period?.amount_cents)
                        : null
                })) : []
            };
        }),
        currency: summaryCurrency,
        complete: summaryComplete,
        totalForecastCents,
        periodStart: restResult?.periodStart || restResult?.period_start || '',
        periodEnd: restResult?.periodEnd || restResult?.period_end || '',
        daysRemaining: restResult?.daysRemaining ?? 0,
        daysElapsed: restResult?.daysElapsed ?? 0,
        forecastStrategy: summary?.forecast_strategy || summary?.forecastStrategy || BudgetForecastStrategy.HistoricalAverage,
        historyPeriods: summary?.history_periods ?? summary?.historyPeriods ?? DEFAULT_BUDGET_FORECAST_HISTORY_PERIODS,
        avgBacktestMape: summary?.avg_backtest_mape ?? summary?.avgBacktestMape ?? null
    };
}

export function mapRestHistoryToFrontend(restResult: any): any {
    const items = Array.isArray(restResult?.items) ? restResult.items : [];
    const summary = restResult?.summary || {};

    return {
        items: items.map((item: any) => {
            const budgetType = normalizeRestBudgetType(item?.budget_type ?? item?.budgetType ?? item?.type);
            const currency = budgetCurrency(item?.currency);
            const actualBreakdown = normalizeBudgetActual(item?.actual_breakdown);
            const comparable = currency && actualBreakdown?.complete !== false;

            return {
                id: String(item?.id ?? ''),
                budgetId: String(item?.budget_id ?? item?.budgetId ?? ''),
                name: item?.name || '',
                ...(budgetType === null ? {} : { type: budgetType }),
                category: item?.category || '',
                subCategory: item?.sub_category || item?.subCategory || '',
                periodType: item?.period_type || item?.periodType || BudgetPeriodType.Monthly,
                periodStart: item?.period_start || item?.periodStart || '',
                periodEnd: item?.period_end || item?.periodEnd || '',
                budgetAmountCents: toBudgetAmountCents(item?.budgetAmountCents ?? item?.budget_amount_cents ?? 0),
                currency,
                actualBreakdown,
                spentAmountCents: comparable ? nullableBudgetCents(item?.spent_amount_cents ?? item?.spentAmountCents) : null,
                remainingAmountCents: comparable ? nullableBudgetCents(item?.remaining_amount_cents ?? item?.remainingAmountCents) : null,
                executionRate: comparable ? nullableBudgetRate(item?.execution_rate ?? item?.executionRate) : null,
                status: item?.status || '',
                filterSummary: item?.filter_summary || item?.filterSummary || '',
                calculatedAt: item?.calculated_at || item?.calculatedAt || '',
                alertThreshold: item?.alert_threshold ?? item?.alertThreshold ?? DEFAULT_BUDGET_ALERT_THRESHOLD,
                enabled: item?.enabled ?? DEFAULT_BUDGET_ENABLED
            };
        }),
        count: summary?.count ?? items.length,
        periodStart: summary?.period_start || summary?.periodStart || '',
        periodEnd: summary?.period_end || summary?.periodEnd || ''
    };
}

export function mapBudgetRequestToRest(req: any): any {
    return {
        name: req?.name || '',
        category: req?.category || '',
        sub_category: req?.subCategory || '',
        period_type: req?.periodType || BudgetPeriodType.Monthly,
        amount_cents: toBudgetAmountCents(req?.amountCents ?? 0),
        ...(req?.currency === undefined ? {} : { currency: req.currency }),
        start_date: req?.startDate,
        end_date: req?.endDate ? req.endDate : null,
        alert_threshold: req?.alertThreshold ?? DEFAULT_BUDGET_ALERT_THRESHOLD,
        enabled: req?.enabled ?? DEFAULT_BUDGET_ENABLED
    };
}

export function mapImportedBudgetToRest(budget: any): any {
    const amountCents = nullableBudgetCents(budget?.amountCents ?? budget?.amount_cents);

    return {
        name: budget?.name ?? '',
        category: budget?.category || '',
        sub_category: budget?.subCategory || budget?.sub_category || '',
        period_type: budget?.periodType || budget?.period_type || BudgetPeriodType.Monthly,
        amount_cents: amountCents,
        currency: budget?.currency || null,
        start_date: budget?.startDate || budget?.start_date,
        end_date: budget?.endDate || budget?.end_date || null,
        alert_threshold: budget?.alertThreshold ?? budget?.alert_threshold ?? DEFAULT_BUDGET_ALERT_THRESHOLD,
        enabled: budget?.enabled ?? DEFAULT_BUDGET_ENABLED
    };
}
