import { DEFAULT_IMPORT_API_TIMEOUT } from '@/consts/api.ts';
import { fetchImportStage, readImportStage } from './importStageTransport.ts';

interface ImportDedupResponse {
    success: boolean;
    error?: string;
    data?: {
        after_dedup?: number;
        preview_count?: number;
        preview?: unknown[];
        dedup_stats?: Record<string, unknown>;
    };
}

export async function requestImportDedup(sessionId: string): Promise<ImportDedupResponse> {
    const response = await fetchImportStage<ImportDedupResponse>('bills/import/v2/dedup', {
        method: 'POST',
        data: { session_id: sessionId, include_preview: false }
    }, '阶段2去重', DEFAULT_IMPORT_API_TIMEOUT);
    return readImportStage(response, '阶段2失败');
}
