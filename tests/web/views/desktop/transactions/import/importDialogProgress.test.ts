import fs from 'node:fs';
import path from 'node:path';

import { describe, expect, test } from '@jest/globals';

function readImportDialogSource(): string {
    return fs.readFileSync(path.resolve(process.cwd(), 'src/views/desktop/transactions/import/ImportDialog.vue'), 'utf-8');
}

function readImportFlowProgressSource(): string {
    return fs.readFileSync(
        path.resolve(process.cwd(), 'src/views/desktop/transactions/import/import-dialog/useImportFlowProgress.ts'),
        'utf-8'
    );
}

function readTransactionListTemplate(): string {
    return fs.readFileSync(
        path.resolve(process.cwd(), 'src/views/desktop/transactions/list/ListPage.template.html'),
        'utf-8'
    );
}

describe('import dialog progress UI contract', () => {
    test('uses active import-flow progress instead of the obsolete StepsBar copy', () => {
        const dialogSource = readImportDialogSource();
        const progressSource = readImportFlowProgressSource();

        expect(dialogSource).not.toContain('<steps-bar');
        expect(dialogSource).toContain('import-flow-progress');
        expect(progressSource).toContain("'selectSource'");
        expect(progressSource).toContain("'parseStageRows'");
        expect(progressSource).toContain("'reviewPreview'");
        expect(progressSource).toContain("'confirmImport'");
        expect(progressSource).toContain("'result'");
    });

    test('keeps the parser-first v2 stages on the Rust REST import chain', () => {
        const dialogSource = readImportDialogSource();
        const parseServiceSource = fs.readFileSync(
            path.resolve(process.cwd(), 'src/lib/services/importParse.ts'),
            'utf-8'
        );
        const dedupServiceSource = fs.readFileSync(
            path.resolve(process.cwd(), 'src/lib/services/importDedup.ts'),
            'utf-8'
        );

        expect(dialogSource).toContain("import { requestImportParse } from '@/lib/services/importParse.ts';");
        expect(dialogSource).toContain('await requestImportParse(formData)');
        expect(dialogSource).not.toContain('/api/bills/import/v2/parse');
        expect(parseServiceSource).toContain("'bills/import/v2/parse'");
        expect(dialogSource).toContain("import { requestImportDedup } from '@/lib/services/importDedup.ts';");
        expect(dialogSource).toContain('await requestImportDedup(serverSessionId.value)');
        expect(dialogSource).not.toContain('/api/bills/import/v2/dedup');
        expect(dedupServiceSource).toContain("'bills/import/v2/dedup'");
        expect(dialogSource).toContain('services.prepareImportConfirmPlan');
        expect(dialogSource).toContain('services.confirmImportPreview');
    });

    test('allows idle close but keeps the preview open during active work or source binding', () => {
        const dialogSource = readImportDialogSource();
        const callerSource = readTransactionListTemplate();

        expect(dialogSource).toContain(':persistent="loading || submitting || showSourceBindingDialog || showParserDefaultsDialog"');
        expect(dialogSource).toContain('@update:model-value="onDialogVisibilityChange"');
        expect(callerSource).toContain('<import-dialog ref="importDialog" />');
        expect(callerSource).not.toContain('<import-dialog ref="importDialog" :persistent="true"');
    });
});
