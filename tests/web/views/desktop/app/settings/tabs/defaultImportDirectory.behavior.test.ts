import { beforeEach, expect, jest, test } from '@jest/globals';
const { defineComponent, h, nextTick, reactive } = jest.requireActual('vue') as typeof import('@/../node_modules/vue');
import { mountWithHostRenderer } from '../../../../../helpers/hostRenderer';

const mockChoose = jest.fn<() => Promise<{ name: string }>>();
const mockClear = jest.fn<() => Promise<void>>();
const mockSnackbar = { showMessage: jest.fn(), showError: jest.fn() };
const mockSettings = reactive({ billImportDefaultDirectoryName: '' });

jest.mock('@/components/desktop/SnackBar.vue', () => ({
    __esModule: true,
    default: defineComponent({
        setup(_, { expose }) {
            expose(mockSnackbar);
            return () => h('stub');
        }
    })
}));
jest.mock('@/lib/importDirectoryPreference.ts', () => ({
    chooseDefaultImportDirectory: mockChoose,
    clearDefaultImportDirectory: mockClear
}));
jest.mock('@/locales/helpers.ts', () => ({ useI18n: () => ({ tt: (key: string) => `tt:${key}` }) }));
jest.mock('@/stores/setting.ts', () => ({
    useSettingsStore: () => ({
        appSettings: mockSettings,
        setBillImportDefaultDirectoryName: (name: string) => { mockSettings.billImportDefaultDirectoryName = name; }
    })
}));

import Card from '@/views/desktop/app/settings/tabs/DefaultImportDirectorySettingsCard.vue';

function mountCard() {
    return mountWithHostRenderer(Card, {}, ['v-col', 'v-card', 'v-card-text', 'v-row', 'v-text-field', 'v-btn']);
}

beforeEach(() => {
    jest.resetAllMocks();
    mockSettings.billImportDefaultDirectoryName = '';
});

test('choosing a folder ignores repeated clicks and sends one untranslated key to the snackbar', async () => {
    const { state, app } = mountCard();
    try {
        await nextTick();
        expect(state.displayName).toBe('tt:Browser default');
        mockChoose.mockResolvedValueOnce({ name: 'Bills' });
        await Promise.all([state.chooseDirectory(), state.chooseDirectory()]);
        expect(mockChoose).toHaveBeenCalledTimes(1);
        expect(state.displayName).toBe('Bills');
        expect(mockSnackbar.showMessage).toHaveBeenCalledWith('Default import folder updated');
        await state.resetDirectory();
        expect(state.displayName).toBe('tt:Browser default');
    } finally {
        app.unmount();
    }
});

test('ignores picker cancellation and reports choose/reset errors without changing the folder', async () => {
    const { state, app } = mountCard();
    try {
        await nextTick();
        mockChoose.mockRejectedValueOnce(new DOMException('cancelled', 'AbortError'));
        await state.chooseDirectory();
        expect(mockSnackbar.showError).not.toHaveBeenCalled();
        for (const failure of [new Error('denied'), 'denied']) {
            mockChoose.mockRejectedValueOnce(failure);
            mockClear.mockRejectedValueOnce(failure);
            await state.chooseDirectory();
            await state.resetDirectory();
            expect(state.selecting).toBe(false);
        }
        expect(mockSnackbar.showError.mock.calls).toEqual(Array(4).fill(['denied']));
    } finally {
        app.unmount();
    }
});
