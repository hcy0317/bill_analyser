import { expect, test } from '@jest/globals';
import { normalizeTransferAllocationContext, buildTransferAllocationCommand, canRevokeTransferAllocation } from '@/models/transfer_allocations.ts';

function option(billId:number,role='outgoing',amount=1575) {
    return {billId,accountId:billId,role,currency:'CNY',billVersion:2,accountVersion:3,capacityMinorUnits:amount,reservedMinorUnits:0,remainingMinorUnits:amount,available:true,description:'original',date:'2026-10-04'};
}

test('allocation model preserves integer minor units and displayed versions',()=>{
    const context=normalizeTransferAllocationContext({billId:1,options:[option(1),option(2,'incoming',1000),option(3,'incoming',575)],groups:[],candidatesTruncated:true});
    const command=buildTransferAllocationCommand('op',1,context.options.map(option=>({option,amountMinorUnits:option.remainingMinorUnits})))!;
    expect(command.members.map(member=>member.amountMinorUnits)).toEqual([1575,1000,575]);
    expect(command.members[0]).toMatchObject({expectedBillVersion:2,expectedAccountVersion:3});
    expect(context.candidatesTruncated).toBe(true);
    expect(normalizeTransferAllocationContext(null).options).toEqual([]);
    for(const invalid of [{...option(1),billVersion:'2'},{...option(1),remainingMinorUnits:1.5},{...option(1),currency:'bad'},null]) {
        expect(normalizeTransferAllocationContext({options:[invalid]}).options).toEqual([]);
    }
});

test('draft allocations reject stale tokens, duplicate bills, excess, imbalance and currency mixing',()=>{
    const options=normalizeTransferAllocationContext({options:[option(1),option(2,'incoming')]}).options;
    const selected=options.map(option=>({option,amountMinorUnits:1000}));
    expect(buildTransferAllocationCommand('op',1,selected)).not.toBeNull();
    expect(buildTransferAllocationCommand('',1,selected)).toBeNull();
    expect(buildTransferAllocationCommand('op',999,selected)).toBeNull();
    expect(buildTransferAllocationCommand('op',1,[])).toBeNull();
    expect(buildTransferAllocationCommand('op',1,[selected[0]!,selected[0]!])).toBeNull();
    for(const changed of [{amountMinorUnits:0},{amountMinorUnits:-1},{amountMinorUnits:1000.5},{amountMinorUnits:1576},{amountMinorUnits:999},{option:{...options[0]!,currency:'USD'}},{option:{...options[0]!,available:false}},{option:{...options[0]!,billVersion:0}}]) {
        expect(buildTransferAllocationCommand('op',1,[{...selected[0]!,...changed},selected[1]!])).toBeNull();
    }
    const group={groupId:7,groupVersion:2,schemaVersion:2,kind:'allocation',status:'accepted'};
    expect(canRevokeTransferAllocation(group)).toBe(true);
    for(const invalid of [{...group,schemaVersion:3},{...group,status:'rejected'},{...group,groupVersion:0},{}]) expect(canRevokeTransferAllocation(invalid)).toBe(false);
});
