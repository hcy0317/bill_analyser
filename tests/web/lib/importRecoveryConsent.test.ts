import { describe, expect, jest, test } from '@jest/globals';
import { prepareImportRecoveryConsent } from '@/lib/importRecoveryConsent.ts';

const slot = (session_id: string, protectedState = false) => ({
    session_id, session_version: 2, status: 'preview', updated_at: '2026-10-05',
    file_count: 1, parsed_count: 20, preview_count: 18, preview_revision: '22',
    selected_count: 12, protected: protectedState
});
const plan = { sessions: [slot('new'), slot('old')], evict_session_ids: ['old'] };
describe('creation recovery consent', () => {
    test('decline is null and displays only the exact proposed target', async () => {
        const confirm = jest.fn<(...args: any[]) => Promise<boolean>>().mockResolvedValue(false);
        expect(await prepareImportRecoveryConsent(async () => plan, confirm)).toBeNull();
        expect(confirm).toHaveBeenCalledWith([plan.sessions[1]]);
    });
    test('accept returns the full ordered immutable server snapshot', async () => {
        const result = await prepareImportRecoveryConsent(async () => plan, async () => true);
        expect(result).toEqual(plan);
    });
    test('free slot needs no destructive prompt', async () => {
        const empty = { sessions: [], evict_session_ids: [] };
        const confirm = jest.fn<(...args: any[]) => Promise<boolean>>();
        expect(await prepareImportRecoveryConsent(async () => empty, confirm)).toEqual(empty);
        expect(confirm).not.toHaveBeenCalled();
    });
    test.each([
        { sessions: [slot('old', true)], evict_session_ids: ['old'] },
        { sessions: [], evict_session_ids: ['foreign'] }
    ])('cannot approve protected or missing target', async value => {
        const confirm = jest.fn<(...args: any[]) => Promise<boolean>>();
        await expect(prepareImportRecoveryConsent(async () => value, confirm)).rejects.toThrow();
        expect(confirm).not.toHaveBeenCalled();
    });
    test('failed planning never asks for confirmation', async () => {
        const confirm = jest.fn<(...args: any[]) => Promise<boolean>>();
        await expect(prepareImportRecoveryConsent(async () => { throw new Error('offline'); }, confirm)).rejects.toThrow('offline');
        expect(confirm).not.toHaveBeenCalled();
    });
});
