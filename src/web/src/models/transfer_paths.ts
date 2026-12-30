export interface TransferPathMember extends Record<string, unknown> {
    billId: number; accountId: number; billVersion: number; accountVersion: number;
    role: 'outgoing' | 'incoming'; amountMinorUnits: number; currency: string; occurredAt: number;
}
export interface TransferPathSelection {
    kind: 'bill' | 'group'; id: number;
    expectedEvidence: { version: number; members: TransferPathMember[] };
}
export interface TransferPathContext {
    billId: number; options: TransferPathSelection[]; paths: Record<string, unknown>[];
    neighbors: { billId: number; description: string; date: string }[];
    groupsTruncated: boolean; candidatesTruncated: boolean;
}
export interface TransferPathCommand { operationId: string; hops: TransferPathSelection[] }

const record = (value: unknown): Record<string, unknown> => value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : {};
const positive = (value: unknown): value is number => typeof value === 'number' && Number.isSafeInteger(value) && value > 0;
export const transferPathKey = (hop: TransferPathSelection): string => `${hop.kind}:${hop.id}`;

export function normalizeTransferPathContext(value: unknown): TransferPathContext {
    const raw = record(value);
    const options: TransferPathSelection[] = [];
    for (const candidate of Array.isArray(raw['options']) ? raw['options'] : []) {
        const option = record(candidate), evidence = record(option['expectedEvidence']);
        const members = evidence['members'];
        if (!['bill', 'group'].includes(String(option['kind'])) || !positive(option['id']) || !positive(evidence['version']) ||
            !Array.isArray(members) || members.length < 2 || members.length > 20 || members.some(value => {
                const member = record(value);
                return !['billId', 'accountId', 'billVersion', 'accountVersion'].every(key => positive(member[key])) ||
                    !['outgoing', 'incoming'].includes(String(member['role'])) || !Number.isSafeInteger(member['amountMinorUnits']) || member['amountMinorUnits'] === 0 ||
                    !Number.isSafeInteger(member['occurredAt']) || typeof member['currency'] !== 'string' || !/^[A-Z]{3}$/.test(member['currency']);
            })) continue;
        // Preserve the complete original server snapshot, including provenance and capacity.
        options.push(JSON.parse(JSON.stringify(option)) as TransferPathSelection);
    }
    const neighbors: TransferPathContext['neighbors'] = [];
    for (const value of Array.isArray(raw['neighbors']) ? raw['neighbors'] : []) {
        const item = record(value);
        if (positive(item['billId'])) neighbors.push({ billId: item['billId'], description: typeof item['description'] === 'string' ? item['description'] : '', date: typeof item['date'] === 'string' ? item['date'] : '' });
    }
    return { billId: positive(raw['billId']) ? raw['billId'] : 0, options, neighbors,
        paths: Array.isArray(raw['paths']) ? raw['paths'].map(record) : [], groupsTruncated: raw['groupsTruncated'] === true, candidatesTruncated: raw['candidatesTruncated'] === true };
}

export function buildTransferPathCommand(operationId: string, anchor: number, hops: TransferPathSelection[]): TransferPathCommand | null {
    if (!operationId.trim() || operationId.length > 128 || hops.length < 2 || hops.length > 20 ||
        new Set(hops.map(transferPathKey)).size !== hops.length || !hops.some(hop => hop.expectedEvidence.members.some(member => member.billId === anchor)) ||
        normalizeTransferPathContext({ options: hops }).options.length !== hops.length) return null;
    return { operationId: operationId.trim(), hops: JSON.parse(JSON.stringify(hops)) as TransferPathSelection[] };
}

export function canRevokeTransferPath(group: Record<string, unknown>): boolean {
    return group['schemaVersion'] === 3 && group['kind'] === 'path' && group['status'] === 'accepted' && positive(group['groupId']) && positive(group['groupVersion']);
}
