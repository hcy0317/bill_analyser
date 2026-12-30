import { expect, jest, test } from '@jest/globals';
const vue=jest.requireActual('vue') as any;
const mockAllocationViewEvents:any[]=[];
jest.mock('@/locales/helpers.ts',()=>({useI18n:()=>({tt:(key:string)=>key,formatAmountToLocalizedNumeralsWithCurrency:(amount:number,currency:string)=>`${currency}:${amount}`})}));
jest.mock('@/stores/account.ts',()=>({useAccountsStore:()=>({allAccountsMap:{'10':{name:'Cash'},'20':{name:'Bank'}}})}));
jest.mock('@/components/desktop/AmountInput.vue',()=>({__esModule:true,default:{name:'AmountInputStub',props:['modelValue'],setup:(props:any,{attrs}:any)=>{mockAllocationViewEvents.push(attrs);return ()=>vue.h('input',{'data-minor-units':props.modelValue});}}}));
jest.mock('@/components/desktop/ConfirmDialog.vue',()=>({__esModule:true,default:{setup:()=>()=>vue.h('div')}}));
const mockAllocationServices={getTransferAllocationContext:jest.fn<(...args:any[])=>Promise<any>>(),revokeTransferAllocation:jest.fn<(...args:any[])=>Promise<any>>()};
jest.mock('@/lib/services.ts',()=>({__esModule:true,default:mockAllocationServices}));
const Component=require('@/views/desktop/transactions/list/dialogs/BillTransferAllocationEditor.vue').default;

test.each([[2,'allocation'],[4,'settlement']])('native false cancellation never clears schema %s',async(schemaVersion,kind)=>{
    const scope=vue.effectScope();
    const state=scope.run(()=>Component.setup({billId:1},{emit:jest.fn(),expose:jest.fn()}));
    mockAllocationServices.revokeTransferAllocation.mockClear().mockResolvedValue({data:{success:true}});
    mockAllocationServices.getTransferAllocationContext.mockResolvedValue({data:{success:true,result:{options:[],groups:[]}}});
    try {
        state.confirmDialog.value={open:async()=>false};
        await state.confirmClear({schemaVersion,kind,groupId:1,groupVersion:2,status:'accepted'});
        expect(mockAllocationServices.revokeTransferAllocation).not.toHaveBeenCalled();
    } finally {scope.stop();}
});
test('allocation editor displays original currency, available amounts and neutral relation details',async()=>{
    const Runtime={...Component,setup:(props:any,context:any)=>{
        const state=Component.setup(props,context);state.opened.value=true;
        state.context.value={billId:1,options:[{billId:1,accountId:10,role:'outgoing',currency:'CNY',billVersion:1,accountVersion:1,remainingMinorUnits:12345,capacityMinorUnits:12345,reservedMinorUnits:0,available:true,description:'<script>source</script>',date:'2026-10-04'}],groups:[{groupId:9,groupVersion:1,schemaVersion:2,kind:'allocation',status:'accepted',allocationKind:'split',stale:true,members:[{billId:1,accountId:10,role:'outgoing',currency:'CNY',amountMinorUnits:-1000}]}],candidatesTruncated:true,groupsTruncated:true};
        state.selected.value['1:10:outgoing']=true;state.amounts.value['1:10:outgoing']=12345;
        return state;
    }};
    const app=vue.createSSRApp(Runtime,{billId:1});
    const Stub={setup:(_props:any,{slots}:any)=>()=>vue.h('div',Object.values(slots).flatMap((slot:any)=>slot()))};
    for(const name of ['v-btn','v-checkbox-btn','v-divider'])app.component(name,Stub);
    app.config.warnHandler=()=>undefined;
    const html=await (jest.requireActual('vue/server-renderer') as any).renderToString(app);
    expect(html).toContain('Split or merge transfer');expect(html).toContain('CNY:12345');expect(html).toContain('Cash');
    expect(html).toContain('data-minor-units="12345"');expect(html).toContain('&lt;script&gt;');expect(html).not.toContain('<script>');
    expect(html).toContain('CNY:-1000');expect(html).toContain('Relation sources changed; review required');
    expect(html).not.toContain('v-alert');
});

test('allocation view opens lazily and confirmation preserves the displayed group version',async()=>{
    const scope=vue.effectScope(); const props={billId:1};
    mockAllocationServices.getTransferAllocationContext.mockResolvedValue({data:{success:true,result:{options:[],groups:[]}}});
    mockAllocationServices.revokeTransferAllocation.mockResolvedValue({data:{success:true}});
    const state=scope.run(()=>Component.setup(props,{emit:jest.fn(),expose:jest.fn()}));
    try {
        await state.toggleOpen();expect(state.opened.value).toBe(true);expect(mockAllocationServices.getTransferAllocationContext).toHaveBeenCalledWith({billId:1});
        await state.toggleOpen();expect(state.opened.value).toBe(false);
        expect(state.optionTitle({billId:2,accountId:999,role:'incoming',currency:'USD'})).toContain('Unknown');
        const group={groupId:7,groupVersion:2,schemaVersion:2,kind:'allocation',status:'accepted'};
        await state.confirmClear(group);expect(mockAllocationServices.revokeTransferAllocation).not.toHaveBeenCalled();
        state.confirmDialog.value={open:jest.fn<()=>Promise<void>>().mockRejectedValue(new Error('cancel'))};
        await state.confirmClear(group);expect(mockAllocationServices.revokeTransferAllocation).not.toHaveBeenCalled();
        state.confirmDialog.value={open:async()=>{group.groupVersion=3;return true;}};
        await state.confirmClear(group);expect(mockAllocationServices.revokeTransferAllocation).toHaveBeenCalledWith({groupId:7,expectedGroupVersion:2});
        mockAllocationServices.revokeTransferAllocation.mockClear();
        state.confirmDialog.value={open:async()=>{props.billId=9;return true;}};
        await state.confirmClear(group);expect(mockAllocationServices.revokeTransferAllocation).not.toHaveBeenCalled();
    } finally { scope.stop(); }
});

test('settlement controls display explicit fee and historical FX evidence in the existing editor',async()=>{
    mockAllocationViewEvents.length=0;
    const options=[{billId:1,accountId:10,role:'outgoing',currency:'CNY',transactionType:3,remainingMinorUnits:10000,capacityMinorUnits:10000},{billId:2,accountId:20,role:'incoming',currency:'USD',transactionType:2,remainingMinorUnits:1386,capacityMinorUnits:1386},{billId:3,accountId:10,role:'outgoing',currency:'CNY',transactionType:3,remainingMinorUnits:50,capacityMinorUnits:50}].map(value=>({...value,available:true,reservedMinorUnits:0,billVersion:1,accountVersion:1,date:'2026-04-02',description:'actual ledger'}));
    const group={groupId:7,groupVersion:1,schemaVersion:4,kind:'settlement',status:'accepted',members:[{billId:3,accountId:10,role:'outgoing',currency:'CNY',amountMinorUnits:-50,fee:true}],settlement:{sourceAmountMinorUnits:10000,targetAmountMinorUnits:1386,sourceCurrency:'CNY',targetCurrency:'USD',includedFeeMinorUnits:100,feeSource:'statement',fx:{rate:'0.14',source:'bank',effectiveDate:'2026-04-02'},totalPaidByCurrency:{CNY:10050}}};
    const Runtime={...Component,setup:(props:any,context:any)=>{
        const state=Component.setup(props,context);state.opened.value=true;state.settlementEnabled.value=true;
        state.context.value={billId:1,options,groups:[group],candidatesTruncated:false,groupsTruncated:false};
        for(const option of options)state.toggle(option,true);state.toggleFee(options[2],true);
        state.includedFeeMinorUnits.value=100;state.feeSource.value='statement';state.fxRate.value='0.14';state.fxSource.value='bank';state.fxDate.value='2026-04-02';
        return state;
    }};
    const app=vue.createSSRApp(Runtime,{billId:1});
    const Stub={setup:(_props:any,{slots,attrs}:any)=>{mockAllocationViewEvents.push(attrs);return ()=>vue.h('div',Object.values(slots).flatMap((slot:any)=>slot()));}};
    for(const name of ['v-btn','v-checkbox-btn','v-divider','v-switch','v-text-field'])app.component(name,Stub);app.config.warnHandler=()=>undefined;
    const html=await (jest.requireActual('vue/server-renderer') as any).renderToString(app);
    expect(html).toContain('Included fees explain');expect(html).toContain('current market rates are not used');expect(html).toContain('CNY:10050');expect(html).toContain('USD:1386');expect(html).toContain('Separate fee bill');expect(html).not.toContain('v-alert');
    for(const event of mockAllocationViewEvents) {
        const update=event['onUpdate:modelValue'];if(!update)continue;
        const label=String(event.label||'');
        const value=label.includes('Historical FX')?'0.14':label==='FX evidence date'?'2026-04-02':label.includes('source')||label.includes('statement')?'bank':label.includes('amount')||label==='Allocated amount'?100:true;
        update(value);
    }
    const scope=vue.effectScope();const state=scope.run(()=>Component.setup({billId:1},{emit:jest.fn(),expose:jest.fn()}));
    try{const open=jest.fn<(...args:any[])=>Promise<void>>().mockResolvedValue();state.confirmDialog.value={open};await state.confirmClear(group);expect(open).toHaveBeenCalledWith('Clear settlement confirmation');}finally{scope.stop();}
});
