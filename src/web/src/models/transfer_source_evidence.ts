export interface BillTransferSource {
    role: string;
    date: string;
    amountCents: number | null;
    currency: string;
    sourceAccountId: string;
    accountName: string;
    parserId: string;
    description: string;
}

export interface BillTransferSourceEvidence {
    sourceState: 'captured' | 'unknown';
    sources: BillTransferSource[];
}

function text(value: unknown): string {
    return typeof value === 'string' ? value : '';
}

function object(value: unknown): Record<string, unknown> {
    return value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : {};
}

export function normalizeTransferSourceEvidence(value: unknown): BillTransferSourceEvidence | undefined {
    if (value === undefined || value === null) return undefined;
    const evidence = object(value);
    const raw = evidence['sources'];
    if (evidence['schema_version'] !== 1 || evidence['source_state'] !== 'captured' || !Array.isArray(raw)
        || !raw.length || raw.some(source => !source || typeof source !== 'object' || Array.isArray(source))) {
        return { sourceState: 'unknown', sources: [] };
    }
    return { sourceState: 'captured', sources: raw.map(source => {
        const record = object(source);
        const amount = record['amount_cents'];
        const currency = text(record['currency']);
        const account = record['source_account_id'];
        return {
            role: text(record['role']), date: text(record['date']),
            amountCents: typeof amount === 'number' && Number.isSafeInteger(amount) ? amount : null,
            currency: /^[A-Z]{3}$/.test(currency) ? currency : '',
            sourceAccountId: typeof account === 'number' && Number.isSafeInteger(account) ? String(account) : text(account),
            accountName: text(record['account_name']),
            parserId: text(record['parser_id']), description: text(record['description'])
        };
    }) };
}
