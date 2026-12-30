import { beforeEach,describe,expect,jest,test } from '@jest/globals';
const vue=jest.requireActual('vue') as any;
const getOccurrenceMatches=jest.fn<(...args:any[])=>Promise<any>>();
const getOccurrenceBills=jest.fn<(...args:any[])=>Promise<any>>();
const linkOccurrenceBill=jest.fn<(...args:any[])=>Promise<any>>();
const unlinkOccurrenceBill=jest.fn<(...args:any[])=>Promise<any>>();
const generateRandomUUID=jest.fn<()=>string>();
jest.mock('@/lib/services.ts',()=>({__esModule:true,default:{getOccurrenceMatches,getOccurrenceBills,linkOccurrenceBill,unlinkOccurrenceBill}}));
jest.mock('@/lib/misc.ts',()=>({generateRandomUUID}));
import { useOccurrenceMatches } from '@/views/base/templates/useOccurrenceMatches.ts';
import { occurrenceStatusLabel } from '@/models/schedule_occurrence.ts';
const response=(result:unknown)=>({data:{success:true,result}});
const bill:any={id:7,version:9,date:'2026-10-01',description:'rent',amountCents:6000,availableAmountCents:6000,currency:'CNY',paymentEligible:true,refundEligible:false,alreadyLinked:false};
const report=(version=1,occurrenceId=1):any=>({occurrenceId,version,amountCents:10000,amounts:{matchedAmountCents:0,remainingAmountCents:10000,overpaymentCents:0},matches:[],hasMoreMatches:false});
beforeEach(()=>{jest.resetAllMocks();generateRandomUUID.mockReturnValueOnce('operation-1').mockReturnValue('operation-2');getOccurrenceMatches.mockResolvedValue(response(report()));getOccurrenceBills.mockResolvedValue(response({items:[bill],hasMore:false}));linkOccurrenceBill.mockResolvedValue(response(report(2)));unlinkOccurrenceBill.mockResolvedValue(response(report(3)));});
describe('explicit actual bill allocation controller',()=>{
    test('history pagination refreshes on a changed source version and deduplicates stable pages',async()=>{
        const state=useOccurrenceMatches(); await state.open(1);
        getOccurrenceMatches.mockResolvedValueOnce(response({...report(),matches:[{id:1}],hasMoreMatches:true}));
        await state.loadMoreMatches(); expect(state.report.value?.matches).toHaveLength(1);
        getOccurrenceMatches.mockResolvedValueOnce(response({...report(),matches:[{id:1},{id:2}],hasMoreMatches:false}));
        await state.loadMoreMatches(); expect(state.report.value?.matches).toHaveLength(2);
        getOccurrenceMatches.mockResolvedValueOnce(response(report(3))).mockResolvedValueOnce(response({...report(3),matches:[{id:3}]}));
        await state.loadMoreMatches(); expect(getOccurrenceMatches).toHaveBeenLastCalledWith(1,0);
        expect(state.report.value?.matches.map(m=>m.id)).toEqual([3]);
    });
    test('invalid envelopes and lookup IDs never trigger mutations or erase loaded evidence',async()=>{
        const state=useOccurrenceMatches(); await state.open(-1); expect(state.error.value).toBeTruthy(); expect(getOccurrenceMatches).not.toHaveBeenCalled();
        await state.open(1); state.selectBill({...bill,availableAmountCents:null},String); expect(state.amountText.value).toBe('0');
        await state.link(()=>1); expect(linkOccurrenceBill).not.toHaveBeenCalled();
        state.selectBill(bill,String); linkOccurrenceBill.mockResolvedValueOnce({data:{success:false}}); await state.link(()=>100);
        expect(state.amountText.value).toBe('6000'); expect(state.error.value).toBeTruthy();
        for (const value of ['0','-1','1.5','9007199254740992']) { state.billIdText.value=value; await state.lookupBill(); expect(state.error.value).toBeTruthy(); }
        state.billIdText.value=''; getOccurrenceBills.mockResolvedValueOnce({data:{success:false}}); await state.lookupBill(); expect(state.bills.value).toHaveLength(1);
        getOccurrenceMatches.mockResolvedValueOnce(response(report(1,99))); await state.refresh(); expect(state.report.value?.occurrenceId).toBe(1);
        state.askUnlink({id:4,active:false} as any); expect(state.pendingUnlink.value).toBeNull();
        state.askUnlink({id:4,active:true} as any); unlinkOccurrenceBill.mockResolvedValueOnce({data:{success:false}}); await state.unlink(); expect(state.pendingUnlink.value?.id).toBe(4);
    });
    test('busy guards and late bill and mutation responses respect current period ownership',async()=>{
        const changed=jest.fn(); const scope=vue.effectScope(); const state=scope.run(()=>useOccurrenceMatches(changed)); await state.open(1);
        let finish!:(value:any)=>void;
        getOccurrenceBills.mockImplementationOnce(()=>new Promise(r=>{finish=r;})); const refresh=state.refresh();
        await Promise.resolve(); await Promise.resolve();
        await state.lookupBill(); state.selectBill(bill,String); expect(state.selectedBill.value).toBeNull();
        state.close(); finish(response({items:[bill],hasMore:true})); await refresh; expect(state.bills.value).toEqual([]);
        await state.open(1); state.selectBill({...bill,refundEligible:true},String); state.effect.value='refund';
        linkOccurrenceBill.mockImplementationOnce(()=>new Promise(r=>{finish=r;})); const link=state.link(()=>100);
        await state.link(()=>100); state.askUnlink({id:1,active:true} as any); expect(state.pendingUnlink.value).toBeNull();
        state.close(); finish(response(report(2))); await link; expect(state.report.value).toBeNull();
        await state.open(1); state.askUnlink({id:1,active:true} as any);
        unlinkOccurrenceBill.mockImplementationOnce(()=>new Promise(r=>{finish=r;})); const unlink=state.unlink();
        scope.stop(); finish(response(report(2))); await unlink; await state.open(2);
        expect(changed).toHaveBeenCalledTimes(2);
    });
    test('status labels keep unknown evidence distinct from fully matched zero',()=>{
        expect(occurrenceStatusLabel({status:'skipped',remainingAmountCents:0} as any)).toBe('Skipped');
        expect(occurrenceStatusLabel({status:'to_match',remainingAmountCents:null} as any)).toBe('Occurrence Requires Review');
        expect(occurrenceStatusLabel({status:'to_match',remainingAmountCents:0} as any)).toBe('Fully Matched');
        expect(occurrenceStatusLabel({status:'to_match',remainingAmountCents:1} as any)).toBe('To Match');
        expect(occurrenceStatusLabel({status:'pending'} as any)).toBe('Pending');
    });
    test('retries uncertain transport with same identity and separate source versions',async()=>{
        const changed=jest.fn(); const state=useOccurrenceMatches(changed); await state.open(1); state.selectBill(bill,n=>(n/100).toFixed(2));
        linkOccurrenceBill.mockRejectedValueOnce(new Error('response lost')); await state.link(s=>Number(s)*100);
        expect(state.amountText.value).toBe('60.00'); expect(state.error.value).toBeTruthy();
        await state.link(s=>Number(s)*100);
        const first=linkOccurrenceBill.mock.calls[0]!,second=linkOccurrenceBill.mock.calls[1]!;
        expect(second).toEqual(first); expect(first).toEqual([1,{operationKey:'operation-1',expectedVersion:1,billId:7,expectedBillVersion:9,amountCents:6000,effect:'payment'}]);
        expect(state.report.value?.version).toBe(2); expect(state.selectedBill.value).toBeNull(); expect(changed).toHaveBeenCalledTimes(2);
    });
    test('explicit refresh rebases tokens, invalid input stays local and unlink needs confirmation',async()=>{
        const state=useOccurrenceMatches(); await state.open(1); state.selectBill(bill,String); await state.link(()=>NaN); expect(linkOccurrenceBill).not.toHaveBeenCalled();
        getOccurrenceMatches.mockResolvedValue(response(report(4))); await state.refresh();
        state.effect.value='refund'; await state.link(()=>100); expect(linkOccurrenceBill).not.toHaveBeenCalled();
        state.effect.value='payment'; await state.link(()=>100);
        expect(linkOccurrenceBill).toHaveBeenCalledWith(1,expect.objectContaining({expectedVersion:4,amountCents:100}));
        await state.unlink(); expect(unlinkOccurrenceBill).not.toHaveBeenCalled();
        state.askUnlink({id:3,active:true} as any); await state.unlink(); expect(unlinkOccurrenceBill).toHaveBeenCalledWith(1,3,2);
    });
    test('source switching and scope disposal discard late responses',async()=>{
        const scope=vue.effectScope(); const state=scope.run(()=>useOccurrenceMatches()); let resolve!:(value:any)=>void;
        getOccurrenceMatches.mockImplementationOnce(()=>new Promise(r=>{resolve=r;})).mockResolvedValueOnce(response(report(1,2)));
        const old=state.open(1); await state.open(2); resolve(response(report())); await old; expect(state.report.value?.occurrenceId).toBe(2);
        scope.stop(); await state.refresh(); expect(getOccurrenceMatches).toHaveBeenCalledTimes(2);
    });
    test('lookup is explicit, pagination stays bounded and errors preserve loaded evidence',async()=>{
        const state=useOccurrenceMatches(); await state.open(1); state.billIdText.value='bad'; await state.lookupBill(); expect(state.error.value).toBeTruthy();
        state.billIdText.value='42'; await state.lookupBill(); expect(getOccurrenceBills).toHaveBeenLastCalledWith(1,42,0);
        getOccurrenceBills.mockResolvedValueOnce(response({items:[{...bill,id:8}],hasMore:true})); await state.loadMoreBills(); expect(state.bills.value).toHaveLength(2);
        getOccurrenceMatches.mockRejectedValueOnce(new Error('offline')); await state.refresh(); expect(state.report.value).not.toBeNull(); expect(state.error.value).toBeTruthy();
        state.close(); expect(state.report.value).toBeNull();
    });
});
