import { afterEach, beforeEach, expect, jest, test } from '@jest/globals';
const { effectScope, ref } = jest.requireActual('vue') as any;
const get=jest.fn<(...args:unknown[])=>Promise<any>>();
const accept=jest.fn<(...args:unknown[])=>Promise<any>>();
const revoke=jest.fn<(...args:unknown[])=>Promise<any>>();
const mockGenerateUUID=jest.fn(()=> 'shared-operation-id');
jest.mock('@/lib/misc.ts',()=>({generateRandomUUID:()=>mockGenerateUUID()}));
jest.mock('@/lib/services.ts',()=>({__esModule:true,default:{getTransferAllocationContext:(...args:unknown[])=>get(...args),acceptTransferAllocation:(...args:unknown[])=>accept(...args),revokeTransferAllocation:(...args:unknown[])=>revoke(...args)}}));
import { useTransferAllocations } from '@/views/desktop/transactions/list/dialogs/useTransferAllocations.ts';
let scope=effectScope();
const context={billId:1,options:[1,2].map(billId=>({billId,accountId:billId,role:billId===1?'outgoing':'incoming',currency:'CNY',billVersion:3,accountVersion:4,capacityMinorUnits:12345,reservedMinorUnits:0,remainingMinorUnits:12345,available:true,description:'',date:''})),groups:[],candidatesTruncated:false,groupsTruncated:false};
beforeEach(()=>{scope=effectScope();get.mockReset().mockResolvedValue({data:{success:true,result:context}});accept.mockReset().mockResolvedValue({data:{success:true}});revoke.mockReset().mockResolvedValue({data:{success:true}});});
afterEach(()=>scope.stop());
test('production retry identity uses the shared browser-compatible UUID helper',async()=>{
    const editor=scope.run(()=>useTransferAllocations(()=>1,()=>undefined))!;
    await editor.load();for(const option of editor.context.value.options)editor.toggle(option,true);
    await editor.save();expect(mockGenerateUUID).toHaveBeenCalled();
    expect(accept).toHaveBeenCalledWith(expect.objectContaining({operationId:'shared-operation-id'}));
});
function setup(){const bill=ref(1);const updated=jest.fn();const editor=scope.run(()=>useTransferAllocations(()=>bill.value,updated,()=> 'stable-op'))!;return {bill,updated,editor};}
test('editor uses displayed versions, blocks duplicate submits, and reuses operation identity after uncertain failure',async()=>{
    const {editor,updated}=setup();await editor.load();
    for(const option of editor.context.value.options) editor.toggle(option,true);
    let reject!:(error:unknown)=>void;accept.mockReturnValueOnce(new Promise((_resolve,rejectPromise)=>{reject=rejectPromise;}));
    const pending=editor.save();await editor.save();expect(accept).toHaveBeenCalledTimes(1);
    reject(new Error('network'));await pending;
    await editor.save();expect(accept).toHaveBeenCalledTimes(2);
    expect(accept.mock.calls[0]![0]).toEqual(accept.mock.calls[1]![0]);
    expect(accept.mock.calls[0]![0]).toMatchObject({operationId:'stable-op',members:[{expectedBillVersion:3,expectedAccountVersion:4},{expectedBillVersion:3,expectedAccountVersion:4}]});
    expect(updated).toHaveBeenCalledTimes(1);
});
test('editor refreshes conflicts without automatic mutation and ignores late results from another bill',async()=>{
    const {editor,bill}=setup();await editor.load();for(const option of editor.context.value.options) editor.toggle(option,true);
    accept.mockRejectedValueOnce({response:{status:409}});await editor.save();expect(get).toHaveBeenCalledTimes(2);expect(accept).toHaveBeenCalledTimes(1);
    let resolve!:(value:any)=>void;get.mockReturnValueOnce(new Promise(done=>{resolve=done;}));const pending=editor.load();bill.value=9;
    resolve({data:{success:true,result:context}});await pending;expect(editor.context.value.options).toEqual([]);
    expect(editor.working.value).toBe(false);
});
test('revoke uses shown group version and unsupported schemas cannot mutate',async()=>{
    const {editor}=setup();await editor.clear({groupId:1,groupVersion:2,schemaVersion:9,kind:'allocation',status:'accepted'});expect(revoke).not.toHaveBeenCalled();
    await editor.clear({groupId:1,groupVersion:2,schemaVersion:2,kind:'allocation',status:'accepted'});expect(revoke).toHaveBeenCalledWith({groupId:1,expectedGroupVersion:2});
});

test('load and validation failures stay non-mutating and stale loads cannot replace newer evidence',async()=>{
    const {editor,bill}=setup();await editor.save();expect(accept).not.toHaveBeenCalled();expect(editor.error.value).not.toBe('');
    bill.value=0;await editor.load();expect(get).not.toHaveBeenCalled();
    bill.value=1;get.mockResolvedValueOnce({data:{success:false}});await editor.load();expect(editor.error.value).toBe('Unable to load transfer allocations');
    get.mockRejectedValueOnce(new Error('network'));await editor.load();expect(editor.context.value.options).toEqual([]);
    let reject!:(error:unknown)=>void;get.mockReturnValueOnce(new Promise((_done,failed)=>{reject=failed;}));
    const old=editor.load();await editor.load();reject(new Error('late'));await old;expect(editor.context.value.options).toHaveLength(2);
    editor.loading.value=true;editor.toggle(editor.context.value.options[0]!,true);expect(editor.selected.value).toEqual({});editor.loading.value=false;
    editor.toggle({...editor.context.value.options[0]!,available:false},true);expect(editor.selected.value).toEqual({});
    editor.toggle(editor.context.value.options[0]!,true);editor.toggle(editor.context.value.options[0]!,false);expect(editor.canSubmit.value).toBe(false);
});

test('clear failures refresh only conflicts and late mutations never update a different bill',async()=>{
    const {editor,bill,updated}=setup();const group={groupId:7,groupVersion:2,schemaVersion:2,kind:'allocation',status:'accepted'};
    revoke.mockResolvedValueOnce({data:{success:false}});await editor.clear(group);expect(editor.error.value).toContain('failed');
    revoke.mockRejectedValueOnce({response:{status:409}});await editor.clear(group);expect(get).toHaveBeenCalledTimes(1);
    let resolve!:(value:any)=>void;revoke.mockReturnValueOnce(new Promise(done=>{resolve=done;}));const pending=editor.clear(group);await editor.clear(group);
    expect(revoke).toHaveBeenCalledTimes(3);bill.value=9;resolve({data:{success:true}});await pending;expect(updated).not.toHaveBeenCalled();
    get.mockResolvedValue({data:{success:true,result:context}});bill.value=1;await editor.load();for(const option of editor.context.value.options)editor.toggle(option,true);
    accept.mockResolvedValueOnce({data:{success:false}});await editor.save();expect(editor.error.value).toContain('failed');
    let reject!:(error:any)=>void;accept.mockReturnValueOnce(new Promise((_done,failed)=>{reject=failed;}));const save=editor.save();bill.value=9;reject({response:{status:409}});await save;
    expect(editor.error.value).toBe('');expect(updated).not.toHaveBeenCalled();
});

test('settlement editor separates existing fee bills and preserves drafts on evidence validation errors',async()=>{
    const {editor}=setup();
    const items=[{...context.options[0],billId:1,accountId:10,role:'outgoing',transactionType:3,capacityMinorUnits:10000,remainingMinorUnits:10000},{...context.options[1],billId:2,accountId:20,role:'incoming',transactionType:2,capacityMinorUnits:9900,remainingMinorUnits:9900},{...context.options[0],billId:3,accountId:10,role:'outgoing',transactionType:3,capacityMinorUnits:50,remainingMinorUnits:50}];
    get.mockResolvedValue({data:{success:true,result:{...context,options:items}}});
    await editor.load();editor.settlementEnabled.value=true;
    for(const option of editor.context.value.options)editor.toggle(option,true);
    editor.toggleFee(editor.context.value.options[2]!,true);editor.includedFeeMinorUnits.value=100;editor.feeSource.value='bank statement';
    expect(editor.canSubmit.value).toBe(true);expect(editor.draft.value?.settlement?.externalFees).toHaveLength(1);
    accept.mockRejectedValueOnce({response:{status:400}});await editor.save();expect(editor.error.value).toContain('Review original');expect(get).toHaveBeenCalledTimes(1);expect(editor.includedFeeMinorUnits.value).toBe(100);
    editor.toggleFee({...editor.context.value.options[0]!,transactionType:4},true);expect(editor.asFees.value['1:10:outgoing']).toBeUndefined();
    editor.settlementEnabled.value=false;expect(editor.selected.value).toEqual({});
});

test('historical FX evidence is scoped to selected currencies and retry identities include that evidence',async()=>{
    const bill=ref(1);let next=0;const editor=scope.run(()=>useTransferAllocations(()=>bill.value,()=>undefined,()=>`fx-op-${++next}`))!;
    const items=[{...context.options[0],billId:1,accountId:10,role:'outgoing',transactionType:4,destinationLeg:false,capacityMinorUnits:10000,remainingMinorUnits:10000},{...context.options[1],billId:1,accountId:20,role:'incoming',currency:'USD',transactionType:4,destinationLeg:true,destinationAmountExplicit:true,capacityMinorUnits:1400,remainingMinorUnits:1400}];
    get.mockResolvedValue({data:{success:true,result:{...context,options:items}}});await editor.load();editor.settlementEnabled.value=true;
    for(const option of editor.context.value.options)editor.toggle(option,true);
    expect(editor.foreign.value).toBe(true);expect(editor.canSubmit.value).toBe(false);
    editor.fxRate.value='0.14';editor.fxSource.value='statement one';editor.fxDate.value='2026-04-02';expect(editor.canSubmit.value).toBe(true);
    accept.mockRejectedValueOnce(new Error('uncertain network'));await editor.save();
    editor.fxSource.value='statement two';await editor.save();
    expect(accept.mock.calls[0]![0]).toMatchObject({operationId:'fx-op-1',settlement:{evidence:{fx:{source:'statement one'}}}});
    expect(accept.mock.calls[1]![0]).toMatchObject({operationId:'fx-op-2',settlement:{evidence:{fx:{source:'statement two'}}}});
    bill.value=2;expect(editor.settlementEnabled.value).toBe(false);expect(editor.fxRate.value).toBe('');
});
