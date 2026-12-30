import services from '@/lib/services.ts';
import type { ImportPreviewDecisionName, ImportPreviewDecisionResponse, ImportPreviewExpectedState, ImportPreviewRecord } from '@/models/import_preview.ts';
import { withImportPreviewRowVersion } from '@/lib/importConfirmReview.ts';
import type { MobileImportPreviewRow } from './types.ts';

interface ReviewOptions {
    sessionId: string;
    blocked: () => boolean;
    invalidateReads: () => void;
    reload: () => Promise<void>;
    showToast: (message: string) => void;
    applyConflict: (row: MobileImportPreviewRow, preview: ImportPreviewRecord) => void;
    applyResult: (result?: ImportPreviewDecisionResponse) => void;
}

export function createMobileImportReview(options: ReviewOptions) {
    async function perform(row: MobileImportPreviewRow, request: (expected: ImportPreviewExpectedState) => Promise<unknown>, fallback: string): Promise<void> {
        if (row.busy || options.blocked()) return;
        row.busy = true;
        options.invalidateReads();
        let requested = false;
        try {
            const expected = withImportPreviewRowVersion({ sessionId: options.sessionId }, row.record.row_version);
            requested = true;
            const response = await request(expected) as { data?: { result?: ImportPreviewDecisionResponse } } | undefined;
            options.applyResult(response?.data?.result);
            await options.reload();
        } catch (error) {
            options.showToast(error instanceof Error && error.message ? error.message : fallback);
            const conflict = services.getImportPreviewRowVersionConflict(error);
            if (conflict && Number(conflict.previewItem.id) === row.id) {
                options.applyConflict(row, conflict.previewItem);
            } else if (requested) {
                await options.reload();
            }
        } finally {
            row.busy = false;
        }
    }
    function reviewTransfer(row: MobileImportPreviewRow, decision: ImportPreviewDecisionName): Promise<void> {
        return perform(row, expectedState => services.reviewImportTransferDecision({
            previewId: row.id, decision, payload: { expectedState, responseMode: 'preview-item' }
        }), 'Transfer decision failed');
    }
    function reviewLearning(row: MobileImportPreviewRow, decision: ImportPreviewDecisionName): Promise<void> {
        return perform(row, expectedState => {
            const request = { candidateId: `preview:${row.id}:learning`, payload: { expectedState, responseMode: 'preview-item' as const } };
            if (decision === 'accept') return services.acceptMatchingCandidate(request);
            if (decision === 'reject') return services.rejectMatchingCandidate(request);
            return services.clearMatchingCandidate(request);
        }, 'Learning decision failed');
    }
    async function reviewLlm(row: MobileImportPreviewRow, decision: ImportPreviewDecisionName): Promise<void> {
        if (decision === 'clear') return;
        return perform(row, expectedState => {
            const request = { sessionId: options.sessionId, previewId: row.id, suggestion: row.record.matching?.llm || {}, expectedState };
            return decision === 'accept' ? services.llmPreviewRecommendAccept(request) : services.llmPreviewRecommendReject(request);
        }, 'LLM recommendation decision failed');
    }
    function reclassify(row: MobileImportPreviewRow): Promise<void> {
        return perform(row, expectedState => services.reclassifyImportPreview({ sessionId: options.sessionId,
            previewUpdates: [{ id: row.id, expected_row_version: expectedState.rowVersion }] }), 'Failed to reclassify import preview');
    }
    return { reviewTransfer, reviewLearning, reviewLlm, reclassify };
}
