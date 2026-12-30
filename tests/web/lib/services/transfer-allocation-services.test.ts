import { beforeEach, expect, jest, test } from '@jest/globals';
const get=jest.fn<(...args:unknown[])=>Promise<unknown>>();
const post=jest.fn<(...args:unknown[])=>Promise<unknown>>();
const remove=jest.fn<(...args:unknown[])=>Promise<unknown>>();
jest.mock('axios',()=>({__esModule:true,default:{get:(...args:unknown[])=>get(...args),post:(...args:unknown[])=>post(...args),delete:(...args:unknown[])=>remove(...args)}}));
import services from '@/lib/services/transferAllocations.ts';
beforeEach(()=>{for(const mock of [get,post,remove]) mock.mockReset().mockResolvedValue({data:{success:true,data:{group:{groupId:7},replayed:false}}});});
test('allocation services use canonical paths and preserve original version snapshots',async()=>{
    get.mockResolvedValueOnce({data:{success:true,data:{billId:5,options:[],groups:[]}}});
    expect((await services.getTransferAllocationContext({billId:5})).data.result.billId).toBe(5);
    expect(get).toHaveBeenCalledWith('matching/bills/5/transfer-allocations');
    const command={operationId:'original',members:[{billId:5,accountId:10,role:'outgoing' as const,amountMinorUnits:12345,expectedBillVersion:3,expectedAccountVersion:4}]};
    await services.acceptTransferAllocation(command);
    expect(post).toHaveBeenCalledWith('matching/transfer-allocations',command);
    await services.revokeTransferAllocation({groupId:7,expectedGroupVersion:2});
    expect(remove).toHaveBeenCalledWith('matching/transfer-allocations/7',{data:{expectedGroupVersion:2}});
});
