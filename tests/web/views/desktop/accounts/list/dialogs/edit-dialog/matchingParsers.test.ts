import { describe, expect, jest, test, beforeEach } from '@jest/globals';
const { computed, effectScope, ref } = jest.requireActual('vue') as typeof import('@/../node_modules/vue');
import { useMatchingParsers } from '@/views/desktop/accounts/list/dialogs/edit-dialog/useMatchingParsers.ts';

const mockGet = jest.fn<() => Promise<unknown>>();
const mockSet = jest.fn<(change: { parserId: string; sourceAccountId: number | null }) => Promise<unknown>>();
jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: {
    getImportParserAccountDefaults: () => mockGet(),
    setImportParserAccountDefault: (change: { parserId: string; sourceAccountId: number | null }) => mockSet(change)
} }));
const rows = [
    { parser_id: 'a', name: 'A', source_account_id: 42 },
    { parser_id: 'b', name: 'B', source_account_id: 43 },
    { parser_id: 'c', name: 'C', source_account_id: null }
];
const envelope = (result: unknown, success = true) => ({ data: { success, result } });
const settle = async () => { await Promise.resolve(); await Promise.resolve(); };
function setup(initialId: number | null = 42) {
    const id = ref(initialId);
    const scope = effectScope();
    const state = scope.run(() => useMatchingParsers(computed(() => id.value)))!;
    return { id, state, scope };
}
beforeEach(() => {
    mockGet.mockReset().mockResolvedValue(envelope(rows));
    mockSet.mockReset().mockImplementation(async change => envelope({
        ...rows.find(row => row.parser_id === change.parserId), source_account_id: change.sourceAccountId
    }));
});

describe('account matching parsers', () => {
    test('loads only persisted account mappings and writes explicit additions/removals', async () => {
        const { id, state, scope } = setup(null);
        expect(mockGet).not.toHaveBeenCalled();
        id.value = 42;
        await settle();
        expect(state.selected.value).toEqual(['a']);
        expect(state.canSave.value).toBe(false);
        await state.save();
        expect(mockSet).not.toHaveBeenCalled();
        state.selected.value = ['b'];
        await state.save();
        expect(mockSet.mock.calls).toEqual([[{ parserId: 'a', sourceAccountId: null }], [{ parserId: 'b', sourceAccountId: 42 }]]);
        expect(state.status.value).toBe('saved');
        expect(state.canSave.value).toBe(false);
        scope.stop();
    });
    test('does not overwrite a changed prior target after loading', async () => {
        const { state, scope } = setup();
        await settle();
        state.selected.value = ['a', 'b'];
        mockGet.mockResolvedValueOnce(envelope(rows.map(row => row.parser_id === 'b' ? { ...row, source_account_id: 44 } : row)));
        await state.save();
        expect(mockSet).not.toHaveBeenCalled();
        expect(state.status.value).toBe('unknown');
        expect(state.canSave.value).toBe(false);
        scope.stop();
    });
    test('partial failure does not claim success and requires reload', async () => {
        const { state, scope } = setup();
        await settle();
        state.selected.value = ['b'];
        mockSet.mockResolvedValueOnce(envelope({ ...rows[0], source_account_id: null })).mockRejectedValueOnce(new Error('failed'));
        await state.save();
        expect(state.status.value).toBe('unknown');
        expect(state.canSave.value).toBe(false);
        expect(state.saving.value).toBe(false);
        mockGet.mockResolvedValueOnce(envelope([{ ...rows[0], source_account_id: null }, rows[1], rows[2]]));
        await state.refresh();
        expect(state.selected.value).toEqual([]);
        expect(state.status.value).toBe('ready');
        scope.stop();
    });
    test('rejects invalid registry and stale response on switched account', async () => {
        let resolve!: (value: unknown) => void;
        mockGet.mockReturnValueOnce(new Promise(done => { resolve = done; }));
        const { id, state, scope } = setup();
        id.value = 43;
        await settle();
        resolve(envelope(rows));
        await settle();
        expect(state.selected.value).toEqual(['b']);
        mockGet.mockResolvedValueOnce(envelope([rows[0], rows[0]]));
        await state.refresh();
        expect(state.status.value).toBe('load-error');
        expect(state.canSave.value).toBe(false);
        scope.stop();
    });
});
