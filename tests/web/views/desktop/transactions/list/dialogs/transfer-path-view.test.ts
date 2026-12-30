import { expect, jest, test } from '@jest/globals';
const vue=jest.requireActual('vue') as any;
jest.mock('@/locales/helpers.ts',()=>({useI18n:()=>({tt:(key:string)=>key,formatAmountToLocalizedNumeralsWithCurrency:(amount:number,currency:string)=>`${currency}:${amount}`})}));
jest.mock('@/stores/account.ts',()=>({useAccountsStore:()=>({allAccountsMap:{'10':{name:'Cash'},'20':{name:'Bank'}}})}));
jest.mock('@/components/desktop/ConfirmDialog.vue',()=>({__esModule:true,default:{setup:()=>()=>vue.h('div')}}));
const mockServices={getTransferPathContext:jest.fn<(...args:any[])=>Promise<any>>(),revokeTransferPath:jest.fn<(...args:any[])=>Promise<any>>()};
jest.mock('@/lib/services.ts',()=>({__esModule:true,default:mockServices}));
const Component=require('@/views/desktop/transactions/list/dialogs/BillTransferPathEditor.vue').default;
const leg={billId:1,accountId:10,role:'outgoing',amountMinorUnits:12345,currency:'CNY',occurredAt:1000000};
const hop={kind:'bill',id:1,expectedEvidence:{version:1,members:[leg]}};

test('saved FX path renders native residuals and separate fee evidence without a mixed total',async()=>{
    const Runtime={...Component,setup:(props:any,context:any)=>{
        const state=Component.setup(props,context);state.opened.value=true;
        state.paths.value=[{schemaVersion:3,kind:'path',groupId:90,status:'accepted',currency:null,
            projection:{hops:[{legs:[leg],fees:[{...leg,billId:99,amountMinorUnits:50}],
                settlement:{includedFeeMinorUnits:200,feeSource:'Bank fee receipt',fx:{rate:'0.14',source:'Historical receipt',effectiveDate:'2026-04-02'}}}],
                accounts:[{accountId:20,currency:'USD',unlinkedMinorUnits:372}]}}];
        return state;
    }};
    const app=vue.createSSRApp(Runtime,{billId:1});
    const Stub={setup:(_props:any,{slots}:any)=>()=>vue.h('div',Object.values(slots).flatMap((slot:any)=>slot()))};
    for(const name of ['v-btn','v-text-field','v-divider'])app.component(name,Stub);app.config.warnHandler=()=>undefined;
    const html=await (jest.requireActual('vue/server-renderer') as any).renderToString(app);
    for(const text of ['USD:372','CNY:200','CNY:50','Bank fee receipt','Historical receipt','0.14','2026-04-02','Separate fee bill']) expect(html).toContain(text);
    expect(html).not.toContain('null:372');
});

test('native false cancellation never clears a path',async()=>{
    const scope=vue.effectScope();
    const state=scope.run(()=>Component.setup({billId:1},{emit:jest.fn(),expose:jest.fn()}));
    mockServices.revokeTransferPath.mockClear().mockResolvedValue({data:{success:true}});
    mockServices.getTransferPathContext.mockResolvedValue({data:{success:true,result:{options:[],paths:[]}}});
    try {
        state.confirmDialog.value={open:async()=>false};
        await state.confirmClear({schemaVersion:3,kind:'path',groupId:1,groupVersion:2,status:'accepted'});
        expect(mockServices.revokeTransferPath).not.toHaveBeenCalled();
    } finally {scope.stop();}
});
test('path view shows steps, actual accounts and unlinked money without alert banners or unsafe HTML',async()=>{
    const Runtime={...Component,setup:(props:any,context:any)=>{
        const state=Component.setup(props,context);state.opened.value=true;
        state.context.value={options:[hop,{...hop,kind:'group',id:2}],neighbors:[{billId:2,date:'today',description:'<script>unsafe</script>'}],groupsTruncated:true,candidatesTruncated:true};
        state.hops.value=[hop];state.error.value='test failure';
        state.paths.value=[{schemaVersion:3,kind:'path',groupId:9,groupVersion:1,status:'accepted',stale:true,currency:'CNY',projection:{hops:[{legs:[leg,{...leg,accountId:20,role:'incoming'}]}],accounts:[{accountId:20,unlinkedMinorUnits:12345}]}}];
        return state;
    }};
    const app=vue.createSSRApp(Runtime,{billId:1});
    const events:any[]=[];
    const Stub={setup:(_props:any,{slots,attrs}:any)=>{events.push(attrs);return ()=>vue.h('div',Object.values(slots).flatMap((slot:any)=>slot()));}};
    for(const name of ['v-btn','v-text-field','v-divider'])app.component(name,Stub);app.config.warnHandler=()=>undefined;
    const html=await (jest.requireActual('vue/server-renderer') as any).renderToString(app);
    expect(html).toContain('Cash transfer path');expect(html).toContain('Bank');expect(html).toContain('Cash');expect(html).toContain('CNY:12345');
    expect(html).toContain('Unlinked path amount is not an account balance');expect(html).toContain('&lt;script&gt;');expect(html).not.toContain('<script>');expect(html).not.toContain('v-alert');
    mockServices.getTransferPathContext.mockResolvedValue({data:{success:true,result:{options:[],paths:[]}}});
    for(const event of events) {
        if(event['onUpdate:modelValue']) event['onUpdate:modelValue']('2');
        if(event.onKeydown) await event.onKeydown({key:'Enter'});
        if(event.onClick) await event.onClick();
    }
});
test('path confirmation snapshots versions and ignores a switched bill',async()=>{
    const scope=vue.effectScope(),props={billId:1};mockServices.getTransferPathContext.mockResolvedValue({data:{success:true,result:{options:[],paths:[]}}});mockServices.revokeTransferPath.mockResolvedValue({data:{success:true}});
    const state=scope.run(()=>Component.setup(props,{emit:jest.fn(),expose:jest.fn()}));
    try {
        await state.toggleOpen();await state.toggleOpen();expect(state.opened.value).toBe(false);
        expect(state.accountName(99)).toBe('Unknown');expect(state.date(NaN)).toBe('Unknown');expect(state.savedHops({})).toEqual([]);expect(state.residuals({})).toEqual([]);
        expect(state.sourceRows({})).toEqual([]);
        expect(state.sourceRows({members:[{},null,{billId:1},{billId:1,sourceEvidence:{schema_version:1,source_state:'captured',sources:[{description:'kept'}]}}]})).toEqual([{billId:1,evidence:expect.objectContaining({sourceState:'captured'})}]);
        const group={schemaVersion:3,kind:'path',groupId:1,groupVersion:2,status:'accepted'};
        await state.confirmClear(group);expect(mockServices.revokeTransferPath).not.toHaveBeenCalled();
        state.confirmDialog.value={open:async()=>{throw new Error('cancel');}};await state.confirmClear(group);expect(mockServices.revokeTransferPath).not.toHaveBeenCalled();
        state.confirmDialog.value={open:async()=>{group.groupVersion=3;return true;}};await state.confirmClear(group);expect(mockServices.revokeTransferPath).toHaveBeenCalledWith({groupId:1,expectedGroupVersion:2});
        mockServices.revokeTransferPath.mockClear();state.confirmDialog.value={open:async()=>{props.billId=9;return true;}};await state.confirmClear(group);expect(mockServices.revokeTransferPath).not.toHaveBeenCalled();
    } finally {scope.stop();}
});
