import { afterEach, beforeEach, describe, expect, jest, test } from '@jest/globals';
import { requestImportDedup } from '@/lib/services/importDedup.ts';
import { fetchImportStage } from '@/lib/services/importStageTransport.ts';

const axios = jest.requireActual<{
    request: (config: { data?: unknown; signal: AbortSignal }) => Promise<unknown>;
    CanceledError: new () => Error;
}>('axios');
let request: jest.SpiedFunction<typeof axios.request>;

beforeEach(() => {
    jest.useFakeTimers();
    request = jest.spyOn(axios, 'request').mockRejectedValue(new Error('Unexpected import request'));
});

afterEach(() => {
    jest.restoreAllMocks();
    jest.useRealTimers();
});
const stagePath = 'bills/import/v2/parse';

function mockAbortableRequest(error: Error): void {
    request.mockImplementationOnce(({ signal }) => new Promise((_resolve, reject) => {
        if (signal.aborted) reject(error);
        else signal.addEventListener('abort', () => reject(error), { once: true });
    }));
}

describe('import dedup service', () => {
    test('posts an object with preview disabled and leaves headers to Axios', async () => {
        const data = { success: true, data: { after_dedup: 3, dedup_stats: { removed: 1 } } };
        request.mockResolvedValueOnce({ status: 200, data });
        await expect(requestImportDedup('fixture-session')).resolves.toBe(data);
        expect(request.mock.calls).toStrictEqual([[{
            url: 'bills/import/v2/dedup', method: 'POST', timeout: 0, signal: expect.any(AbortSignal),
            data: { session_id: 'fixture-session', include_preview: false }
        }]]);
    });

    test.each([
        [{ error: '   ', message: ' 去重失败 ' }, '去重失败'],
        [' 已有会话 ', '已有会话'],
        ['<html>proxy</html>', '服务器未提供错误详情']
    ] as const)('sanitizes HTTP errors %j without retrying', async (data, reason) => {
        request.mockRejectedValueOnce({ isAxiosError: true, response: { status: 409, data, headers: {} } });
        await expect(requestImportDedup('fixture-session')).rejects.toThrow(`阶段2失败: ${reason}`);
        expect(request).toHaveBeenCalledTimes(1);
    });

    test('returns a business-false envelope intact so the caller can log it before interpreting it', async () => {
        const envelope = { success: false, error: '无法去重', data: { preview_count: 0, dedup_stats: { removed: 0 } } };
        request.mockResolvedValueOnce({ data: envelope, status: 200 });

        await expect(requestImportDedup('fixture-session')).resolves.toEqual(envelope);
        expect(request).toHaveBeenCalledTimes(1);
    });

    test('translates the dedup deadline into the stage timeout without retrying', async () => {
        mockAbortableRequest(new axios.CanceledError());
        const pending = requestImportDedup('fixture-session');
        const check = expect(pending).rejects.toMatchObject({
            message: '阶段2去重客户端等待超时（1800秒），请检查后端 parser/import 日志确认是否仍在解析或写入'
        });
        const signal = request.mock.calls[0]?.[0].signal;

        expect(jest.getTimerCount()).toBe(1);
        jest.advanceTimersByTime(1_799_999);
        expect(signal?.aborted).toBe(false);
        jest.advanceTimersByTime(1);
        await check;

        expect(signal?.aborted).toBe(true);
        expect(jest.getTimerCount()).toBe(0);
        expect(request).toHaveBeenCalledTimes(1);
    });
});

describe('import stage transport', () => {
    test.each(['before dispatch', 'during dispatch'])('preserves an external abort thrown %s by identity', async timing => {
        const external = new AbortController();
        const abortError = Object.assign(new Error('canceled'), { name: 'AbortError' });
        mockAbortableRequest(abortError);
        if (timing === 'before dispatch') external.abort();

        const pending = fetchImportStage(stagePath, { method: 'POST', signal: external.signal }, '阶段1解析');
        const check = expect(pending).rejects.toBe(abortError);
        const signal = request.mock.calls[0]?.[0].signal;
        expect(signal).not.toBe(external.signal);
        expect(signal?.aborted).toBe(timing === 'before dispatch');
        if (timing === 'during dispatch') external.abort();
        await check;

        expect(signal?.aborted).toBe(true);
        expect(jest.getTimerCount()).toBe(0);
        expect(request).toHaveBeenCalledTimes(1);
    });

    test.each(['success', 'non-abort rejection'])('clears the timer and detaches the abort listener after %s', async outcome => {
        const external = new AbortController();
        const addListener = jest.spyOn(external.signal, 'addEventListener');
        const removeListener = jest.spyOn(external.signal, 'removeEventListener');
        const response = { data: {}, status: 200 };
        const networkError = new TypeError('Network Error');
        if (outcome === 'success') request.mockResolvedValueOnce(response);
        else request.mockRejectedValueOnce(networkError);

        const pending = fetchImportStage(stagePath, { method: 'POST', signal: external.signal }, '阶段1解析', 1500);
        expect(jest.getTimerCount()).toBe(1);
        expect(addListener).toHaveBeenCalledTimes(1);
        expect(addListener).toHaveBeenCalledWith('abort', expect.any(Function), { once: true });
        if (outcome === 'success') await expect(pending).resolves.toBe(response);
        else await expect(pending).rejects.toBe(networkError);

        expect(removeListener.mock.calls).toStrictEqual([['abort', addListener.mock.calls[0]?.[1]]]);
        expect(jest.getTimerCount()).toBe(0);
        const signal = request.mock.calls[0]?.[0].signal;
        external.abort();
        jest.advanceTimersByTime(1500);
        expect(signal?.aborted).toBe(false);
        expect(request).toHaveBeenCalledTimes(1);
    });
});
