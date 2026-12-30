import { describe,expect,test } from '@jest/globals';
import { budgetPeriodRequest, budgetIntersectsPeriod } from '@/views/base/budgets/period.ts';
import { BudgetPeriodType } from '@/models/budget.ts';
describe('budget period request shared calendar boundaries',()=>{
    test.each([
        [BudgetPeriodType.Daily,'2024-02-29','2024-02-29','2024-02-29'],
        [BudgetPeriodType.Weekly,'2026-10-04','2026-09-28','2026-10-04'],
        [BudgetPeriodType.Monthly,'2024-02-29','2024-02-01','2024-02-29'],
        [BudgetPeriodType.Quarterly,'2026-11-30','2026-10-01','2026-12-31'],
        [BudgetPeriodType.Yearly,'2024-02-29','2024-01-01','2024-12-31']
    ])('%s date window', (period,anchor,start,end)=>{
        expect(budgetPeriodRequest(period,anchor)).toEqual(expect.objectContaining({periodType:period,startDate:start,endDate:end}));
    });
    test('invalid dates never turn into a different budget period',()=>{
        for(const value of ['2026-02-31','wrong','2026-13-01','2026-00-02'])expect(()=>budgetPeriodRequest(BudgetPeriodType.Monthly,value)).toThrow();
    });
    test('period lists retain open budgets but do not drill through non-overlapping history',()=>{
        const scope=budgetPeriodRequest(BudgetPeriodType.Monthly,'2026-10-05');
        expect(budgetIntersectsPeriod({startDate:'2026-01-01',endDate:'2026-09-30'},scope)).toBe(false);
        expect(budgetIntersectsPeriod({startDate:'2026-11-01',endDate:''},scope)).toBe(false);
        expect(budgetIntersectsPeriod({startDate:'2026-01-01',endDate:''},scope)).toBe(true);
        expect(budgetIntersectsPeriod({startDate:'',endDate:''},scope)).toBe(true);
    });
});
