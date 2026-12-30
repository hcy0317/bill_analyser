import type { TransferSettlementEvidence } from './transfer_settlements.ts';

export interface TransferAllocationOption {
    billId: number;
    accountId: number;
    role: 'outgoing' | 'incoming';
    currency: string;
    billVersion: number;
    accountVersion: number;
    capacityMinorUnits: number;
    reservedMinorUnits: number;
    remainingMinorUnits: number;
    available: boolean;
    description: string;
    date: string;
    transactionType?: number;
    destinationLeg?: boolean;
    destinationAmountExplicit?: boolean;
}

export interface TransferAllocationCommand {
    operationId: string;
    members: Array<{
        billId: number; accountId: number; role: 'outgoing' | 'incoming'; amountMinorUnits: number;
        expectedBillVersion: number; expectedAccountVersion: number;
    }>;
    settlement?: { evidence: TransferSettlementEvidence; externalFees: TransferAllocationCommand['members'] };
}

export interface TransferAllocationContext {
    billId: number;
    options: TransferAllocationOption[];
    groups: Record<string, unknown>[];
    candidatesTruncated: boolean;
    groupsTruncated: boolean;
}

function record(value: unknown): Record<string, unknown> {
    return value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : {};
}

function positive(value: unknown): value is number {
    return typeof value === 'number' && Number.isSafeInteger(value) && value > 0;
}

export function normalizeTransferAllocationContext(value: unknown): TransferAllocationContext {
    const raw = record(value);
    const options: TransferAllocationOption[] = [];
    for (const value of Array.isArray(raw['options']) ? raw['options'] : []) {
        const item = record(value);
        if (!['billId', 'accountId', 'billVersion', 'accountVersion'].every(key => positive(item[key])) ||
            !['capacityMinorUnits', 'reservedMinorUnits', 'remainingMinorUnits'].every(key => typeof item[key] === 'number' && Number.isSafeInteger(item[key]) && item[key] >= 0) ||
            !['outgoing', 'incoming'].includes(String(item['role'])) || typeof item['currency'] !== 'string' || !/^[A-Z]{3}$/.test(item['currency'])) continue;
        options.push({
            billId: Number(item['billId']), accountId: Number(item['accountId']), role: item['role'] as TransferAllocationOption['role'],
            billVersion: Number(item['billVersion']), accountVersion: Number(item['accountVersion']), currency: item['currency'],
            capacityMinorUnits: Number(item['capacityMinorUnits']), reservedMinorUnits: Number(item['reservedMinorUnits']), remainingMinorUnits: Number(item['remainingMinorUnits']),
            available: item['available'] === true, description: typeof item['description'] === 'string' ? item['description'] : '', date: typeof item['date'] === 'string' ? item['date'] : '',
            ...(typeof item['transactionType'] === 'number' ? { transactionType: item['transactionType'] } : {}),
            ...(typeof item['destinationLeg'] === 'boolean' ? { destinationLeg: item['destinationLeg'] } : {}),
            ...(typeof item['destinationAmountExplicit'] === 'boolean' ? { destinationAmountExplicit: item['destinationAmountExplicit'] } : {})
        });
    }
    return { billId: positive(raw['billId']) ? raw['billId'] : 0, options,
        groups: Array.isArray(raw['groups']) ? raw['groups'].map(record) : [],
        candidatesTruncated: raw['candidatesTruncated'] === true, groupsTruncated: raw['groupsTruncated'] === true };
}

export function buildTransferAllocationCommand(operationId: string, anchorBillId: number,
    selection: Array<{ option: TransferAllocationOption; amountMinorUnits: number }>): TransferAllocationCommand | null {
    if (!operationId.trim() || operationId.length > 128 || selection.length < 2 || selection.length > 20 || !selection.some(item => item.option.billId === anchorBillId)) return null;
    const bills = new Set<number>();
    const accounts = [new Set<number>(), new Set<number>()];
    const counts = [0, 0];
    const totals = [0, 0];
    const currency = selection[0]!.option.currency;
    const members: TransferAllocationCommand['members'] = [];
    for (const { option, amountMinorUnits } of selection) {
        if (!option.available || !positive(option.billId) || !positive(option.accountId) || !positive(option.billVersion) || !positive(option.accountVersion) ||
            !positive(amountMinorUnits) || amountMinorUnits > option.remainingMinorUnits || bills.has(option.billId) || option.currency !== currency || !/^[A-Z]{3}$/.test(currency)) return null;
        bills.add(option.billId);
        const side = option.role === 'outgoing' ? 0 : 1;
        accounts[side]!.add(option.accountId); counts[side]! += 1; totals[side]! += amountMinorUnits;
        if (!Number.isSafeInteger(totals[side])) return null;
        members.push({ billId: option.billId, accountId: option.accountId, role: option.role, amountMinorUnits,
            expectedBillVersion: option.billVersion, expectedAccountVersion: option.accountVersion });
    }
    if (!counts[0] || !counts[1] || (counts[0] > 1 && counts[1] > 1) || totals[0] !== totals[1] || [...accounts[0]!].some(id => accounts[1]!.has(id))) return null;
    return { operationId: operationId.trim(), members: members.sort((a, b) => a.billId - b.billId) };
}

export function canRevokeTransferAllocation(group: Record<string, unknown>): boolean {
    return ((group['schemaVersion'] === 2 && group['kind'] === 'allocation') || (group['schemaVersion'] === 4 && group['kind'] === 'settlement')) && group['status'] === 'accepted' && positive(group['groupId']) && positive(group['groupVersion']);
}

export function transferAllocationOptionKey(option: TransferAllocationOption): string {
    return `${option.billId}:${option.accountId}:${option.role}`;
}
