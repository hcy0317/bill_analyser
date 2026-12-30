import axios from 'axios';

import { getApiErrorMessage } from '@/lib/api_error.ts';
import type {
    ImportPreviewExpectedState,
    ImportPreviewRecord
} from '@/models/import_preview.ts';

import {
    buildApiResponse,
    type ApiDataResponse,
    type ApiRequestConfig,
    type ApiResponsePromise
} from './http.ts';

export interface ImportPreviewRecurringCandidate {
    id: number;
    name: string;
    matchScore: number;
    matchReasons: string[];
    matchedOccurrenceDate: string;
}

interface ImportPreviewRecurringCandidatesResponse {
    linkedRecurringId: number | null;
    candidates: ImportPreviewRecurringCandidate[];
}

interface ImportPreviewRecurringDecisionResponse {
    previewId?: number;
    sessionId?: string;
    recurringId?: number | null;
    previewItem?: ImportPreviewRecord;
    preview?: ImportPreviewRecord[];
}

interface ImportPreviewRecurringDecisionPayload {
    expectedState: ImportPreviewExpectedState;
    responseMode: 'preview-item';
    recurringId?: number;
}

const importPreviewRecurringServices = {
    getImportPreviewRecurringCandidates: async ({ previewId }: { previewId: number }): ApiResponsePromise<ImportPreviewRecurringCandidatesResponse> => {
        const endpoint = `bills/import/v2/preview-item/${encodeURIComponent(previewId)}/recurring-candidates`;
        const config: Pick<ApiRequestConfig, 'ignoreError' | 'timeout'> = { ignoreError: true, timeout: 0 };
        const response = await axios.get<ApiDataResponse<ImportPreviewRecurringCandidatesResponse> & { error?: string }>(endpoint, config).catch(async (error: unknown) => {
            if (!axios.isAxiosError(error) || !error.response) {
                throw new Error(error instanceof Error && error.message ? error.message : 'Unknown error');
            }
            const { status, data } = error.response;
            const reason = data && typeof data === 'object' ? getApiErrorMessage({ response: { data } }) : null;
            const message = reason && !reason.startsWith('<') ? reason : 'Unknown error';
            throw new Error(`Load recurring candidates failed: ${status} ${message}`);
        });
        if (!response.data?.success || !response.data.data) {
            throw new Error(response.data?.error || 'Unknown error');
        }
        return buildApiResponse(response, response.data.data);
    },
    updateImportPreviewRecurringMatch: ({
        previewId,
        recurringId,
        expectedState
    }: {
        previewId: number;
        recurringId: number | null;
        expectedState: ImportPreviewExpectedState;
    }): ApiResponsePromise<ImportPreviewRecurringDecisionResponse> => {
        const endpoint = `bills/import/v2/preview-item/${encodeURIComponent(previewId)}/recurring-match`;
        const payload: ImportPreviewRecurringDecisionPayload = {
            expectedState,
            responseMode: 'preview-item'
        };
        if (recurringId === null) {
            return axios.delete<ApiDataResponse<ImportPreviewRecurringDecisionResponse>>(
                endpoint,
                { data: payload }
            ).then(response => buildApiResponse(response, response.data?.data));
        }
        return axios.put<ApiDataResponse<ImportPreviewRecurringDecisionResponse>>(
            endpoint,
            { ...payload, recurringId }
        ).then(response => buildApiResponse(response, response.data?.data));
    }
};

export default importPreviewRecurringServices;
