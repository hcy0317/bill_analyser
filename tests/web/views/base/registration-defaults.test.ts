import { describe, expect, test, jest } from '@jest/globals';
const { ref, nextTick } = jest.requireActual('vue') as any;
import { useRegistrationDefaults } from '@/views/base/useRegistrationDefaults';

const mockGet = jest.fn<(...args: any[]) => Promise<any>>();
jest.mock('vue', () => ({ ...jest.requireActual('vue') as object, onMounted: jest.fn() }));
jest.mock('@/lib/services', () => ({ __esModule: true, default: { getRegistrationDefaults: (...args: any[]) => mockGet(...args) } }));

describe('registration authoritative defaults', () => {
    test('independent opt-ins send only the chosen canonical package', async () => {
        mockGet.mockResolvedValue({ data: { success: true, result: { version: 'standard_daily_v1', baseAccounts: [], accounts: [], categories: [] } } });
        const state = useRegistrationDefaults(ref('zh_Hans'));
        await state.loadDefaults();
        expect(state.defaultsReady.value).toBe(true);
        expect(state.defaultPackage.value).toBeUndefined();
        state.usePresetAccounts.value = true;
        expect(state.defaultPackage.value).toBe('standard_accounts_v1');
        state.usePresetCategories.value = true;
        expect(state.defaultPackage.value).toBe('standard_daily_v1');
        state.usePresetAccounts.value = false;
        expect(state.defaultPackage.value).toBe('standard_categories_v1');
    });

    test('failed preview blocks registration and explicit retry recovers', async () => {
        mockGet.mockRejectedValueOnce(new Error('offline'));
        const state = useRegistrationDefaults(ref('en'));
        await state.loadDefaults();
        expect(state.defaultsReady.value).toBe(false);
        expect(state.defaultsError.value).toBe(true);
        expect(state.defaults.value).toBeUndefined();
        mockGet.mockResolvedValueOnce({ data: { success: true, result: { version: 'standard_daily_v1', baseAccounts: [], accounts: [], categories: [] } } });
        await state.loadDefaults();
        expect(state.defaultsReady.value).toBe(true);
        expect(state.defaultsError.value).toBe(false);
    });

    test('an obsolete language response cannot replace the current catalog', async () => {
        let resolveOld!: (value: any) => void;
        mockGet.mockImplementationOnce(() => new Promise(resolve => { resolveOld = resolve; }));
        const language = ref('zh_Hans');
        const state = useRegistrationDefaults(language);
        const old = state.loadDefaults();
        mockGet.mockResolvedValueOnce({ data: { success: true, result: { version: 'standard_daily_v1', baseAccounts: [{ name: 'Cash' }], accounts: [], categories: [] } } });
        language.value = 'en';
        await nextTick(); await nextTick();
        resolveOld({ data: { success: true, result: { version: 'old', baseAccounts: [{ name: '现金' }] } } });
        await old;
        expect(state.defaults.value?.baseAccounts[0]?.name).toBe('Cash');
    });
});
