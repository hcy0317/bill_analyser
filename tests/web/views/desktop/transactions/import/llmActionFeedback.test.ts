import { formatImportLlmCounts, formatImportLlmError, formatImportLlmSuccess } from '@/lib/importLlmFeedback.ts';

const tt = (key: string, params?: Record<string, number>) => params ? `${key}:${JSON.stringify(params)}` : key;
const counts = { selected_count: 20, eligible_count: 18, processed_count: 5, remaining_count: 13 };

describe('LLM scope feedback shared by both clients', () => {
    test.each(['recommend', 'analyze'] as const)('success feedback keeps scope counts and empty/created fallback for %s', kind => {
        expect(formatImportLlmSuccess(kind, counts, 2, tt)).toContain('"selected":20');
        expect(formatImportLlmSuccess(kind, {}, 2, tt)).toContain('"count":2');
        expect(formatImportLlmSuccess(kind, {}, 0, tt)).toContain(kind === 'recommend' ? 'no suggestions' : 'no candidate rules');
    });
    test('distinguishes selected, eligible, completed and remaining rows', () => {
        expect(formatImportLlmCounts(counts, tt)).toContain('"selected":20,"eligible":18,"processed":5,"remaining":13');
    });
    test.each([undefined, null, {}, { ...counts, remaining_count: -1 }, { ...counts, selected_count: '20' }, { ...counts, processed_count: 1.5 }])('does not invent missing or invalid counts', data => {
        expect(formatImportLlmCounts(data, tt)).toBeUndefined();
    });
    test('explains the real row limit without automatic batching', () => {
        const message = formatImportLlmError({ response: { data: { code: 'LLM_SCOPE_LIMIT_EXCEEDED', data: { ...counts, selected_count: 21, limit: 20 } } } }, tt);
        expect(message).toContain('Select at most {limit} rows');
        expect(message).toContain('"limit":20');
        expect(message).toContain('"selected":21');
    });
    test.each(['LLM_REQUEST_TOO_LARGE', 'LLM_INPUT_TOKEN_LIMIT', 'LLM_OUTPUT_TOKEN_LIMIT', 'LLM_OUTPUT_INCOMPLETE', 'LLM_BUSY', 'LLM_RESPONSE_SCOPE_INVALID', 'PREVIEW_SELECTION_TOO_LARGE'])('maps resource error %s without leaking raw provider content', code => {
        expect(formatImportLlmError({ response: { data: { error_code: code, error: 'secret-raw-text' } } }, tt)).toBeTruthy();
        expect(formatImportLlmError({ response: { data: { code } } }, tt)).not.toContain('secret-raw-text');
    });
    test('truncated reasoning output tells the user to raise the token budget', () => {
        const message = formatImportLlmError({ response: { data: { code: 'LLM_OUTPUT_INCOMPLETE', error: 'LLM provider response was incomplete (max_output_tokens)', data: counts } } }, tt);
        expect(message).toContain('Raise Max Tokens in the advanced settings');
        expect(message).toContain('"processed":5');
        expect(message).not.toContain('max_output_tokens');
    });
    test('partial failures state completed counts and do not claim success', () => {
        expect(formatImportLlmError({ response: { data: { code: 'LLM_PROVIDER_UNAVAILABLE', data: counts } } }, tt)).toContain('LLM request did not complete');
        expect(formatImportLlmError({ response: { data: { code: 'LLM_PROVIDER_UNAVAILABLE', data: { ...counts, candidates_created: 1 } } } }, tt)).toContain('candidate rules');
    });
    test('network cancellation is not a business rollback', () => {
        expect(formatImportLlmError({ code: 'ERR_CANCELED' }, tt)).toContain('Refresh the preview before retrying');
        expect(formatImportLlmError({ code: 'ECONNABORTED' }, tt)).toContain('Refresh the preview before retrying');
    });
    test.each([null, undefined, new Error('other'), { response: { data: { code: 'OTHER' } } }])('unrelated errors retain existing caller handling', error => {
        expect(formatImportLlmError(error, tt)).toBeUndefined();
    });
});
