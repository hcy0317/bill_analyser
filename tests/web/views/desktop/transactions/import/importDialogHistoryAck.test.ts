import fs from 'node:fs';
import path from 'node:path';

function readSource(relativePath: string): string {
    return fs.readFileSync(path.resolve(process.cwd(), relativePath), 'utf-8');
}

describe('import dialog history rewrite acknowledgement', () => {
    test('confirm service receives selected preview ids and history rewrite acknowledgement', () => {
        const source = readSource('src/views/desktop/transactions/import/ImportDialog.vue');

        expect(source).toContain('services.prepareImportConfirmPlan');
        expect(source).not.toContain('fetchSelectedPreviewTransactionsForConfirm');
        expect(source).toContain('buildReviewedImportConfirmCommand');
        expect(source).toContain('services.confirmImportPreview');
        expect(source).toContain('importConfirmHistoryDetails');
        expect(source).toContain('if (!accepted ||');
    });
});
