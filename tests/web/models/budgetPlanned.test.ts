import { describe,expect,test } from '@jest/globals';
import { normalizeBudgetPlanned } from '@/models/budget_planned.ts';
import { Budget } from '@/models/budget.ts';
import { buildBudgetExecutionQuery,mapRestExecutionToFrontend } from '@/lib/services/budget.ts';
describe('budget planned evidence stays separate from actual and forecast',()=>{
    const raw={complete:true,reason:null,currencies:[{currency:'CNY',remaining_amount_cents:4000,source_count:1,unknown_count:0},{currency:'USD',remaining_amount_cents:null,source_count:1,unknown_count:1}],source_count:2,unknown_count:1,sources:[],has_more_sources:false};
    test('normalizes missing and uncertain amounts without inventing zero or FX sums',()=>{
        expect(normalizeBudgetPlanned(undefined)).toBeUndefined();
        expect(normalizeBudgetPlanned(raw)?.currencies.map(g=>g.remainingAmountCents)).toEqual([4000,null]);
        expect(normalizeBudgetPlanned({...raw,currencies:[{currency:'CNY',remaining_amount_cents:1.5}]} )?.currencies[0]?.remainingAmountCents).toBeNull();
        expect(normalizeBudgetPlanned({...raw,currencies:[{currency:'bad',remaining_amount_cents:1}]} )?.complete).toBe(false);
        const source={occurrence_id:1,plan_id:2,expected_date:'2026-10-01',name:'rent',source_kind:'occurrence',currency:'CNY',remaining_amount_cents:0};
        expect(normalizeBudgetPlanned({...raw,sources:[source,null,{currency:'invalid',remaining_amount_cents:4}]} )?.sources).toEqual([
            {occurrenceId:1,planId:2,expectedDate:'2026-10-01',name:'rent',sourceKind:'occurrence',currency:'CNY',remainingAmountCents:0},
            {occurrenceId:null,planId:null,expectedDate:'',name:'',sourceKind:'',currency:null,remainingAmountCents:null},
            {occurrenceId:null,planId:null,expectedDate:'',name:'',sourceKind:'',currency:null,remainingAmountCents:null}
        ]);
        expect(normalizeBudgetPlanned({} )?.complete).toBe(false);
        expect(normalizeBudgetPlanned([] )?.complete).toBe(false);
    });
    test('execution forwards account and tag scope and carries breakdown into the budget model',()=>{
        expect(buildBudgetExecutionQuery({accountIds:['1','2'],tagIds:['3']})).toBe('?currency_contract=1&account_ids=1%2C2&tag_ids=3');
        const mapped=mapRestExecutionToFrontend({items:[{id:1,currency:'CNY',actual_breakdown:{complete:true},spent_amount_cents:6000,budget_amount_cents:10000,planned_breakdown:raw}]});
        const budget=new Budget();budget.updateExecution(mapped.categories[0]!);
        expect(budget.spentAmountCents).toBe(6000);expect(budget.plannedBreakdown?.currencies[0]?.remainingAmountCents).toBe(4000);
        budget.updateExecution({...mapped.categories[0]!,plannedBreakdown:undefined});expect(budget.plannedBreakdown).toBeUndefined();
    });
});
