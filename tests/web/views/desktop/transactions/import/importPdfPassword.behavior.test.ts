import { beforeEach, describe, expect, jest, test } from '@jest/globals';
const { ref, computed } = jest.requireActual('vue') as any;

const getImportSession = jest.fn<(...args: any[]) => Promise<any>>();
const getRecoverableImportSessions = jest.fn<() => Promise<any>>();
const getImportRecoveryCreationPlan = jest.fn<() => Promise<any>>();
jest.mock('@/lib/services.ts', () => ({
    __esModule: true,
    default: { getImportSession, getRecoverableImportSessions, getImportRecoveryCreationPlan }
}));
jest.mock('@/lib/logger.ts', () => ({ __esModule: true, default: { warn: jest.fn(), info: jest.fn() } }));

import {
    requiresPdfOpenPassword,
    resolveUnmatchedImportFiles
} from '@/views/desktop/transactions/import/import-dialog/importConfigHelpers.ts';
import { useImportEntryContinuity } from '@/views/desktop/transactions/import/import-dialog/useImportEntryContinuity.ts';
import { useImportSourceSelection } from '@/views/desktop/transactions/import/import-dialog/useImportSourceSelection.ts';
import { openImportFileDialog, type NativeImportFileDialog, type BrowserImportFilePicker } from '@/lib/importFileDialog.ts';

function fixture() {
    const options: any = {
        currentStep: ref('uploadFile'), formatCount: String, getConfiguredDirectoryName: () => '',
        getConfirmDialog: jest.fn(), importProcess: ref(0), importTransactions: ref(undefined),
        pendingInitialCheckDataPageRequest: ref(null), previewMetadata: ref(null),
        previewPageSortBy: ref(''), previewPageSortDirection: ref('asc'), previewTotalCount: ref(0),
        serverPagedPreviewMode: ref(false), serverSessionId: ref(''), showError: jest.fn(), showState: ref(true)
    };
    return { options, state: useImportEntryContinuity(options) };
}

beforeEach(() => {
    jest.resetAllMocks();
});

describe('PDF open password import contract', () => {
    test('only asks for a password when a PDF statement is selected', () => {
        expect(requiresPdfOpenPassword([{ name: '工商银行历史明细.pdf' }])).toBe(true);
        expect(requiresPdfOpenPassword([{ name: 'UPPER.PDF' }, { name: 'alipay.csv' }])).toBe(true);
        expect(requiresPdfOpenPassword([{ name: 'alipay.csv' }, { name: 'xlsx.xlsx' }])).toBe(false);
        expect(requiresPdfOpenPassword([])).toBe(false);
        expect(requiresPdfOpenPassword([undefined])).toBe(false);
    });

    test('submits an unchanged password only when PDF files are selected', async () => {
        const { state } = fixture();
        getImportRecoveryCreationPlan.mockResolvedValue({ data: { success: true, result: { sessions: [], evict_session_ids: [] } } });
        const pdf = new File(['%PDF-1.5'], 'statement.pdf', { type: 'application/pdf' });

        const withoutPassword = await state.prepareNewImportFiles([pdf]);
        expect(withoutPassword?.get('pdf_password')).toBeNull();

        state.setPdfPassword('   ');
        const blankPassword = await state.prepareNewImportFiles([pdf]);
        expect(blankPassword?.get('pdf_password')).toBe('   ');

        state.setPdfPassword('  fixture-pass  ');
        const withPassword = await state.prepareNewImportFiles([pdf]);
        expect(withPassword?.get('pdf_password')).toBe('  fixture-pass  ');
        expect(withPassword?.get('parser_type')).toBe('auto');

        const csv = await state.prepareNewImportFiles([new File(['data'], 'normal.csv')]);
        expect(csv?.get('pdf_password')).toBeNull();

        const html = await state.prepareNewImportFiles([new File(['<html></html>'], 'statement.html')]);
        expect(html?.get('parser_type')).toBe('auto');
        expect(html?.get('pdf_password')).toBeNull();

        const email = new File(['MIME-Version: 1.0'], 'statement.EML', { type: 'message/rfc822' });
        expect(requiresPdfOpenPassword([email])).toBe(false);
        const eml = await state.prepareNewImportFiles([email]);
        expect(eml?.get('parser_type')).toBe('auto');
        expect(eml?.get('pdf_password')).toBeNull();

        state.setPdfPassword('');
        const cleared = await state.prepareNewImportFiles([pdf]);
        expect(cleared?.get('pdf_password')).toBeNull();
    });

    test('derives file type and handling selector from the selected files', () => {
        const importFiles = ref([]);
        const source = useImportSourceSelection({ importFile: computed(() => importFiles.value[0]), importFiles });
        const select = (...names: string[]) => {
            importFiles.value = names.map(name => new File(['data'], name));
        };

        expect(source.fileType.value).toBe('auto');
        expect(source.showHandlingMethodSelector.value).toBe(false);
        expect(source.supportedImportFileExtensions.value).toBe('.csv,.xls,.xlsx,.txt,.pdf,.html,.eml');

        for (const name of ['generic.CSV', 'generic.TXT']) {
            select(name);
            expect(source.fileType.value).toBe('dsv');
            expect(source.showHandlingMethodSelector.value).toBe(true);
        }
        for (const name of ['微信支付账单.csv', 'WECHAT.txt', '支付宝交易明细.txt', 'ALIPAY.csv']) {
            select(name);
            expect(source.fileType.value).toBe('dsv');
            expect(source.showHandlingMethodSelector.value).toBe(false);
        }
        for (const name of ['statement.PDF', 'statement.xlsx', 'statement.xls', 'statement.html', 'statement.eml']) {
            select(name);
            expect(source.fileType.value).toBe('auto');
            expect(source.showHandlingMethodSelector.value).toBe(false);
        }
        select('generic.csv', 'statement.PDF');
        expect(source.fileType.value).toBe('dsv');
        expect(source.showHandlingMethodSelector.value).toBe(false);
        select();
        expect(source.fileType.value).toBe('auto');
        expect(source.showHandlingMethodSelector.value).toBe(false);
    });

    test('uses the shared PDF capability in native and browser picker options', async () => {
        const source = useImportSourceSelection({ importFile: computed(() => undefined), importFiles: ref([]) });
        const accept = source.supportedImportFileExtensions.value;
        expect(accept.split(',')).toContain('.pdf');
        const nativeDialog = jest.fn<NativeImportFileDialog>().mockReturnValue({ handled: true });
        await openImportFileDialog({ accept, nativeDialog });
        expect(nativeDialog).toHaveBeenCalledWith(expect.objectContaining({ accept }));
        const browserFilePicker = jest.fn<BrowserImportFilePicker>().mockResolvedValue([]);
        await openImportFileDialog({ accept, browserFilePicker });
        expect(browserFilePicker).toHaveBeenCalledWith(expect.objectContaining({
            types: [{ description: 'Bill files', accept: { 'application/octet-stream': expect.arrayContaining(['.pdf', '.csv', '.xlsx', '.eml']) } }]
        }));
    });

    test.each([
        ['invalid_pdf', '格式'], ['pdf_too_large', '限制'], ['no_match', '未识别']
    ])('stops PDF %s before generic column mapping', (code, hint) => {
        for (const field of ['error_code', 'errorCode']) {
            const result = resolveUnmatchedImportFiles([{ original_name: 'statement.PDF', temp_path: '/tmp/pdf', [field]: code }]);
            expect(result.errorMessage).toContain(hint);
            expect(result.errorMessage).toContain('statement.PDF');
        }
    });

    test('explains a rejected password instead of falling through to column mapping', () => {
        const resolved = resolveUnmatchedImportFiles([
            {
                original_name: '工商银行历史明细.pdf',
                temp_path: '/tmp/1',
                reason: 'PDF document is password protected and the supplied password was rejected',
                error_code: 'pdf_password_required'
            }
        ]);

        expect(resolved.errorMessage).toContain('工商银行历史明细.pdf');
        expect(resolved.errorMessage).toContain('PDF 打开口令');
        expect(resolved.queue).toHaveLength(1);
    });

    test('keeps legacy xls guidance and stays silent for unrelated unmatched files', () => {
        const legacy = resolveUnmatchedImportFiles([
            { original_name: 'legacy.xls', temp_path: '/tmp/2', error_code: 'unsupported_legacy_xls' }
        ]);
        expect(legacy.errorMessage).toContain('不支持旧版二进制 XLS');

        const other = resolveUnmatchedImportFiles([
            { original_name: 'unknown.csv', temp_path: '/tmp/3', errorCode: 'no_match' }
        ]);
        expect(other.errorMessage).toBe('');
        expect(other.queue).toEqual([{ originalName: 'unknown.csv', tempPath: '/tmp/3', reason: undefined }]);
    });
});
