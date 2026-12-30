import { beforeEach, describe, expect, jest, test } from '@jest/globals';
const mockUpdate = jest.fn<(...args: any[]) => Promise<any>>();
const mockConflict = jest.fn<(...args: any[]) => any>();
const mockLoad = jest.fn<(...args: any[]) => Promise<any>>();
jest.mock('vue', () => ({ ...jest.requireActual<any>('vue'), onMounted: jest.fn() }));
jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: { updateImportPreviewItem: mockUpdate, getImportPreviewRowVersionConflict: mockConflict } }));
jest.mock('@/locales/helpers.ts', () => ({ useI18n: () => ({ tt: (key: string) => key }) }));
jest.mock('@/stores/account.ts', () => ({ useAccountsStore: () => ({ loadAllAccounts: mockLoad, allAccountsMap: {
    21: { id: '21', name: 'wallet', hidden: false, type: 1 }, 22: { id: '22', name: 'parent', type: 2 }, 23: { id: '23', hidden: true, type: 1 }
} }) }));
jest.mock('@/stores/transactionCategory.ts', () => ({ useTransactionCategoriesStore: () => ({ loadAllCategories: mockLoad, allTransactionCategoriesMap: {
    11: { id: '11', name: 'food', type: 3 }, 12: { id: '12', parentId: '11', name: 'coffee', type: 3 }, 13: { id: '13', hidden: true, type: 3 }, 14: { id: '14', name: 'income', type: 2 }
} }) }));
import Editor from '@/views/mobile/transactions/import-preview/ImportPreviewEditor.vue';
function setup() {
    const props = { sessionId: 'test', disabled: false, row: { id: 7, busy: false, record: { id: 7, row_version: 2, category_id: 11, preview_type: '支出', preview_source_account_id: 21, preview_description: 'old' } } };
    const emit = jest.fn();
    const bindings = (Editor as any).setup(props, { expose: jest.fn(), emit });
    return { props, emit, bindings };
}
beforeEach(() => { mockUpdate.mockReset(); mockConflict.mockReset(); mockLoad.mockReset().mockResolvedValue({}); });
describe('production mobile preview editor', () => {
    test('production template events edit each field and route cancel/retry/save correctly', async () => {
        const { createSSRApp, h } = jest.requireActual<any>('vue');
        const { renderToString } = jest.requireActual<any>('vue/server-renderer');
        const captured: Array<{ name: string; attrs: Record<string, any> }> = [];
        let b: any;
        const { props, emit } = setup();
        const Runtime = { ...Editor, setup(properties: any, context: any) {
            b = (Editor as any).setup(properties, { ...context, emit });
            b.draft.value.type = '投资'; b.error.value = 'Failed to load categories and accounts';
            return { ...b };
        } };
        const app = createSSRApp(Runtime, props);
        for (const name of ['f7-block-title', 'f7-list', 'f7-list-input', 'f7-block', 'f7-link', 'f7-button']) {
            app.component(name, { inheritAttrs: false, setup(_: unknown, { attrs, slots }: any) {
                captured.push({ name, attrs }); return () => h('div', slots.default?.());
            } });
        }
        app.config.warnHandler = () => undefined;
        await renderToString(app);
        const inputs = captured.filter(item => item.name === 'f7-list-input');
        for (const [index, value] of ['收入', '14', '21', '22'].entries()) inputs[index]!.attrs['onInput']({ target: { value } });
        inputs[4]!.attrs['onUpdate:value']('typed description');
        expect(b.draft.value).toMatchObject({ type: '收入', categoryId: '14', destinationAccountId: '22', description: 'typed description' });
        await captured.find(item => item.name === 'f7-link')!.attrs['onClick']();
        expect(b.ready.value).toBe(true);
        const buttons = captured.filter(item => item.name === 'f7-button');
        buttons[0]!.attrs['onClick'](); expect(emit).toHaveBeenCalledWith('closed');
        mockUpdate.mockResolvedValue({ data: { result: { previewItem: { id: 7, row_version: 3 } } } });
        await buttons[1]!.attrs['onClick'](); expect(mockUpdate).toHaveBeenCalledTimes(1);
    });
    test('loads current catalogs, keeps parents out of account choices and groups categories', async () => {
        const { bindings: b } = setup();
        await b.loadCatalogs();
        expect(b.ready.value).toBe(true);
        expect(b.accounts.value.map((a: any) => a.id)).toEqual(['21']);
        expect(b.categories.value.map((a: any) => a.name)).toEqual(['food', 'food/coffee']);
        b.draft.value.type = '收入'; expect(b.categories.value.map((a: any) => a.id)).toEqual(['14']);
    });
    test('sends only the category diff through the existing CAS writer', async () => {
        const { bindings: b, emit } = setup(); await b.loadCatalogs();
        b.draft.value.categoryId = '12';
        mockUpdate.mockResolvedValue({ data: { result: { previewItem: { id: 7, row_version: 3, category_id: 12 } } } });
        await b.save();
        expect(mockUpdate).toHaveBeenCalledWith({ sessionId: 'test', payload: { id: 7, expectedRowVersion: 2, categoryId: 12, isManuallyAnnotated: true } });
        expect(emit).toHaveBeenCalledWith('saved', expect.objectContaining({ row_version: 3 }));
        expect(emit).toHaveBeenLastCalledWith('busy', false);
    });
    test('409 rebases authority but retains the users draft and never retries automatically', async () => {
        const { bindings: b, emit, props } = setup(); await b.loadCatalogs(); b.draft.value.description = 'my edit';
        mockUpdate.mockRejectedValue(new Error('stale'));
        const latest = { ...props.row.record, row_version: 3, preview_description: 'other edit' };
        mockConflict.mockReturnValue({ previewItem: latest });
        await b.save();
        expect(mockUpdate).toHaveBeenCalledTimes(1);
        expect(emit).toHaveBeenCalledWith('rebase', latest);
        expect(b.draft.value.description).toBe('my edit');
        expect(b.error.value).toContain('Review your draft');
        expect(b.saving.value).toBe(false);
    });
    test('no-op closes without clearing signals, busy and unavailable states do not write', async () => {
        const { bindings: b, emit, props } = setup(); await b.save(); expect(mockUpdate).not.toHaveBeenCalled();
        await b.loadCatalogs(); b.saving.value = true; await b.save(); b.saving.value = false;
        props.disabled = true; await b.save(); props.disabled = false; await b.save();
        expect(mockUpdate).not.toHaveBeenCalled(); expect(emit).toHaveBeenCalledWith('closed');
        expect(emit).not.toHaveBeenCalledWith('busy', true);
    });
    test.each([undefined, { id: 99, row_version: 3 }, { id: 7, row_version: 0 }])('invalid save receipt %p keeps the form', async previewItem => {
        const { bindings: b, emit } = setup(); await b.loadCatalogs(); b.draft.value.description = 'changed';
        mockUpdate.mockResolvedValue({ data: { result: { previewItem } } }); await b.save();
        expect(b.error.value).toBe('Invalid preview response');
        expect(emit).not.toHaveBeenCalledWith('closed'); expect(b.saving.value).toBe(false);
    });
    test('catalog failures are retryable and unknown save errors are readable', async () => {
        const { bindings: b } = setup(); mockLoad.mockRejectedValueOnce({}); await b.loadCatalogs();
        expect(b.ready.value).toBe(false); expect(b.error.value).toContain('Failed to load');
        await b.loadCatalogs(); b.draft.value.description = 'changed'; mockUpdate.mockRejectedValue({}); await b.save();
        expect(b.error.value).toBe('Failed to save preview'); expect(b.draft.value.description).toBe('changed');
    });
});
