import { afterEach, beforeEach, describe, expect, jest, test } from '@jest/globals';
import { requestImportParse } from '@/lib/services/importParse.ts';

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

describe('import parse service', () => {
    test('passes the original FormData to Axios without setting multipart headers', async () => {
        const formData = new FormData();
        formData.append('files', new File(['amount\n-12.34'], 'fixture.csv', { type: 'text/csv' }));
        formData.append('parser_type', 'auto');
        const envelope = { success: true, data: { session_id: 'fixture-session', parsed_count: 1 } };
        request.mockResolvedValueOnce({ data: envelope, status: 200 });
        await expect(requestImportParse(formData)).resolves.toBe(envelope);
        expect(request.mock.calls).toStrictEqual([[{
            url: 'bills/import/v2/parse', method: 'POST', data: formData, timeout: 0, signal: expect.any(AbortSignal)
        }]]);
        expect(request.mock.calls[0]?.[0].data).toBe(formData);
    });

    test.each([
        [{ error: ' 登录已过期 ', message: '内部诊断' }, 'application/json', '登录已过期'],
        [{ error: ' ', message: ' 不支持的账单格式 ' }, 'application/problem+json', '不支持的账单格式'],
        ['  请稍后重试 ', 'text/plain; charset=utf-8', '请稍后重试'],
        ['<!doctype html><html>proxy</html>', 'text/plain', '服务器未提供错误详情'],
        ['proxy details', 'text/html', '服务器未提供错误详情'],
        ['{"error":"incomplete diagnostic"', 'application/json', '服务器未提供错误详情'],
        ['[broken', 'text/plain', '服务器未提供错误详情'],
        [' ', undefined, '服务器未提供错误详情'],
        [{ error: '<html>' }, 'application/json', '服务器未提供错误详情'],
        [{ code: 'internal' }, 'application/json', '服务器未提供错误详情']
    ] as const)('sanitizes HTTP errors %j without retrying', async (data, contentType, reason) => {
        request.mockRejectedValueOnce({ isAxiosError: true, response: { status: 422, data, headers: { 'content-type': contentType } } });
        await expect(requestImportParse(new FormData())).rejects.toThrow(`阶段1失败: ${reason}`);
        expect(request).toHaveBeenCalledTimes(1);
    });

    test.each([
        {
            label: 'business-false result',
            status: 200,
            envelope: { success: false, error: '  原始解析错误  ', data: { session_id: 'reported-session', parsed_count: 0 } }
        },
        {
            label: 'success without a session ID',
            status: 202,
            envelope: { success: true, data: { parsed_count: 1, unmatched_files: [{ filename: 'fixture.csv' }] }, trace_id: 'fixture-trace' }
        }
    ])('returns a 2xx $label unchanged for the caller to interpret', async ({ status, envelope }) => {
        request.mockResolvedValueOnce({ status, data: envelope });
        await expect(requestImportParse(new FormData())).resolves.toBe(envelope);
        expect(request).toHaveBeenCalledTimes(1);
    });

    test('aborts at the 300-second parse deadline with the Stage 1 label and does not resend', async () => {
        request.mockImplementationOnce(({ signal }) => new Promise((_resolve, reject) => {
            signal.addEventListener('abort', () => reject(new axios.CanceledError()), { once: true });
        }));
        const pending = requestImportParse(new FormData());
        const signal = request.mock.calls[0]?.[0].signal;
        expect(jest.getTimerCount()).toBe(1);
        jest.advanceTimersByTime(299_999);
        const abortedBeforeDeadline = signal?.aborted;
        jest.advanceTimersByTime(1);
        expect(signal?.aborted).toBe(true);
        await expect(pending).rejects.toMatchObject({
            message: '阶段1解析客户端等待超时（300秒），请检查后端 parser/import 日志确认是否仍在解析或写入'
        });

        expect(abortedBeforeDeadline).toBe(false);
        expect(jest.getTimerCount()).toBe(0);
        expect(request).toHaveBeenCalledTimes(1);
    });
});
