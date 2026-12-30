import { expect, test } from '@jest/globals';
import { buildTransferSettlementCommand } from '@/models/transfer_settlements.ts';
const option=(id:number,role:'outgoing'|'incoming',amount:number,currency='CNY')=>({billId:id,accountId:id,role,currency,billVersion:1,accountVersion:1,capacityMinorUnits:amount,reservedMinorUnits:0,remainingMinorUnits:amount,available:true,description:'',date:'2026-04-02',transactionType:role==='outgoing'?3:2});
test('settlement drafts distinguish included fees and existing fee bills with original versions',()=>{
    const choices=[{option:option(1,'outgoing',10000),amountMinorUnits:10000},{option:option(2,'incoming',9900),amountMinorUnits:9900},{option:option(3,'outgoing',50),amountMinorUnits:50,fee:true}];
    const evidence={includedFeeMinorUnits:100,feeSource:'bank statement'};
    const command=buildTransferSettlementCommand('operation',1,choices,evidence)!;
    expect(command.members).toHaveLength(2);expect(command.settlement?.externalFees).toHaveLength(1);
    expect(command.settlement?.externalFees[0]).toMatchObject({billId:3,expectedBillVersion:1,expectedAccountVersion:1});
    expect(command.settlement?.evidence).toEqual(evidence);
    expect(buildTransferSettlementCommand('operation',1,choices,{...evidence,feeSource:''})).toBeNull();
    expect(buildTransferSettlementCommand('operation',1,choices,{...evidence,includedFeeMinorUnits:101})).toBeNull();
});
test('FX drafts require explicit dated sources and never use a live/default rate',()=>{
    const choices=[{option:option(1,'outgoing',10000),amountMinorUnits:10000},{option:option(2,'incoming',1400,'USD'),amountMinorUnits:1400}];
    expect(buildTransferSettlementCommand('op',1,choices,{includedFeeMinorUnits:0,feeSource:''})).toBeNull();
    const evidence={includedFeeMinorUnits:0,feeSource:'',fx:{rate:'0.14',source:'statement',effectiveDate:'2026-04-02'}};
    expect(buildTransferSettlementCommand('op',1,choices,evidence)?.settlement?.evidence.fx).toEqual(evidence.fx);
    for(const fx of [{...evidence.fx,rate:'0'},{...evidence.fx,source:''},{...evidence.fx,effectiveDate:'2026-02-30'}]) expect(buildTransferSettlementCommand('op',1,choices,{...evidence,fx})).toBeNull();
});
