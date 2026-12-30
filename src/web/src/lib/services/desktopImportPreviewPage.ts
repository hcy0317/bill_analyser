import type { AxiosResponse } from 'axios';

import type { ImportPreviewPageData } from '@/models/import_preview.ts';
import { fetchImportStage, readImportStage } from './importStageTransport.ts';

interface DesktopImportPreviewPageResponse {
    success: boolean;
    error?: string;
    data?: ImportPreviewPageData;
}

// The caller checks request and session ownership before interpreting the Axios envelope.
export function requestDesktopImportPreviewPage(
    sessionId: string,
    searchParams: URLSearchParams,
    signal: AbortSignal
): Promise<AxiosResponse<DesktopImportPreviewPageResponse>> {
    return fetchImportStage(
        `bills/import/v2/preview/${encodeURIComponent(sessionId)}`,
        { method: 'GET', params: searchParams, signal },
        '预览分页加载'
    );
}

export async function readDesktopImportPreviewPage(
    response: AxiosResponse<DesktopImportPreviewPageResponse>
): Promise<DesktopImportPreviewPageResponse> {
    return readImportStage(response, '获取预览分页失败');
}
