const mockRecommend = jest.fn();
const mockToast = jest.fn();
const mockPage = jest.fn();
jest.mock('vue', () => ({ ...jest.requireActual('vue'), onMounted: jest.fn() }));
jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: { llmPreviewRecommend: mockRecommend, getImportPreviewPage: mockPage, getImportPreviewRowVersionConflict: () => null } }));
jest.mock('@/locales/helpers.ts', () => ({ useI18n: () => ({
    tt: (key: string, params?: Record<string, number>) => params ? `${key}:${JSON.stringify(params)}` : key,
    formatAmountToLocalizedNumeralsWithCurrency: String
}) }));
jest.mock('@/lib/ui/mobile.ts', () => ({
    showLoading: jest.fn(), hideLoading: jest.fn(),
    useI18nUIComponents: () => ({ showToast: mockToast, showAlert: jest.fn(), showConfirm: jest.fn(), routeBackOnError: jest.fn() })
}));
jest.mock('@/views/desktop/transactions/import/importPreviewSignalProjection.ts', () => ({
    buildImportPreviewSignalViewModelFromRecord: (record: unknown) => ({ record })
}));
import ImportPreviewPage from '@/views/mobile/transactions/ImportPreviewPage.vue';

function bindings(sessionId = 'session') {
    const vm = (ImportPreviewPage as any).setup({ f7route: { query: { sessionId } }, f7router: { back: jest.fn() } }, { expose: jest.fn() });
    vm.rows.value = [1,2].map(id => ({ id, selected: true, record: { id, row_version: 1, preview_description: 'old' }, signal: {}, busy: false }));
    return vm;
}

beforeEach(() => { mockRecommend.mockReset(); mockToast.mockReset(); mockPage.mockReset(); });
test('mobile shows abstention inline only while the canonical snapshot reports its unresolved identity', () => {
    const vm = bindings();
    const record = {
        preview_description: 'original',
        matching: { classification_policy: {
            category: { status: 'abstained', code: 'category_rule_conflict', reason: '分类冲突' },
            source_account: { status: 'abstained', code: 'account_rule_conflict', reason: '来源账户冲突' },
            destination_account: { status: 'abstained', code: 'account_rule_conflict', reason: '目标账户冲突' }
        } },
        preview_state: {
            projection_version: 1, signals: [],
            issues: ['missing_category', 'invalid_source_account', 'missing_destination_account'],
            decisions: Object.fromEntries(['transfer', 'history', 'learning', 'llm'].map(key => [key, { status: 'absent', has_evidence: false }])),
            effective: { category_id: null, source_account_id: null, destination_account_id: null }
        }
    };
    expect(vm.rowSubtitle({ record })).toBe('original · 分类冲突 · 来源账户冲突 · 目标账户冲突');
    record.preview_state.issues = ['invalid_category', 'missing_source_account', 'invalid_destination_account'];
    expect(vm.rowSubtitle({ record })).toContain('分类冲突 · 来源账户冲突 · 目标账户冲突');
    record.preview_state.issues = [];
    expect(vm.rowSubtitle({ record })).toBe('original');
    expect(vm.rowSubtitle({ record: { ...record, preview_state: undefined } })).toBe('original');
});
test('mobile sends exactly the local selection and preserves it when merging recommendations', async () => {
    const vm = bindings();
    vm.rows.value[1].selected = false;
    mockPage.mockResolvedValue({ data: { result: { preview: [{ id: 1, row_version: 2, preview_description: 'new' }, { id: 2, row_version: 1, preview_description: 'old' }] } } });
    mockRecommend.mockResolvedValue({ data: { result: {
        selected_count: 1, eligible_count: 1, processed_count: 1, remaining_count: 0,
        suggestions: [
            { preview_id: 1, preview: { id: 1, row_version: 2, preview_selected: false, preview_description: 'new' } },
            { preview_id: 2, preview: { id: 2, preview_description: 'outside' } },
            { preview_id: 1 }, { preview_id: 1, preview: { id: 99 } }
        ]
    } } });
    await vm.recommendSelected();
    expect(mockRecommend).toHaveBeenCalledTimes(1);
    expect(mockRecommend).toHaveBeenCalledWith({ sessionId: 'session', actionScope: { kind: 'explicit_selected', preview_ids: [1] } });
    expect(vm.rows.value[0].record.preview_description).toBe('new');
    expect(vm.rows.value[0].selected).toBe(true);
    expect(vm.rows.value[1].record.preview_description).toBe('old');
    expect(mockToast.mock.calls[0][0]).toContain('"processed":1');
    expect(vm.recommending.value).toBe(false);
});
test('limit rejection preserves selection and does not automatically retry', async () => {
    const vm = bindings();
    mockRecommend.mockRejectedValue({ response: { data: { code: 'LLM_SCOPE_LIMIT_EXCEEDED', data: { limit: 20, selected_count: 21, eligible_count: 21, processed_count: 0, remaining_count: 21 } } } });
    await vm.recommendSelected();
    expect(mockRecommend).toHaveBeenCalledTimes(1);
    expect(vm.rows.value.every((row: any) => row.selected && row.record.preview_description === 'old')).toBe(true);
    expect(mockToast.mock.calls[0][0]).toContain('Select at most {limit}');
    expect(vm.recommending.value).toBe(false);
});
test.each(['busy', 'confirming', 'empty', 'session'])('mobile prevents duplicate or unavailable action: %s', async mode => {
    const vm = bindings(mode === 'session' ? '' : 'session');
    vm.recommending.value = mode === 'busy'; vm.confirming.value = mode === 'confirming';
    if (mode === 'empty') vm.rows.value = [];
    await vm.recommendSelected();
    expect(mockRecommend).not.toHaveBeenCalled();
});
test('empty responses and unrelated errors retain readable feedback', async () => {
    const vm = bindings();
    mockRecommend.mockResolvedValue({ data: {} });
    await vm.recommendSelected();
    expect(mockToast).toHaveBeenLastCalledWith('LLM preview recommendation completed, but no suggestions were generated', 5000);
    mockRecommend.mockRejectedValue(new Error('offline'));
    await vm.recommendSelected();
    expect(mockToast).toHaveBeenLastCalledWith('LLM preview recommendation failed', 5000);
});
