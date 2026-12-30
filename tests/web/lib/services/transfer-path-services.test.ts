import { expect, jest, test } from '@jest/globals';
const get=jest.fn<(...args:unknown[])=>Promise<unknown>>();
const post=jest.fn<(...args:unknown[])=>Promise<unknown>>();
const remove=jest.fn<(...args:unknown[])=>Promise<unknown>>();
jest.mock('axios',()=>({__esModule:true,default:{get:(...args:unknown[])=>get(...args),post:(...args:unknown[])=>post(...args),delete:(...args:unknown[])=>remove(...args)}}));
import services from '@/lib/services/transferPaths.ts';
test('path services preserve snapshots and explicit revoke version',async()=>{
    get.mockResolvedValue({data:{success:true,data:{billId:1,options:[],paths:[]}}});
    post.mockResolvedValue({data:{success:true,data:{group:{groupId:7}}}});remove.mockResolvedValue({data:{success:true,data:{group:{groupId:7}}}});
    expect((await services.getTransferPathContext({billId:1})).data.result.billId).toBe(1);
    expect(get).toHaveBeenCalledWith('matching/bills/1/transfer-paths');
    const command={operationId:'stable',hops:[]};await services.acceptTransferPath(command);
    expect(post).toHaveBeenCalledWith('matching/transfer-paths',command);
    await services.revokeTransferPath({groupId:7,expectedGroupVersion:2});
    expect(remove).toHaveBeenCalledWith('matching/transfer-paths/7',{data:{expectedGroupVersion:2}});
});
