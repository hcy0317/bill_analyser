import { afterEach, beforeEach, expect, jest, test } from '@jest/globals';
const {effectScope,ref}=jest.requireActual('vue') as any;
const get=jest.fn<(...args:any[])=>Promise<any>>(),accept=jest.fn<(...args:any[])=>Promise<any>>(),revoke=jest.fn<(...args:any[])=>Promise<any>>();
jest.mock('@/lib/services.ts',()=>({__esModule:true,default:{getTransferPathContext:(...args:any[])=>get(...args),acceptTransferPath:(...args:any[])=>accept(...args),revokeTransferPath:(...args:any[])=>revoke(...args)}}));
jest.mock('@/lib/misc.ts',()=>({generateRandomUUID:()=> 'stable-id'}));
import {useTransferPaths} from '@/views/desktop/transactions/list/dialogs/useTransferPaths.ts';
let scope=effectScope();
const option=(id:number)=>({kind:'bill',id,expectedEvidence:{version:1,members:[{billId:id,accountId:10,role:'outgoing',amountMinorUnits:-100,billVersion:1,accountVersion:1,currency:'CNY',occurredAt:1000},{billId:id,accountId:20,role:'incoming',amountMinorUnits:100,billVersion:1,accountVersion:1,currency:'CNY',occurredAt:1000}]}});
const data={billId:1,options:[option(1),option(2)],paths:[],neighbors:[]};
const group={groupId:1,groupVersion:2,schemaVersion:3,kind:'path',status:'accepted'};
beforeEach(()=>{scope=effectScope();get.mockReset().mockResolvedValue({data:{success:true,result:data}});accept.mockReset().mockResolvedValue({data:{success:true}});revoke.mockReset().mockResolvedValue({data:{success:true}});});
afterEach(()=>scope.stop());
function setup(){const bill=ref(1),updated=jest.fn();const editor=scope.run(()=>useTransferPaths(()=>bill.value,updated));return {bill,updated,editor};}
function select(editor:any){for(const hop of editor.context.value.options)editor.add(hop);}
test('manual selection preserves order and stable retry identity without duplicate submits',async()=>{
    const {editor,updated}=setup();await editor.load();select(editor);select(editor);expect(editor.hops.value).toHaveLength(2);expect(editor.canSubmit.value).toBe(true);
    editor.remove(1);expect(editor.canSubmit.value).toBe(false);editor.add(editor.context.value.options[1]);
    let reject!:(v:any)=>void;accept.mockReturnValueOnce(new Promise((_done,failed)=>{reject=failed;}));
    const pending=editor.save();await editor.save();editor.add(editor.context.value.options[0]);editor.remove(0);expect(editor.hops.value).toHaveLength(2);
    reject(new Error('network'));await pending;expect(editor.error.value).toContain('failed');await editor.save();
    expect(accept).toHaveBeenCalledTimes(2);expect(accept.mock.calls[0]![0]).toEqual(accept.mock.calls[1]![0]);expect(updated).toHaveBeenCalledTimes(1);
    expect(accept.mock.calls[0]![0].operationId).toBe('stable-id');
});
test('load failures and late lookups cannot corrupt another bill or a newer lookup',async()=>{
    const {editor,bill}=setup();await editor.save();expect(accept).not.toHaveBeenCalled();await editor.lookup(0);expect(get).not.toHaveBeenCalled();
    editor.lookupId.value='2';await editor.lookup();expect(get).toHaveBeenLastCalledWith({billId:2});
    get.mockResolvedValueOnce({data:{success:false}});await editor.load();expect(editor.error.value).toContain('Unable');
    let reject!:(v:any)=>void;get.mockReturnValueOnce(new Promise((_done,failed)=>{reject=failed;}));const old=editor.lookup(2);await editor.load();reject(new Error('late'));await old;expect(editor.context.value.options).toHaveLength(2);
    let resolve!:(v:any)=>void;get.mockReturnValueOnce(new Promise(done=>{resolve=done;}));const pending=editor.lookup(2);bill.value=9;resolve({data:{success:true,result:data}});await pending;expect(editor.context.value.options).toEqual([]);
});
test('conflict refresh has no automatic retry, clear uses snapshot, unknown formats cannot clear',async()=>{
    const {editor}=setup();await editor.load();select(editor);accept.mockRejectedValueOnce({response:{status:409}});await editor.save();expect(accept).toHaveBeenCalledTimes(1);expect(editor.error.value).toContain('changed');expect(editor.hops.value).toEqual([]);
    await editor.clear({...group,schemaVersion:99});expect(revoke).not.toHaveBeenCalled();await editor.clear(group);expect(revoke).toHaveBeenCalledWith({groupId:1,expectedGroupVersion:2});
    revoke.mockRejectedValueOnce({response:{status:409}});await editor.clear(group);expect(editor.error.value).toContain('changed');
    revoke.mockResolvedValueOnce({data:{success:false}});await editor.clear(group);expect(editor.error.value).toContain('failed');
    await editor.load();select(editor);accept.mockResolvedValueOnce({data:{success:false}});await editor.save();expect(editor.error.value).toContain('failed');
});
test('late mutations and scope disposal never publish success into a different bill',async()=>{
    const {editor,bill,updated}=setup();await editor.load();select(editor);
    let resolve!:(v:any)=>void;accept.mockReturnValueOnce(new Promise(done=>{resolve=done;}));let pending=editor.save();bill.value=2;resolve({data:{success:true}});await pending;expect(updated).not.toHaveBeenCalled();
    revoke.mockReturnValueOnce(new Promise(done=>{resolve=done;}));pending=editor.clear(group);await editor.clear(group);bill.value=3;resolve({data:{success:true}});await pending;expect(updated).not.toHaveBeenCalled();
    await editor.load();bill.value=1;await editor.load();select(editor);
    let reject!:(v:any)=>void;accept.mockReturnValueOnce(new Promise((_done,failed)=>{reject=failed;}));pending=editor.save();scope.stop();reject({response:{status:409}});await pending;expect(updated).not.toHaveBeenCalled();
});
