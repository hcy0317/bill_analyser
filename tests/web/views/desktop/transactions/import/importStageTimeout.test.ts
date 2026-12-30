import fs from 'node:fs';
import path from 'node:path';

import { describe, expect, test } from '@jest/globals';

import { isAbortError } from '@/lib/services/importStageTransport.ts';

function readSource(relativePath: string): string {
    return fs.readFileSync(path.resolve(process.cwd(), relativePath), 'utf-8');
}

describe('import stage timeout policy', () => {
    test('long-running import stages use import timeouts instead of generic upload timeout', () => {
        const apiSource = readSource('src/consts/api.ts');
        const transportSource = readSource('src/lib/services/importStageTransport.ts');
        const parseServiceSource = readSource('src/lib/services/importParse.ts');
        const dedupServiceSource = readSource('src/lib/services/importDedup.ts');
        const sessionServiceSource = readSource('src/lib/services/importSession.ts');

        expect(apiSource).toContain('DEFAULT_IMPORT_PARSE_API_TIMEOUT');
        expect(apiSource).toContain('DEFAULT_IMPORT_API_TIMEOUT');
        expect(parseServiceSource).toContain('DEFAULT_IMPORT_PARSE_API_TIMEOUT');
        expect(dedupServiceSource).toContain('DEFAULT_IMPORT_API_TIMEOUT');
        expect(transportSource).toContain('timeoutMs = DEFAULT_UPLOAD_API_TIMEOUT');
        expect(parseServiceSource).toContain("}, '阶段1解析', DEFAULT_IMPORT_PARSE_API_TIMEOUT);");
        expect(dedupServiceSource).toContain("}, '阶段2去重', DEFAULT_IMPORT_API_TIMEOUT);");
        expect(sessionServiceSource).toContain('timeout: DEFAULT_IMPORT_API_TIMEOUT');
    });

    test.each([new DOMException('aborted', 'AbortError'), { name: 'AbortError' }, { code: 'ERR_CANCELED' }, { __CANCEL__: true }])(
        'recognizes native and Axios cancellation %j', error => expect(isAbortError(error)).toBe(true)
    );

    test('abort errors include client-timeout context and cleanup remains in finally', () => {
        const dialogSource = readSource('src/views/desktop/transactions/import/ImportDialog.vue');
        const transportSource = readSource('src/lib/services/importStageTransport.ts');

        expect(transportSource).toContain('axios.request');
        expect(isAbortError({ code: 'ECONNABORTED' })).toBe(false);
        expect(isAbortError(null)).toBe(false);
        expect(transportSource).toContain('客户端等待超时');
        expect(transportSource).toContain('后端 parser/import 日志');
        expect(dialogSource).toMatch(/finally\s*\{\s*submitting\.value = false;\s*\}/);
    });
});
