import { describe, expect, test } from '@jest/globals';
import { previewStateSnapshot } from '../../../../helpers/importPreviewState.ts';
import { buildImportPreviewSignalViewModelFromRecord } from '@/views/desktop/transactions/import/importPreviewSignalProjection.ts';

describe('T05 canonical signal action authority', () => {
    test.each(['pending', 'auto_applied'] as const)('LLM %s remains reviewable despite stale legacy review flags', status => {
        const view = buildImportPreviewSignalViewModelFromRecord({ id: 1, row_version: 2,
            preview_state: previewStateSnapshot(['llm'], { llm: status }),
            matching: { llm: { review_status: 'rejected', suppressed: true, reason: 'candidate', suggested_category_id: 3 } } as never
        });
        expect(view.llm?.status).toBe('pending');
        expect(view.llm?.actions.map(a => a.decision)).toEqual(['accept', 'reject']);
    });
    test.each(['unknown', 'suppressed', 'absent', 'needs_review'] as const)('unsupported LLM state %s cannot create actions through legacy evidence', status => {
        const view = buildImportPreviewSignalViewModelFromRecord({ id: 1, row_version: 2,
            preview_state: previewStateSnapshot(['llm'], { llm: status }),
            matching: { llm: { review_status: 'pending', reason: 'candidate' } } as never
        });
        expect(view.llm).toBeNull();
        expect(view.signalFamilies).toEqual([]);
    });
    test('pending learning is not labelled automatic from stale green metadata', () => {
        const view = buildImportPreviewSignalViewModelFromRecord({ id: 1, row_version: 2,
            preview_state: previewStateSnapshot(['learning']),
            matching: { learning: { review_status: 'accepted', suppressed: true, auto_apply: true, mode: 'green', signal_state: 'green', reason: 'candidate' } } as never
        });
        expect(view.learning?.status).toBe('pending');
        expect(view.learning?.labelKey).toBe('Learning Suggestion');
        expect(view.learning?.actions.map(a => a.decision)).toEqual(['accept', 'reject']);
    });
});
