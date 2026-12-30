import { beforeEach, describe, expect, jest, test } from '@jest/globals';
const { ref } = jest.requireActual('vue') as any;

const deleteImportSession = jest.fn<(params: { sessionId: string }) => Promise<void>>();
const getImportSession = jest.fn<(...args: any[]) => Promise<any>>();
const getRecoverableImportSessions = jest.fn<() => Promise<any>>();
const getImportRecoveryCreationPlan = jest.fn<() => Promise<any>>();
jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: { deleteImportSession, getImportSession, getRecoverableImportSessions, getImportRecoveryCreationPlan } }));
jest.mock('@/lib/logger.ts', () => ({ __esModule: true, default: { warn: jest.fn(), info: jest.fn() } }));
import { useImportEntryContinuity } from '@/views/desktop/transactions/import/import-dialog/useImportEntryContinuity.ts';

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
beforeEach(() => { jest.resetAllMocks(); });
describe('action center import source handoff', () => {
    test('creation presents exact impact and sends the accepted snapshot without cleanup', async () => {
        const { options, state } = fixture();
        const plan = { sessions: [{ session_id: 'old', updated_at: 'today', preview_count: 18, parsed_count: 20, protected: false }], evict_session_ids: ['old'] };
        getImportRecoveryCreationPlan.mockResolvedValue({ data: { success: true, result: plan } });
        const open = jest.fn<(...args: any[]) => Promise<boolean>>().mockResolvedValue(true);
        options.getConfirmDialog.mockReturnValue({ open });
        const form = await state.prepareNewImportFiles([]);
        expect(open).toHaveBeenCalledWith('Replace an unfinished import?', expect.any(String), { details: ['old · today · 18 / 20'] });
        expect(form?.get('recovery_consent')).toBe(JSON.stringify(plan));
        expect(form?.get('parser_type')).toBe('auto');
        open.mockResolvedValue(false);
        expect(await state.prepareNewImportFiles([])).toBeNull();
        options.showState.value = false;
        expect(await state.prepareNewImportFiles([])).toBeNull();
    });
    test('failed planning and closing the entry cannot create a request body', async () => {
        const { state } = fixture();
        getImportRecoveryCreationPlan.mockResolvedValue({ data: { success: false } });
        await expect(state.prepareNewImportFiles([])).rejects.toThrow('Unable to load');
        let resolve!: (value: any) => void;
        getImportRecoveryCreationPlan.mockReturnValue(new Promise(done => { resolve = done; }));
        const pending = state.prepareNewImportFiles([]);
        await state.cleanupServerSession();
        resolve({ data: { success: true, result: { sessions: [], evict_session_ids: [] } } });
        expect(await pending).toBeNull();
    });
    test('declining recovery preserves every session and performs no delete', async () => {
        const { options, state } = fixture();
        options.getConfirmDialog.mockReturnValue({ open: jest.fn<() => Promise<boolean>>().mockResolvedValue(false) });
        getRecoverableImportSessions.mockResolvedValue({ data: { result: [{ session_id: 'old', preview_count: 8 }] } });
        await state.offerRecoverableImportSession();
        expect(deleteImportSession).not.toHaveBeenCalled();
        expect(options.serverSessionId.value).toBe('');
    });
    test('re-reads the exact source and resumes without querying or deleting other recovery slots', async () => {
        const { options, state } = fixture();
        getImportSession.mockResolvedValue({ data: { success: true, result: { session_id: 'chosen', session_version: 3, status: 'preview', preview_count: 8 } } });
        await state.offerRecoverableImportSession('chosen');
        expect(getImportSession).toHaveBeenCalledWith({ sessionId: 'chosen' });
        expect(getRecoverableImportSessions).not.toHaveBeenCalled();
        expect(options.getConfirmDialog).not.toHaveBeenCalled();
        expect(options.serverSessionId.value).toBe('chosen');
        expect(options.currentStep.value).toBe('checkData');
        expect(options.previewTotalCount.value).toBe(8);
    });
    test.each(['confirmed', 'cancelled', 'future'])('refuses source status %s without fabricating preview', async status => {
        const { options, state } = fixture();
        getImportSession.mockResolvedValue({ data: { success: true, result: { session_id: 'chosen', session_version: 3, status, preview_count: 8 } } });
        await expect(state.offerRecoverableImportSession('chosen')).rejects.toThrow();
        expect(options.serverSessionId.value).toBe('');
    });
    test.each([
        null,
        { session_id: 'different', status: 'preview', session_version: 1, preview_count: 3 },
        { session_id: 'chosen', status: 'preview', session_version: 0, preview_count: 3 },
        { session_id: 'chosen', status: 'preview', session_version: 1, preview_count: 0 },
        { session_id: 'chosen', status: 'preview', session_version: 1, preview_count: NaN }
    ])('rejects missing, mismatched or invalid source snapshots: %j', async result => {
        const { options, state } = fixture();
        getImportSession.mockResolvedValue({ data: { success: true, result } });
        await expect(state.offerRecoverableImportSession('chosen')).rejects.toThrow();
        expect(options.serverSessionId.value).toBe('');
    });
    test.each([401, 503])('failed cleanup (HTTP %i) preserves the current ID and metadata', async status => {
        const { options, state } = fixture();
        options.serverSessionId.value = 'current';
        options.previewMetadata.value = { selection_hash: 'current-hash' };
        const metadata = options.previewMetadata.value;
        const error = new Error(`清理导入会话失败（HTTP ${status}）`);
        deleteImportSession.mockRejectedValueOnce(error);

        await expect(state.cleanupServerSession()).rejects.toBe(error);
        expect(options.serverSessionId.value).toBe('current');
        expect(options.previewMetadata.value).toBe(metadata);
    });
    test('a delayed delete cannot clear a newly resumed session or its metadata', async () => {
        const { options, state } = fixture();
        options.serverSessionId.value = 'old/id';
        let finish!: () => void;
        deleteImportSession.mockReturnValueOnce(new Promise<void>(resolve => { finish = resolve; }));
        const cleanup = state.cleanupServerSession();
        expect(deleteImportSession).toHaveBeenCalledWith({ sessionId: 'old/id' });

        getImportSession.mockResolvedValue({ data: { success: true, result: {
            session_id: 'new', status: 'preview', session_version: 1, preview_count: 3
        } } });
        await state.offerRecoverableImportSession('new');
        options.previewMetadata.value = { selection_hash: 'fresh-hash' };
        const newMetadata = options.previewMetadata.value;
        finish();
        await cleanup;

        expect(options.serverSessionId.value).toBe('new');
        expect(options.previewMetadata.value).toBe(newMetadata);
    });
    test('closing a pending source handoff prevents its delayed response from reviving preview', async () => {
        const { options, state } = fixture();
        let finish!: (response: any) => void;
        getImportSession.mockReturnValue(new Promise(resolve => { finish = resolve; }));
        const open = state.offerRecoverableImportSession('chosen');
        await state.cleanupServerSession();
        finish({ data: { success: true, result: { session_id: 'chosen', status: 'preview', session_version: 1, preview_count: 3 } } });
        await open;
        expect(options.serverSessionId.value).toBe('');
    });
});
