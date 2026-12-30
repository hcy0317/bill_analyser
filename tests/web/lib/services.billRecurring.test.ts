import { afterEach, describe, expect, jest, test } from '@jest/globals';

import {
    bindBillRecurringMatch,
    clearBillRecurringMatch,
    getBillRecurringCandidates
} from '@/lib/services/billRecurring.ts';

const axios = jest.requireActual<Record<'get' | 'put' | 'delete', (...args: unknown[]) => Promise<unknown>>>('axios');

afterEach(() => { jest.restoreAllMocks(); });

const operations = [
    {
        method: 'get' as const,
        args: ['bills/bill-7/recurring-candidates', { params: { toleranceDays: 3 } }],
        request: () => getBillRecurringCandidates('bill-7'),
        failurePrefix: 'Load recurring candidates failed'
    },
    {
        method: 'put' as const,
        args: ['bills/bill-7/recurring-match', { recurringId: '43' }],
        request: () => bindBillRecurringMatch('bill-7', '43'),
        failurePrefix: 'Bind recurring match failed'
    },
    {
        method: 'delete' as const,
        args: ['bills/bill-7/recurring-match', { data: {} }],
        request: () => clearBillRecurringMatch('bill-7'),
        failurePrefix: 'Clear recurring match failed'
    }
];

describe.each(operations)('bill recurring service $method', ({ method, args, request, failurePrefix }) => {
    test('uses relative paths, shared headers and object payloads for guarded writes', async () => {
        const call = jest.spyOn(axios, method).mockResolvedValueOnce({ data: { success: true } });
        await expect(request()).resolves.toBeUndefined();
        expect(call.mock.calls).toStrictEqual([args]);
    });

    test.each([
        { status: 409, data: 'recurring match conflict', reason: 'recurring match conflict' },
        { status: 422, data: { error: ' invalid ', message: 'internal' }, reason: 'invalid' },
        { status: 403, data: { message: 'denied' }, reason: 'denied' },
        { status: 502, data: '<html>proxy</html>', reason: 'Unknown error' }
    ])('reports HTTP $status and a readable reason without retrying', async ({ status, data, reason }) => {
        const call = jest.spyOn(axios, method).mockRejectedValueOnce({ isAxiosError: true, response: { status, data } });
        await expect(request()).rejects.toThrow(`${failurePrefix}: ${status} ${reason}`);
        expect(call).toHaveBeenCalledTimes(1);
    });

    test('propagates transport failures and processed authentication errors unchanged', async () => {
        for (const error of [new Error('network failure'), { processed: true }, { code: 'ERR_CANCELED' }]) {
            jest.spyOn(axios, method).mockRejectedValueOnce(error);
            await expect(request()).rejects.toBe(error);
        }
    });

    test.each([
        { error: 'operation rejected', message: 'operation rejected' },
        { error: undefined, message: 'Unknown error' },
        { error: '', message: 'Unknown error' }
    ])('rejects an unsuccessful envelope with $message', async ({ error, message }) => {
        jest.spyOn(axios, method).mockResolvedValueOnce({ data: { success: false, error } });
        await expect(request()).rejects.toThrow(message);
    });
});

test('keeps interceptor guidance when a guarded write might have completed', async () => {
    const error = {
        isAxiosError: true, message: '请先到行动中心核对', config: { billOperation: {} },
        response: { status: 503, data: { outcome: 'pending', message: 'server busy' } }
    };
    jest.spyOn(axios, 'put').mockRejectedValueOnce(error);
    await expect(bindBillRecurringMatch('bill-7', '43')).rejects.toBe(error);
});

test('forwards the candidate GET signal and returns the result unchanged', async () => {
    const { signal } = new AbortController();
    const result = {
        billId: 7,
        candidates: [{ id: 43, name: 'Utilities', matchReasons: ['same amount'] }],
        linkedRecurringId: 43,
        linkedRecurringName: null
    };
    const get = jest.spyOn(axios, 'get').mockResolvedValueOnce({ data: { success: true, result } });

    await expect(getBillRecurringCandidates('bill-7', { signal })).resolves.toBe(result);
    expect(get).toHaveBeenCalledWith('bills/bill-7/recurring-candidates', { params: { toleranceDays: 3 }, signal });
    expect((get.mock.calls[0]?.[1] as { signal: AbortSignal }).signal).toBe(signal);
});
