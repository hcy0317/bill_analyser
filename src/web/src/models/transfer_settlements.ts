import type { TransferAllocationCommand, TransferAllocationOption } from './transfer_allocations.ts';

export interface TransferSettlementEvidence {
    includedFeeMinorUnits: number;
    feeSource: string;
    fx?: { rate: string; source: string; effectiveDate: string };
}
export interface TransferSettlementChoice { option: TransferAllocationOption; amountMinorUnits: number; fee?: boolean }

const positive = (value: number): boolean => Number.isSafeInteger(value) && value > 0;
const validSource = (value: string): boolean => !!value.trim() && value.length <= 500 && !/[\u0000-\u001f\u007f]/.test(value);
function validFx(fx: TransferSettlementEvidence['fx']): boolean {
    if (!fx || !validSource(fx.source) || fx.rate.length > 32 || !/^\d+(?:\.\d{1,12})?$/.test(fx.rate) || !Number.isFinite(Number(fx.rate)) || Number(fx.rate) <= 0 || !/^\d{4}-\d{2}-\d{2}$/.test(fx.effectiveDate)) return false;
    const date = new Date(`${fx.effectiveDate}T00:00:00Z`);
    return Number.isFinite(date.getTime()) && date.toISOString().slice(0, 10) === fx.effectiveDate;
}

/** Preserve original snapshots; exact FX/fee conservation is owned by the server policy. */
export function buildTransferSettlementCommand(operationId: string, anchor: number, selection: TransferSettlementChoice[], evidence: TransferSettlementEvidence): TransferAllocationCommand | null {
    if (!operationId.trim() || operationId.length > 128 || selection.length < 2 || selection.length > 20 || !selection.some(item => item.option.billId === anchor) ||
        !Number.isSafeInteger(evidence.includedFeeMinorUnits) || evidence.includedFeeMinorUnits < 0) return null;
    const members: TransferAllocationCommand['members'] = [], fees: TransferAllocationCommand['members'] = [];
    const principalBills = new Set<number>(), feeBills = new Set<number>(), identities = new Set<string>();
    const currencies = [new Set<string>(), new Set<string>()], accounts = [new Set<number>(), new Set<number>()];
    const counts = [0, 0], totals = [0, 0];
    for (const { option, amountMinorUnits, fee } of selection) {
        if (!option.available || ![option.billId, option.accountId, option.billVersion, option.accountVersion, amountMinorUnits].every(positive) || amountMinorUnits > option.remainingMinorUnits ||
            !/^[A-Z]{3}$/.test(option.currency) || !['outgoing', 'incoming'].includes(option.role)) return null;
        const member = { billId: option.billId, accountId: option.accountId, role: option.role, amountMinorUnits, expectedBillVersion: option.billVersion, expectedAccountVersion: option.accountVersion };
        if (fee) {
            if (option.transactionType !== 3 || option.role !== 'outgoing' || feeBills.has(option.billId)) return null;
            feeBills.add(option.billId); fees.push(member);
        } else {
            const key = `${option.billId}:${option.role}`;
            if (identities.has(key)) return null;
            identities.add(key); principalBills.add(option.billId); members.push(member);
            const side = option.role === 'outgoing' ? 0 : 1;
            accounts[side]!.add(option.accountId); currencies[side]!.add(option.currency); counts[side]!++; totals[side]! += amountMinorUnits;
            if (!Number.isSafeInteger(totals[side])) return null;
        }
    }
    if (!counts[0] || !counts[1] || (counts[0] > 1 && counts[1] > 1) || currencies.some(side => side.size !== 1) ||
        [...accounts[0]!].some(id => accounts[1]!.has(id)) || [...feeBills].some(id => principalBills.has(id)) || evidence.includedFeeMinorUnits >= totals[0]!) return null;
    if ((fees.length || evidence.includedFeeMinorUnits) && !validSource(evidence.feeSource)) return null;
    const foreign = [...currencies[0]!][0] !== [...currencies[1]!][0];
    if (foreign ? !validFx(evidence.fx) || selection.some(item => !item.fee && item.option.destinationLeg && !item.option.destinationAmountExplicit)
        : !!evidence.fx || totals[0]! - evidence.includedFeeMinorUnits !== totals[1]) return null;
    return { operationId: operationId.trim(), members, settlement: { evidence: JSON.parse(JSON.stringify(evidence)) as TransferSettlementEvidence, externalFees: fees } };
}
