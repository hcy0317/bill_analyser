import type { Budget, BudgetExecutionResponse } from '@/models/budget.ts';

/** Execution is evidence for an exact budget and target currency, never for a category alone. */
export function applyExecutionData(budgets: Budget[], execution: BudgetExecutionResponse): void {
    const byBudget = new Map((execution?.categories ?? []).map(category => [category.budgetId, category]));
    for (const budget of budgets) {
        const result = byBudget.get(budget.id);
        if (result && (result.currency ?? null) === budget.currency) {
            budget.updateExecution(result);
        } else {
            budget.clearExecution();
        }
    }
}
