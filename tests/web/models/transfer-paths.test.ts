import { expect, test } from '@jest/globals';
import { normalizeTransferPathContext, buildTransferPathCommand, canRevokeTransferPath } from '@/models/transfer_paths.ts';

const member={billId:1,accountId:10,billVersion:1,accountVersion:1,role:'outgoing',amountMinorUnits:-100,currency:'CNY',occurredAt:1000};
const option={kind:'bill',id:1,expectedEvidence:{version:1,members:[member,{...member,accountId:20,role:'incoming',amountMinorUnits:100}]}};
test('path model retains original evidence and fails closed on unsupported identities or money',()=>{
    const context=normalizeTransferPathContext({billId:1,options:[option],paths:[],neighbors:[{billId:2,date:'today',description:'next'}],groupsTruncated:true});
    expect(context.options).toEqual([option]);expect(context.groupsTruncated).toBe(true);
    expect(buildTransferPathCommand('one',1,[context.options[0]!,{...context.options[0]!,id:2}])).not.toBeNull();
    expect(buildTransferPathCommand('one',1,[context.options[0]!,context.options[0]!])).toBeNull();
    expect(normalizeTransferPathContext(null).options).toEqual([]);
    for(const bad of [{...option,id:0},{...option,kind:'future'},{...option,expectedEvidence:{version:0,members:[]}},{...option,expectedEvidence:{version:1,members:[{...member,amountMinorUnits:NaN}]}}]) {
        expect(normalizeTransferPathContext({options:[bad]}).options).toEqual([]);
    }
    expect(canRevokeTransferPath({schemaVersion:3,kind:'path',groupId:1,groupVersion:2,status:'accepted',stale:true})).toBe(true);
    expect(canRevokeTransferPath({schemaVersion:4,kind:'path',groupId:1,groupVersion:2,status:'accepted'})).toBe(false);
});
