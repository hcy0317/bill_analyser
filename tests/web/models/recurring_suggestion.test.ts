import { describe, expect, test } from '@jest/globals';

import { normalizeSuggestionsResponse, normalizeDetectResponse, getFrequencyLabel, getConfidenceColor } from '@/models/recurring_suggestion.ts';

describe('recurring suggestion model helpers', () => {
    test('normalizes malformed source fields conservatively without manufacturing pending state', () => {
        expect(normalizeSuggestionsResponse(null)).toEqual({ items: [], total: 0 });
        const items = normalizeSuggestionsResponse({ total: 'bad', items: [
            { id: 3, sourceAccountId: '4', destinationAccountId: 5, amountCents: 1, status: 'future' },
            { id: 4, sourceAccountId: '-1', amountCents: '99999999999999999999' },
            null
        ] }).items;
        expect(items[0]).toMatchObject({ sourceAccountId: 4, destinationAccountId: '5', amountCents: 1, status: 'future' });
        expect(items[1]).toMatchObject({ sourceAccountId: null, amountCents: 0, status: '' });
        expect(items[2]).toMatchObject({ id: 0, status: '' });
    });

    test('detection and display helpers preserve source counts and established thresholds', () => {
        expect(normalizeDetectResponse({ detected: '3', created: 1, updated: 'bad', skipped: null })).toEqual({ detected: 3, created: 1, updated: 0, skipped: 0 });
        expect(['weekly', 'biweekly', 'monthly', 'bimonthly', 'quarterly', 'semiannual', 'annual', 'future'].map(getFrequencyLabel)).toEqual(['每周', '每两周', '每月', '每两月', '每季度', '每半年', '每年', 'future']);
        expect([0.8, 0.5, 0.49].map(getConfidenceColor)).toEqual(['success', 'warning', 'error']);
    });
    test('normalizes explicit integer cents from recurring suggestions', () => {
        const response = normalizeSuggestionsResponse({
            total: '1',
            items: [{
                id: '7',
                patternHash: 'hash',
                name: '房租',
                type: 'expense',
                amount_cents: '123456',
                sampleBillIds: ['1', 2],
                status: ''
            }]
        });

        expect(response.total).toBe(1);
        expect(response.items[0]).toMatchObject({
            id: 7,
            amountCents: 123456,
            sampleBillIds: [1, 2],
            status: ''
        });
    });

    test.each([
        ['decimal number', 12.34],
        ['decimal string', '12.34'],
        ['boolean', true],
        ['object', {}]
    ])('rejects non-integer recurring suggestion cents: %s', (_name, value) => {
        const response = normalizeSuggestionsResponse({
            items: [{
                id: 1,
                amountCents: value
            }]
        });

        expect(response.items[0]!.amountCents).toBe(0);
    });
});
