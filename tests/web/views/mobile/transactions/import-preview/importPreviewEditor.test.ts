import { describe, test, expect } from '@jest/globals';
import { createPreviewEditDraft, buildPreviewEditPayload } from '@/views/mobile/transactions/import-preview/editor.ts';

describe('mobile preview identity edit payload', () => {
    const row = { id: 7, row_version: 2, category_id: 11, preview_type: '支出', preview_source_account_id: 21, preview_description: 'original' };
    test('only changed fields obtain manual ownership and money is untouched', () => {
        const original = createPreviewEditDraft(row);
        expect(buildPreviewEditPayload({ ...original, categoryId: '12' }, original, row)).toEqual({ id: 7, expectedRowVersion: 2, categoryId: 12, isManuallyAnnotated: true });
        expect(buildPreviewEditPayload(original, original, row)).toEqual({ id: 7, expectedRowVersion: 2 });
    });
    test('explicit clearing is null and retry uses the new authoritative token', () => {
        const original = createPreviewEditDraft(row);
        expect(buildPreviewEditPayload({ ...original, sourceAccountId: '' }, original, { ...row, row_version: 3 })).toEqual({ id: 7, expectedRowVersion: 3, sourceAccountId: null, isManuallyAnnotated: true });
    });
    test.each(['3x', '-1', '0', '1.1', '9007199254740993'])('invalid canonical identity %s is rejected before writing', id => {
        const original = createPreviewEditDraft(row);
        expect(() => buildPreviewEditPayload({ ...original, categoryId: id }, original, row)).toThrow();
    });
    test('missing row version fails before mutation', () => {
        const original = createPreviewEditDraft(row);
        expect(() => buildPreviewEditPayload(original, original, { ...row, row_version: 0 })).toThrow();
    });
    test('type edits are explicit, unknown types rejected, and empty server fields have safe drafts', () => {
        const original = createPreviewEditDraft({ id: 8, row_version: 1 });
        expect(original).toEqual({ type: '支出', categoryId: '', sourceAccountId: '', destinationAccountId: '', description: '' });
        expect(buildPreviewEditPayload({ ...original, type: '转账', destinationAccountId: '22', description: 'changed' }, original, row)).toMatchObject({ type: '转账', destinationAccountId: 22, description: 'changed', isManuallyAnnotated: true });
        expect(() => buildPreviewEditPayload({ ...original, type: 'unknown' }, original, row)).toThrow('Invalid preview type');
    });
});
