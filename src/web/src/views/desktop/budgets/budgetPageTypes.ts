import type { Budget } from '@/models/budget.ts';
import type { BudgetCurrencySummary } from '@/views/base/budgets/currencyPresentation.ts';

export type HistoricalBudgetLevel = 'primary' | 'secondary';

export interface BudgetGroup extends BudgetCurrencySummary {
    category: string;
    categoryIcon: string;
    categoryColor: string;
    primaryBudgets: Budget[];
    subBudgets: Budget[];
    isCollapsed: boolean;
}
