import { afterEach, beforeEach, describe, expect, jest, test } from '@jest/globals';
import { readDesktopImportPreviewPage, requestDesktopImportPreviewPage } from '@/lib/services/desktopImportPreviewPage.ts';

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

describe('desktop import preview page service', () => {
    test('encodes only the session path and defers envelope access until the caller checks ownership', async () => {
        const searchParams = new URLSearchParams({
            page: '2',
            page_size: '20',
            sort_by: 'amount',
            sort_direction: 'desc',
            description: '茶 +/ &?'
        });
        const data = { success: true, data: { total: 1, preview: [{ id: 31 }] } };
        const read = jest.fn(() => data);
        const response = { status: 200, get data() { return read(); } };
        request.mockResolvedValueOnce(response);
        const received = await requestDesktopImportPreviewPage('fixture/批 +?%#', searchParams, new AbortController().signal);
        expect(received).toBe(response);
        expect(read).not.toHaveBeenCalled();
        expect(request.mock.calls).toStrictEqual([[{
            url: 'bills/import/v2/preview/fixture%2F%E6%89%B9%20%2B%3F%25%23', method: 'GET',
            params: searchParams, signal: expect.any(AbortSignal), timeout: 0
        }]]);
        await expect(readDesktopImportPreviewPage(received)).resolves.toBe(data);
        expect(read).toHaveBeenCalledTimes(1);
    });

    test.each([
        [{ error: ' 登录已过期 ', message: '内部诊断' }, '登录已过期'],
        [{ error: ' ', message: ' 筛选条件无效 ' }, '筛选条件无效'],
        ['<!doctype html><html>proxy</html>', '服务器未提供错误详情'],
        ['{"error":"synthetic incomplete diagnostic"', '服务器未提供错误详情']
    ] as const)('defers HTTP error %j to the read step', async (data, reason) => {
        const read = jest.fn(() => data);
        const response = { status: 422, headers: { 'content-type': 'application/problem+json' }, get data() { return read(); } };
        request.mockRejectedValueOnce({ isAxiosError: true, response });
        const received = await requestDesktopImportPreviewPage('session', new URLSearchParams(), new AbortController().signal);
        expect(read).not.toHaveBeenCalled();
        await expect(readDesktopImportPreviewPage(received)).rejects.toThrow(`获取预览分页失败: ${reason}`);
        expect(read).toHaveBeenCalledTimes(1);
        expect(request).toHaveBeenCalledTimes(1);
    });

    test('returns a business failure unchanged', async () => {
        const data = { success: false, error: ' 原始业务错误 ', data: { total: 0, preview: [] } };
        request.mockResolvedValueOnce({ status: 200, data });
        const received = await requestDesktopImportPreviewPage('session', new URLSearchParams(), new AbortController().signal);
        await expect(readDesktopImportPreviewPage(received)).resolves.toBe(data);
    });

    test.each(['external', 'timeout'])('distinguishes %s cancellation while preview is loading', async mode => {
        const external = new AbortController();
        const cancellation = new axios.CanceledError();
        request.mockImplementationOnce(({ signal }) => new Promise((_resolve, reject) => {
            signal.addEventListener('abort', () => reject(cancellation), { once: true });
        }));
        const pending = requestDesktopImportPreviewPage('session', new URLSearchParams(), external.signal);
        if (mode === 'external') {
            external.abort();
            await expect(pending).rejects.toBe(cancellation);
        } else {
            jest.advanceTimersByTime(30_000);
            await expect(pending).rejects.toThrow('预览分页加载客户端等待超时（30秒），请检查后端 parser/import 日志确认是否仍在解析或写入');
        }
        expect(request.mock.calls[0]?.[0].signal.aborted).toBe(true);
        expect(jest.getTimerCount()).toBe(0);
    });
});
