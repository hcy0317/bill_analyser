import { afterEach,beforeEach,expect,jest,test } from '@jest/globals';
const vue=jest.requireActual('vue') as any;
const api=vue.reactive({budgetInvalidationEpoch:0,loadBudgetForecast:jest.fn<(...args:any[])=>Promise<any>>(),loadBudgetHistory:jest.fn<(...args:any[])=>Promise<any>>(),exportBudgets:jest.fn<()=>Promise<any>>(),importBudgets:jest.fn<(...args:any[])=>Promise<any>>()});
jest.mock('@/stores/budget.ts',()=>({useBudgetStore:()=>api}));
import { useMobileBudgetTools } from '@/views/base/budgets/useMobileBudgetTools.ts';
const activeScopes:Array<{stop:()=>void}>=[];
function createTools(onImported?:()=>void){const scope=vue.effectScope();activeScopes.push(scope);return scope.run(()=>useMobileBudgetTools(onImported))!;}
beforeEach(()=>{jest.resetAllMocks();api.budgetInvalidationEpoch=0;api.loadBudgetForecast.mockResolvedValue({forecasts:[]});api.loadBudgetHistory.mockResolvedValue({items:[]});api.exportBudgets.mockResolvedValue({budgets:[{amountCents:12345}]});api.importBudgets.mockResolvedValue({importedCount:1,updatedCount:0});});
afterEach(()=>{while(activeScopes.length)activeScopes.pop()!.stop();});
test('insight tabs load lazily and preserve each source failure without writing',async()=>{
    const state=createTools();await state.setScope({year:2026,month:10});expect(api.loadBudgetForecast).not.toHaveBeenCalled();
    await state.setView('forecast');expect(api.loadBudgetForecast).toHaveBeenCalledWith(expect.objectContaining({year:2026,month:10}));expect(state.forecast.value).toEqual({forecasts:[]});
    state.monthsHistory.value=9;state.forecastStrategy.value='moving_average' as any;await state.refresh();expect(api.loadBudgetForecast).toHaveBeenLastCalledWith(expect.objectContaining({monthsHistory:9,forecastStrategy:'moving_average'}));
    api.loadBudgetHistory.mockRejectedValueOnce(new Error('offline'));await state.setView('history');expect(state.error.value).toBeTruthy();expect(state.forecast.value).toEqual({forecasts:[]});
    await state.refresh();expect(state.history.value).toEqual({items:[]});expect(api.importBudgets).not.toHaveBeenCalled();
});
test('late scope responses and disposal cannot overwrite current insights',async()=>{
    const scope=vue.effectScope();const state=scope.run(()=>useMobileBudgetTools());await state.setScope({month:1});
    let release!:(v:any)=>void;api.loadBudgetForecast.mockImplementationOnce(()=>new Promise(resolve=>{release=resolve;}));
    const old=state.setView('forecast');await state.setScope({month:2});release({forecasts:[{categoryId:'old'}]});await old;
    expect(state.forecast.value).toEqual({forecasts:[]});scope.stop();await state.refresh();expect(api.loadBudgetForecast).toHaveBeenCalledTimes(2);
});
test('import is explicitly staged, errors retain draft, repeated writes are blocked and cents stay unchanged',async()=>{
    const changed=jest.fn();const state=createTools(changed);state.stageImport('broken');expect(state.error.value).toBeTruthy();
    state.stageImport('{}');expect(state.importDraft.value).toBeNull();state.stageImport('[{"amount_cents":12345}]');expect(api.importBudgets).not.toHaveBeenCalled();
    api.importBudgets.mockRejectedValueOnce(new Error('offline'));await state.confirmImport();expect(state.importDraft.value).toEqual([{amount_cents:12345}]);
    let release!:(v:any)=>void;api.importBudgets.mockImplementationOnce(()=>new Promise(resolve=>{release=resolve;}));
    const pending=state.confirmImport();await state.confirmImport();expect(api.importBudgets).toHaveBeenCalledTimes(2);release({importedCount:1,updatedCount:0});await pending;
    expect(state.importDraft.value).toBeNull();expect(changed).toHaveBeenCalledTimes(1);expect(api.importBudgets).toHaveBeenLastCalledWith({budgets:[{amount_cents:12345}],overwriteExisting:false});
    state.stageImport('[{"amount_cents":5000}]');state.overwriteExisting.value=true;api.importBudgets.mockResolvedValueOnce({importedCount:0,updatedCount:1,skippedCount:2});await state.confirmImport();
    expect(api.importBudgets).toHaveBeenLastCalledWith({budgets:[{amount_cents:5000}],overwriteExisting:true});
    expect(state.importResult.value).toEqual({importedCount:0,updatedCount:1,skippedCount:2});
    expect(await state.exportJson()).toContain('12345');
});
test('export failures and disposed import callbacks never claim a completed UI operation',async()=>{
    const changed=jest.fn(),scope=vue.effectScope(),state=scope.run(()=>useMobileBudgetTools(changed));
    api.exportBudgets.mockRejectedValueOnce(new Error('offline'));expect(await state.exportJson()).toBeUndefined();expect(state.error.value).toBe('Unable to export budgets');
    api.exportBudgets.mockResolvedValueOnce({budgets:null});expect(await state.exportJson()).toBeUndefined();
    state.stageImport('[{"amountCents":100}]');let finish!:(v:any)=>void;api.importBudgets.mockImplementationOnce(()=>new Promise(resolve=>{finish=resolve;}));
    const pending=state.confirmImport();scope.stop();finish({importedCount:1});await pending;expect(changed).not.toHaveBeenCalled();
    expect(await state.exportJson()).toBeUndefined();
});
test('invalidation epoch rejects delayed forecast/history writebacks, clears populated views, and auto-refreshes active tab',async()=>{
    const scope=vue.effectScope();const state=scope.run(()=>useMobileBudgetTools());
    await state.setScope({year:2026,month:4});
    let resolveStaleForecast!:(v:any)=>void;
    api.loadBudgetForecast.mockImplementationOnce(()=>new Promise(r=>{resolveStaleForecast=r;}));
    const inFlight=state.setView('forecast');
    expect(state.busy.value).toBe(true);
    api.loadBudgetForecast.mockResolvedValueOnce({forecasts:[{categoryId:'fresh'}]});
    api.budgetInvalidationEpoch+=1;
    resolveStaleForecast({forecasts:[{categoryId:'stale'}]});
    await inFlight;await Promise.resolve();await Promise.resolve();
    expect(state.forecast.value).toEqual({forecasts:[{categoryId:'fresh'}]});
    expect(state.busy.value).toBe(false);

    // Already-populated history tab clears and refetches on invalidation/mutation
    api.loadBudgetHistory.mockResolvedValueOnce({items:[{id:'old-h'}]});
    await state.setView('history');
    expect(state.history.value).toEqual({items:[{id:'old-h'}]});
    let resolveFreshHistory!:(v:any)=>void;
    api.loadBudgetHistory.mockImplementationOnce(()=>new Promise(r=>{resolveFreshHistory=r;}));
    api.budgetInvalidationEpoch+=1;
    expect(state.history.value).toBeNull();
    expect(state.busy.value).toBe(true);
    resolveFreshHistory({items:[{id:'new-h'}]});
    await Promise.resolve();await Promise.resolve();
    expect(state.history.value).toEqual({items:[{id:'new-h'}]});
    expect(state.busy.value).toBe(false);

    // confirmImport with store invalidation refreshes once (no double fetch)
    api.loadBudgetHistory.mockClear();
    api.loadBudgetHistory.mockResolvedValueOnce({items:[{id:'after-import'}]});
    api.importBudgets.mockImplementationOnce(async()=>{api.budgetInvalidationEpoch+=1;return {importedCount:1,updatedCount:0};});
    state.stageImport('[{"category":"Food","name":"","amount_cents":100}]');
    await state.confirmImport();
    await Promise.resolve();
    expect(api.loadBudgetHistory).toHaveBeenCalledTimes(1);
    expect(state.history.value).toEqual({items:[{id:'after-import'}]});

    scope.stop();
    api.loadBudgetHistory.mockClear();
    api.budgetInvalidationEpoch+=1;
    expect(api.loadBudgetHistory).not.toHaveBeenCalled();
});
