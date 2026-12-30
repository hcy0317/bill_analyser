import type { ImportPreviewRecord } from '@/models/import_preview.ts';
import type { UpdateImportPreviewItemPayload } from '@/lib/services/importPreview.ts';
import { withImportPreviewRowVersion } from '@/lib/importConfirmReview.ts';

export interface PreviewEditDraft {
    type: string;
    categoryId: string;
    sourceAccountId: string;
    destinationAccountId: string;
    description: string;
}
export function createPreviewEditDraft(row: ImportPreviewRecord): PreviewEditDraft {
    return { type: row.preview_type || '支出', categoryId: String(row.category_id ?? row.categoryId ?? ''),
        sourceAccountId: String(row.preview_source_account_id ?? ''), destinationAccountId: String(row.preview_destination_account_id ?? ''),
        description: row.preview_description || '' };
}
function identity(value: string): number | null {
    if (!value.trim()) return null;
    const id = Number(value);
    if (!/^\d+$/.test(value) || !Number.isSafeInteger(id) || id <= 0) throw new Error('Invalid preview identity');
    return id;
}
export function buildPreviewEditPayload(draft: PreviewEditDraft, baseline: PreviewEditDraft, row: ImportPreviewRecord): UpdateImportPreviewItemPayload {
    const payload: UpdateImportPreviewItemPayload = { id: row.id, expectedRowVersion: withImportPreviewRowVersion({ sessionId: '' }, row.row_version).rowVersion };
    for (const key of ['categoryId', 'sourceAccountId', 'destinationAccountId'] as const) {
        if (draft[key] !== baseline[key]) payload[key] = identity(draft[key]);
    }
    if (draft.type !== baseline.type) {
        if (!['收入', '支出', '转账', '投资'].includes(draft.type)) throw new Error('Invalid preview type');
        payload.type = draft.type;
    }
    if (draft.description !== baseline.description) payload.description = draft.description;
    if (Object.keys(payload).length > 2) payload.isManuallyAnnotated = true;
    return payload;
}
