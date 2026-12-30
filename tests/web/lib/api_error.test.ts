import { describe, expect, jest, test } from '@jest/globals';
import { getApiErrorMessage, getApiErrorMessageOrDefault, readFetchErrorMessage } from '@/lib/api_error.ts';

describe('api error message extraction', () => {
    test('prefers taxonomy error response bodies over generic axios messages', () => {
        expect(getApiErrorMessage({
            message: 'Request failed with status code 400',
            response: {
                data: {
                    success: false,
                    error: 'Invalid JSON bundle',
                },
            },
        })).toBe('Invalid JSON bundle');
    });

    test('falls back to direct messages and caller defaults', () => {
        expect(getApiErrorMessage({ message: 'Network Error' })).toBe('Network Error');
        expect(getApiErrorMessageOrDefault({}, 'Unable to import settings bundle')).toBe('Unable to import settings bundle');
    });
});

const fetchErrorFallback = '导入未成功，请稍后重试';

function fetchResponse(body: string, contentType?: string) {
    const text = jest.fn<() => Promise<string>>().mockResolvedValue(body);
    const get = jest.fn<(name: string) => string | null>(name =>
        name.toLowerCase() === 'content-type' ? contentType ?? null : null
    );
    return { response: { text, headers: { get } } as unknown as Response, text };
}

describe('native fetch HTTP error messages', () => {
    test.each([
        ['statement_no_importable_transactions', '账单仅包含信用卡还款，没有可导入的交易。'],
        ['statement_unsupported_currency', '账单含不支持或未标明的结算币种，无法导入。请提供已明确人民币结算额的账单。']
    ] as const)('shows the human reason from the Rust 422 %s envelope', async (code, error) => {
        const { response, text } = fetchResponse(JSON.stringify({ success: false, error, code }), 'application/json');
        await expect(readFetchErrorMessage(response, fetchErrorFallback)).resolves.toBe(error);
        expect(text).toHaveBeenCalledTimes(1);
    });

    test.each([
        [{ error: ' 错误原因  ', message: '备用原因' }, '错误原因', 'application/json; charset=utf-8'],
        [{ error: ' \t ', message: ' 备用原因 ' }, '备用原因', 'application/problem+json'],
        [{ error: { detail: '不应展示的对象' }, message: '标记错误 MIME 也可读取' }, '标记错误 MIME 也可读取', 'text/plain']
    ] as const)('uses trimmed error then message for %j', async (body, expected, type) => {
        const { response, text } = fetchResponse(JSON.stringify(body), type);
        await expect(readFetchErrorMessage(response, fetchErrorFallback)).resolves.toBe(expected);
        expect(text).toHaveBeenCalledTimes(1);
    });

    test.each([
        [' 文本错误  ', 'text/plain; charset=utf-8'],
        [' 文本错误  ', undefined]
    ] as const)('preserves readable plain text with content type %s', async (body, type) => {
        const { response, text } = fetchResponse(body, type);
        await expect(readFetchErrorMessage(response, fetchErrorFallback)).resolves.toBe('文本错误');
        expect(text).toHaveBeenCalledTimes(1);
    });

    test.each([
        ['{"code":"opaque_machine_code","data":{"message":"internal"}}', 'application/json'],
        ['{"error":{},"message":" "}', 'application/json'],
        ['["internal"]', 'application/json'],
        ['"internal"', 'text/plain'],
        ['null', 'application/json'],
        ['{"error":"broken"', 'text/plain'],
        ['misdeclared JSON body', 'application/problem+json'],
        ['  \r\n ', undefined],
        ['', 'text/plain'],
        ['<!doctype html><html>proxy internal</html>', 'text/plain'],
        ['proxy HTML without a leading tag', 'text/html; charset=utf-8'],
        ['opaque response', 'application/octet-stream'],
        ['{"error":"<html>proxy internal</html>"}', 'application/json']
    ] as const)('falls back rather than exposing %s', async (body, type) => {
        const { response, text } = fetchResponse(body, type);
        await expect(readFetchErrorMessage(response, fetchErrorFallback)).resolves.toBe(fetchErrorFallback);
        expect(text).toHaveBeenCalledTimes(1);
    });

    test('falls back when a non-abort stream failure prevents reading the body', async () => {
        const { response, text } = fetchResponse('unused');
        text.mockRejectedValueOnce(new Error('private undici detail'));
        await expect(readFetchErrorMessage(response, fetchErrorFallback)).resolves.toBe(fetchErrorFallback);
        expect(text).toHaveBeenCalledTimes(1);
    });

    test('rethrows the same AbortError received while reading without retrying', async () => {
        const { response, text } = fetchResponse('unused');
        const abort = new DOMException('cancelled', 'AbortError');
        text.mockRejectedValueOnce(abort);
        await expect(readFetchErrorMessage(response, fetchErrorFallback)).rejects.toBe(abort);
        expect(text).toHaveBeenCalledTimes(1);
    });
});
