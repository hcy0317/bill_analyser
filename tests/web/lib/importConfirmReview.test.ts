import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { captureImportConfirmScope, buildReviewedImportConfirmCommand, isUncertainImportConfirmError, buildImportPreviewHistoryRewriteOperationAcknowledgement, withImportPreviewRowVersion } from '@/lib/importConfirmReview.ts';
import { formatImportConfirmConflictMessage, getImportConfirmConflictKind } from '@/lib/importConfirmReview.ts';

describe('import confirmation ownership', () => {
    it('mobile confirmation and row-version proof never use desktop confirmation modules', () => {
        const mobile = resolve(__dirname, '../../../src/web/src/views/mobile/transactions');
        const page = readFileSync(resolve(mobile, 'ImportPreviewPage.vue'), 'utf8');
        for (const path of ['ImportPreviewPage.vue', 'import-preview/editor.ts', 'import-preview/review.ts']) {
            const source = readFileSync(resolve(mobile, path), 'utf8');
            expect(source).not.toMatch(/from ['"][^'"]*desktop\/transactions\/import\/checkDataCandidateReview/);
        }
        expect(page).not.toMatch(/import\s*\{[^}]*buildImportPreviewHistoryRewriteOperationAcknowledgement[^}]*\}\s*from ['"][^'"]*desktop/);
    });
});

const historyOperation = {
    preview_id: 201, history_bill_id: 7, history_bill_version: 3, operation_id: 'operation-201',
    planned_operation: 'update_history', acknowledgement_token: 'history-proof'
};
const plan = { plan_token: 'a'.repeat(64), session_version: 2, selected_count: 201, history_operations: [historyOperation] };

describe('reviewed import confirmation', () => {
    it('keeps row-version and history evidence valid through the same shared boundary', () => {
        expect(withImportPreviewRowVersion({ sessionId: 'stage' }, 6)).toEqual({ sessionId: 'stage', rowVersion: 6 });
        expect(() => withImportPreviewRowVersion({ sessionId: 'stage' }, undefined)).toThrow('row version is required');
        const evidence = {
            reconciliationPlannedOperation: 'update_history', reconciliationOperationId: 'operation-201',
            reconciliationAcknowledgementToken: 'history-proof', reconciliationHistoryBillId: '7',
            reconciliationHistoryBillVersion: 3
        };
        expect(buildImportPreviewHistoryRewriteOperationAcknowledgement('201', evidence)).toEqual(historyOperation);
        expect(buildImportPreviewHistoryRewriteOperationAcknowledgement(201, { ...evidence, reconciliationAcknowledgementToken: '' })).toBeNull();
        expect(buildImportPreviewHistoryRewriteOperationAcknowledgement(201, { ...evidence, reconciliationPlannedOperation: 'new_bill' })).toBeNull();
    });

    it('binds the prepared draft and operations to the server proof without refetching versions', () => {
        const source = { sessionId: 'stage', previewUpdates: [{ id: 2, expected_row_version: 6, preview_amount_cents: 1200 }], preserveUnpatchedSelection: true };
        const snapshot = captureImportConfirmScope(source);
        source.previewUpdates[0]!.preview_amount_cents = 9900;
        const command = buildReviewedImportConfirmCommand(snapshot, plan);
        expect(command.previewUpdates).toEqual([{ id: 2, expected_row_version: 6, preview_amount_cents: 1200 }]);
        expect(command.confirmPlanToken).toBe(plan.plan_token);
        expect(command.expectedSessionVersion).toBe(2);
        expect(command.historyRewriteAcknowledgement).toMatchObject({
            acknowledged: true, selected_preview_ids: [201], operations: [historyOperation],
            selection_scope: { selected_count: 201, history_rewrite_count: 1 }
        });
    });

    it('preserves explicit mobile selection without inventing a history acknowledgement', () => {
        const scope = captureImportConfirmScope({ sessionId: 'stage', selectedIds: [8, 10] });
        const reviewed = buildReviewedImportConfirmCommand(scope, { ...plan, selected_count: 2, history_operations: [] });
        expect(reviewed.selectedIds).toEqual([8, 10]);
        expect(reviewed.historyRewriteAcknowledgement).toBeUndefined();
    });

    it.each([{ ...plan, plan_token: '' }, { ...plan, session_version: 0 }, { ...plan, selected_count: -1 }, { ...plan, history_operations: null }])('does not turn an invalid review into a writable command', invalid => {
        expect(() => buildReviewedImportConfirmCommand({ sessionId: 'stage' }, invalid)).toThrow('Invalid import confirmation plan');
    });

    it('distinguishes unknown delivery from a definitive conflict', () => {
        expect(isUncertainImportConfirmError(new Error('timed out'))).toBe(true);
        expect(isUncertainImportConfirmError({ response: { status: 503 } })).toBe(true);
        expect(isUncertainImportConfirmError({ response: { status: 408 } })).toBe(true);
        expect(isUncertainImportConfirmError({ response: { status: 409 } })).toBe(false);
        expect(isUncertainImportConfirmError({ response: { status: 428 } })).toBe(false);
    });

    it('interprets 409 confirm conflict codes and formats mobile and desktop hints', () => {
        expect(getImportConfirmConflictKind(null)).toBeNull();
        expect(getImportConfirmConflictKind({ response: { status: 500 } })).toBeNull();
        expect(formatImportConfirmConflictMessage({ response: { status: 400 } })).toBeNull();

        const historyConflict = { response: { status: 409, data: { code: 'IMPORT_CONFIRM_REVIEW_CONFLICT', data: { reason: 'history_changed' } } } };
        const previewConflict = { response: { status: 409, data: { code: 'IMPORT_CONFIRM_REVIEW_CONFLICT', data: { reason: 'preview_changed' } } } };
        const previewFallbackConflict = { response: { status: 409, data: { code: 'IMPORT_CONFIRM_REVIEW_CONFLICT' } } };
        const rowConflict = { response: { status: 409, data: { code: 'PREVIEW_ROW_VERSION_CONFLICT' } } };
        const sessionConflict = { response: { status: 409, data: { code: 'IMPORT_SESSION_VERSION_CONFLICT' } } };
        const genericConflict = { response: { status: 409 } };

        expect(getImportConfirmConflictKind(historyConflict)).toBe('history_changed');
        expect(getImportConfirmConflictKind(previewConflict)).toBe('preview_changed');
        expect(getImportConfirmConflictKind(previewFallbackConflict)).toBe('preview_changed');
        expect(getImportConfirmConflictKind(rowConflict)).toBe('row_version_conflict');
        expect(getImportConfirmConflictKind(sessionConflict)).toBe('session_version_conflict');
        expect(getImportConfirmConflictKind(genericConflict)).toBe('unknown_conflict');

        expect(formatImportConfirmConflictMessage(historyConflict)).toContain('history transaction changed');
        expect(formatImportConfirmConflictMessage(previewConflict, 'mobile')).toContain('Import preview changed');
        expect(formatImportConfirmConflictMessage(rowConflict, 'mobile')).toContain('preview row changed');
        expect(formatImportConfirmConflictMessage(sessionConflict, 'mobile')).toContain('Import session changed, preview refreshed');
        expect(formatImportConfirmConflictMessage(genericConflict, 'mobile')).toBe('Import session changed, please refresh');

        expect(formatImportConfirmConflictMessage(historyConflict, 'desktop')).toBe('匹配的历史账单已变化，预览已刷新，请重新核对后确认');
        expect(formatImportConfirmConflictMessage(previewConflict, 'desktop')).toBe('导入预览已变化，预览已刷新，请重新核对后确认');
        expect(formatImportConfirmConflictMessage(rowConflict, 'desktop')).toBe('预览行版本已变化，预览已刷新，请重新核对后确认');
        expect(formatImportConfirmConflictMessage(sessionConflict, 'desktop')).toBe('导入会话已变化，预览已刷新，请重新核对后确认');
        expect(formatImportConfirmConflictMessage(genericConflict, 'desktop')).toBe('导入会话已变化，请刷新预览后重试');
    });
});
