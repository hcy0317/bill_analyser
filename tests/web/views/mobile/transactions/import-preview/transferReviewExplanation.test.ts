import { describe, expect, test } from '@jest/globals';
import { normalizeImportMatchingPayload } from '@/models/imported_transaction/matching.ts';
import { rowSubtitle } from '@/views/mobile/transactions/import-preview/display.ts';

describe('transfer abstention evidence is explanatory, not a new signal family', () => {
    test('preserves the reason through desktop normalization and mobile text translation', () => {
        const matching = normalizeImportMatchingPayload({transfer_review:{reason:'ambiguous',read_only:true}})!;
        const row={record:{id:1,row_version:1,matching}};
        expect(matching.transfer_review).toEqual({reason:'ambiguous',read_only:true});
        expect(rowSubtitle(row, key => `translated:${key}`)).toContain('translated:ambiguous');
        expect(rowSubtitle(row)).toContain('ambiguous');
        matching.transfer_review!.read_only=false;
        expect(rowSubtitle(row)).not.toContain('ambiguous');
    });
});
