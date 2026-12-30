import { describe, expect, test } from '@jest/globals';

import {
    buildAnomalyActionTarget,
    DISMISSED_ANOMALIES_STORAGE_PREFIX,
    filterVisibleAnomalies,
    getDismissedAnomaliesStorageKey,
    loadDismissedAnomalyKeys,
    normalizeRecoverableImportActions,
    normalizeActionCenterAnomalyResponse,
    resolveDismissedAnomaliesScope,
    saveDismissedAnomalyKeys,
    summarizeActionCenter,
    writeRecoveryStateColor,
    writeRecoveryStateHint,
    writeRecoveryStateLabel
} from '@/views/base/action-center/actionCenterModel.ts';

describe('action center model', () => {
    test('one source fact has a stable identity independent of input order or repeated detection', () => {
        const response = normalizeActionCenterAnomalyResponse({ anomalies: [
            { type: 'duplicate_charge', billIds: [9, 3, 9], dates: ['2026-10-03', '2026-10-02'] },
            { type: 'duplicate_charge', billIds: [3, 9], dates: ['2026-10-02', '2026-10-03'] },
            { type: 'large_transaction', billId: 4 },
            { type: 'large_transaction', billId: 4 },
            { type: 'future_kind', billId: 4 }
        ] });
        expect(response.items.map(item => item.key)).toEqual(['duplicate_charge:3:9', 'large_transaction:4']);
        expect(response.items[0]?.occurredOn).toBe('2026-10-03');
        expect(response.totalCount).toBe(2);
    });

    test('recoverable import actions use source session identity and current source state only', () => {
        const session = { session_id: 'source-1', status: 'preview', session_version: 2, preview_count: 10, created_at: '2026-10-03' };
        expect(normalizeRecoverableImportActions([
            session, { ...session, session_version: 3, preview_count: 12 },
            { ...session, session_id: 'done', status: 'confirmed' },
            { ...session, session_id: 'cancelled', status: 'cancelled' },
            { ...session, session_id: '', preview_count: 0 },
            { ...session, session_id: 'unknown', status: 'future' },
            null
        ])).toEqual([{ key: 'import:source-1', sessionId: 'source-1', version: 3, previewCount: 12, createdAt: '2026-10-03' }]);
        expect(normalizeRecoverableImportActions(null)).toEqual([]);
    });
    test('normalizes typed anomaly items and rejects malformed identifiers and amounts', () => {
        const result = normalizeActionCenterAnomalyResponse({
            anomalies: [
                {
                    type: 'large_transaction',
                    severity: 'warning',
                    billId: 41,
                    date: '2026-08-12',
                    amountCents: 12_345,
                    category: '餐饮',
                    message: 'large'
                },
                {
                    type: 'duplicate_charge',
                    severity: 'info',
                    billIds: [42, '43', -1, 'bad'],
                    dates: ['2026-08-10', '2026-08-11'],
                    amountCents: '5000',
                    counterparty: 'Coffee',
                    message: 'duplicate'
                },
                {
                    type: 'category_spike',
                    severity: 'warning',
                    month: '2026-08',
                    currentAmountCents: 88_000,
                    category: '交通',
                    message: 'spike'
                }
            ],
            totalCount: 3,
            analyzedBills: 120,
            analyzedMonths: 6,
            startDate: '2026-03-01',
            endDate: '2026-08-12'
        });

        expect(result.items).toEqual([
            expect.objectContaining({
                key: 'large_transaction:41',
                type: 'large_transaction',
                billIds: [41],
                amountCents: 12_345,
                occurredOn: '2026-08-12'
            }),
            expect.objectContaining({
                key: 'duplicate_charge:42:43',
                type: 'duplicate_charge',
                billIds: [42, 43],
                amountCents: 5_000,
                occurredOn: '2026-08-11'
            }),
            expect.objectContaining({
                key: 'category_spike:2026-08:交通',
                type: 'category_spike',
                billIds: [],
                amountCents: 88_000,
                occurredOn: '2026-08'
            })
        ]);
        expect(result.totalCount).toBe(3);
        expect(result.analyzedBills).toBe(120);
    });

    test('builds platform-specific review targets without inventing unsupported bill filters', () => {
        const large = normalizeActionCenterAnomalyResponse({
            anomalies: [{
                type: 'large_transaction', billId: 41, date: '2026-08-12',
                amountCents: 12_345, description: 'Coffee'
            }]
        }).items[0]!;
        const duplicate = normalizeActionCenterAnomalyResponse({
            anomalies: [{
                type: 'duplicate_charge', billIds: [42, 43], dates: ['2026-08-10', '2026-08-11'],
                amountCents: 5_000, counterparty: 'Coffee'
            }]
        }).items[0]!;
        const spike = normalizeActionCenterAnomalyResponse({
            anomalies: [{
                type: 'category_spike', month: '2026-08', category: '交通', currentAmountCents: 88_000
            }]
        }).items[0]!;

        expect(buildAnomalyActionTarget(large, 'desktop')).toEqual({
            path: '/transaction/list',
            query: { keyword: 'Coffee' }
        });
        expect(buildAnomalyActionTarget(duplicate, 'mobile')).toBe('/transaction/list?keyword=Coffee');
        expect(buildAnomalyActionTarget(spike, 'desktop')).toEqual({
            path: '/statistics/transaction'
        });
    });

    test('summarizes actionable anomaly and recurring work', () => {
        expect(summarizeActionCenter({ anomalyCount: 4, recurringCount: 3 })).toEqual({
            total: 7,
            anomalyCount: 4,
            recurringCount: 3,
            importCount: 0,
            writeRecoveryCount: 0,
            hasWork: true
        });
        expect(summarizeActionCenter({ anomalyCount: 0, recurringCount: 0, writeRecoveryCount: 2 })).toEqual({
            total: 2,
            anomalyCount: 0,
            recurringCount: 0,
            importCount: 0,
            writeRecoveryCount: 2,
            hasWork: true
        });
        expect(summarizeActionCenter({ anomalyCount: -1, recurringCount: Number.NaN }).hasWork).toBe(false);
    });

    test('maps every write recovery state to localized label, hint, and severity color', () => {
        expect(writeRecoveryStateLabel({ state: 'completed', statusCode: 201 })).toEqual({
            key: 'Write receipt completed',
            params: { status: 201 }
        });
        expect(writeRecoveryStateLabel({ state: 'completed', statusCode: null })).toEqual({
            key: 'Write receipt completed',
            params: { status: 200 }
        });
        expect(writeRecoveryStateLabel({ state: 'completed_error', statusCode: 502 })).toEqual({
            key: 'Write receipt server error',
            params: { status: 502 }
        });
        expect(writeRecoveryStateLabel({ state: 'completed_error', statusCode: null })).toEqual({
            key: 'Write receipt server error',
            params: { status: 500 }
        });
        expect(writeRecoveryStateLabel({ state: 'pending', statusCode: null })).toEqual({ key: 'Write receipt pending' });
        expect(writeRecoveryStateLabel({ state: 'unverified', statusCode: null })).toEqual({ key: 'Write receipt unverified' });

        expect(writeRecoveryStateColor('completed')).toBe('success');
        expect(writeRecoveryStateColor('pending')).toBe('warning');
        expect(writeRecoveryStateColor('completed_error')).toBe('error');
        expect(writeRecoveryStateColor('unverified')).toBe('error');

        expect(writeRecoveryStateHint('completed')).toContain('without duplicates');
        expect(writeRecoveryStateHint('completed_error')).toContain('returned an error');
        expect(writeRecoveryStateHint('pending')).toContain('still unconfirmed');
        expect(writeRecoveryStateHint('unverified')).toContain('Unable to verify');
    });

    test('resolves per-user dismissed anomaly storage keys and isolates users without cross-user leakage', () => {
        expect(DISMISSED_ANOMALIES_STORAGE_PREFIX).toBe('ebk_dismissed_anomalies:');
        expect(resolveDismissedAnomaliesScope({ username: ' alice ', id: '1' })).toBe('user:alice');
        expect(resolveDismissedAnomaliesScope({ username: '', id: ' 42 ' })).toBe('id:42');
        expect(resolveDismissedAnomaliesScope({ id: 7 })).toBe('id:7');
        expect(resolveDismissedAnomaliesScope({ id: -1 })).toBeNull();
        expect(resolveDismissedAnomaliesScope(null)).toBeNull();

        expect(getDismissedAnomaliesStorageKey('user:alice')).toBe('ebk_dismissed_anomalies:user:alice');
        expect(getDismissedAnomaliesStorageKey('   ')).toBeNull();
        expect(getDismissedAnomaliesStorageKey(null)).toBeNull();

        const backing = new Map<string, string>();
        const storage = {
            getItem: (key: string) => backing.get(key) ?? null,
            setItem: (key: string, value: string) => { backing.set(key, value); },
            removeItem: (key: string) => { backing.delete(key); }
        };

        expect(saveDismissedAnomalyKeys('user:alice', ['large_transaction:1', ' large_transaction:1 ', ''], storage)).toEqual(['large_transaction:1']);
        expect(loadDismissedAnomalyKeys('user:alice', storage)).toEqual(['large_transaction:1']);
        expect(loadDismissedAnomalyKeys('user:bob', storage)).toEqual([]);

        // Saving with null scope returns normalized keys in memory without persisting to any shared storage key
        expect(saveDismissedAnomalyKeys(null, ['large_transaction:2'], storage)).toEqual(['large_transaction:2']);
        expect(Array.from(backing.keys())).toEqual(['ebk_dismissed_anomalies:user:alice']);
        expect(loadDismissedAnomalyKeys(null, storage)).toEqual([]);

        // Saving empty list removes storage entry cleanly
        expect(saveDismissedAnomalyKeys('user:alice', [], storage)).toEqual([]);
        expect(backing.has('ebk_dismissed_anomalies:user:alice')).toBe(false);
    });

    test('handles corrupted or throwing storage safely and filters visible anomalies consistently', () => {
        const badStorage = {
            getItem: (key: string) => key.endsWith('bad-json') ? '{not-json' : JSON.stringify({ notArray: true }),
            setItem: () => { throw new Error('quota exceeded'); },
            removeItem: () => { throw new Error('storage blocked'); }
        };
        expect(loadDismissedAnomalyKeys('bad-json', badStorage)).toEqual([]);
        expect(loadDismissedAnomalyKeys('not-array', badStorage)).toEqual([]);
        expect(saveDismissedAnomalyKeys('user:alice', ['k1'], badStorage)).toEqual(['k1']);
        expect(saveDismissedAnomalyKeys('user:alice', [], badStorage)).toEqual([]);
        expect(loadDismissedAnomalyKeys('user:alice', null)).toEqual([]);
        expect(saveDismissedAnomalyKeys('user:alice', ['k1'], null)).toEqual(['k1']);

        const anomalies = normalizeActionCenterAnomalyResponse({
            anomalies: [
                { type: 'large_transaction', billId: 1, amountCents: 1000, date: '2026-08-01' },
                { type: 'large_transaction', billId: 2, amountCents: 2000, date: '2026-08-02' }
            ]
        }).items;
        expect(filterVisibleAnomalies(anomalies, []).map(item => item.key)).toEqual(['large_transaction:1', 'large_transaction:2']);
        expect(filterVisibleAnomalies(anomalies, ['large_transaction:1']).map(item => item.key)).toEqual(['large_transaction:2']);
        expect(filterVisibleAnomalies(anomalies, new Set(['large_transaction:2'])).map(item => item.key)).toEqual(['large_transaction:1']);
    });
});
