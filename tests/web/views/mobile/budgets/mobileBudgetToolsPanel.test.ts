import { expect,jest,test } from '@jest/globals';
import { mountWithHostRenderer,collectHostCallbacks } from '../../../helpers/hostRenderer.ts';
const vue=jest.requireActual('vue') as any;
let state:any;
jest.mock('@/views/base/budgets/useMobileBudgetTools.ts',()=>({useMobileBudgetTools:()=>state}));
jest.mock('@/locales/helpers.ts',()=>({useI18n:()=>({tt:(s:string)=>s,formatAmountToLocalizedNumerals:(n:number)=>(n/100).toFixed(2)})}));
import Panel from '@/views/mobile/budgets/BudgetTools.vue';
test('exposes independent period, insight and import controls',async()=>{
    state={view:vue.ref('forecast'),busy:vue.ref(false),writeBusy:vue.ref(false),error:vue.ref(''),forecast:vue.ref({currency:'CNY',complete:true,totalForecastCents:5000,forecasts:[{categoryId:'1',categoryName:'Food',currency:'CNY',complete:true,projectedTotalCents:5000,currentSpentCents:1000,historicalAverageCents:4000},{categoryId:'2',categoryName:'Misc',currency:null,complete:false,projectedTotalCents:null,currentSpentCents:null,historicalAverageCents:null}]}),history:vue.ref({items:[]}),importDraft:vue.ref([{amountCents:100}]),overwriteExisting:vue.ref(false),importResult:vue.ref(null),setScope:jest.fn(),setView:jest.fn(),refresh:jest.fn(),stageImport:jest.fn(),confirmImport:jest.fn(),exportJson:jest.fn()};
    const mounted=mountWithHostRenderer(Panel,{type:3},['F7Block','F7Button','F7List','F7ListInput','F7BlockTitle','F7ListItem','F7Preloader']);
    expect(state.setScope).toHaveBeenCalled();
    for(const event of collectHostCallbacks(mounted.root).filter(e=>e.name.startsWith('onUpdate'))) event.callback('invalid');
    for(const event of collectHostCallbacks(mounted.root).filter(e=>e.name==='onChange')) event.callback({target:{checked:true}});
    expect(state.overwriteExisting.value).toBe(true);
    mounted.state.applyPeriod();expect(state.error.value).toBe('Invalid budget date');
    mounted.state.periodType='monthly';mounted.state.anchor='2026-10-05';mounted.state.applyPeriod();
    for(const event of collectHostCallbacks(mounted.root).filter(e=>e.name==='onClick')) await event.callback();
    expect(state.setView).toHaveBeenCalled();expect(state.confirmImport).toHaveBeenCalled();
    await mounted.state.fileChanged({target:{files:[],value:''}});
    const file={files:[{text:async()=>'[{"amountCents":100}]'}],value:'file'};
    await mounted.state.fileChanged({target:file});expect(state.stageImport).toHaveBeenCalledWith('[{"amountCents":100}]');expect(file.value).toBe('');
    await mounted.state.fileChanged({target:{files:[{text:async()=>{throw new Error('unreadable');}}],value:'file'}});expect(state.error.value).toBe('Unable to read budget file');
    const original=Object.getOwnPropertyDescriptor(globalThis,'document');const click=jest.fn();
    const create=jest.spyOn(URL,'createObjectURL').mockReturnValue('blob:budget-test'),revoke=jest.spyOn(URL,'revokeObjectURL').mockImplementation(()=>undefined);
    Object.defineProperty(globalThis,'document',{configurable:true,value:{createElement:()=>({click})}});
    try {state.exportJson.mockResolvedValue('[{"amountCents":100}]');await mounted.state.download();expect(click).toHaveBeenCalled();expect(revoke).toHaveBeenCalledWith('blob:budget-test');}
    finally {create.mockRestore();revoke.mockRestore();if(original)Object.defineProperty(globalThis,'document',original);else delete (globalThis as any).document;}
    state.forecast.value={currency:null,complete:false,totalForecastCents:null,forecasts:[{categoryId:'1',categoryName:'Food',currency:'CNY',complete:true,projectedTotalCents:5000,currentSpentCents:1000,historicalAverageCents:4000}]};await vue.nextTick();
    state.view.value='history';state.history.value={items:[{id:'1',name:'Food',periodStart:'2026-10-01',periodEnd:'2026-10-31',spentAmountCents:100,budgetAmountCents:500,status:'normal'}]};state.importResult.value={importedCount:1,updatedCount:0,skippedCount:2,failedCount:1,errors:['bad row']};await vue.nextTick();
    state.error.value='failed';state.busy.value=true;await vue.nextTick();mounted.app.unmount();
});
