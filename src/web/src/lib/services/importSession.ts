import axios from 'axios';
import type { ImportRecoveryCreationPlan } from '@/models/import_recovery.ts';

import { DEFAULT_IMPORT_API_TIMEOUT } from '@/consts/api.ts';
import type {
    ImportPreviewConfirmCommand,
    ImportPreviewConfirmPayload,
    ImportConfirmReviewPlan,
    ImportConfirmReviewScope,
    ImportConfirmResult,
    ImportSessionSummary,
    ImportSessionVersionConflict
} from '@/models/import_preview.ts';

import {
    buildApiResponse,
    getApiConflictPayload,
    type ApiDataResponse,
    type ApiRequestConfig,
    type ApiResponsePromise
} from './http.ts';

interface ImportSessionVersionConflictPayload {
    expected_session_version?: unknown;
    actual_session_version?: unknown;
    session?: unknown;
}

function getImportSessionVersionConflict(error: unknown): ImportSessionVersionConflict | null {
    const data = getApiConflictPayload(error, 'IMPORT_SESSION_VERSION_CONFLICT');
    if (!data) {
        return null;
    }
    const conflict = data as ImportSessionVersionConflictPayload;
    const expected = conflict.expected_session_version;
    const actual = conflict.actual_session_version;
    const session = conflict.session;
    if (
        !Number.isInteger(expected)
        || !Number.isInteger(actual)
        || !session
        || typeof session !== 'object'
    ) {
        return null;
    }
    return {
        expected_session_version: expected as number,
        actual_session_version: actual as number,
        session: session as ImportSessionSummary
    };
}

function importSessionPath(sessionId: string): string {
    return `bills/import/v2/session/${encodeURIComponent(sessionId)}`;
}

const importSessionServices = {
    getImportRecoveryCreationPlan: (): ApiResponsePromise<ImportRecoveryCreationPlan> => (
        axios.get<ApiDataResponse<ImportRecoveryCreationPlan>>('bills/import/v2/sessions/creation-plan')
            .then(response => buildApiResponse(response, response.data?.data))
    ),
    getImportSessionVersionConflict,
    getImportSession: ({ sessionId }: { sessionId: string }): ApiResponsePromise<ImportSessionSummary> => (
        axios.get<ApiDataResponse<ImportSessionSummary>>(importSessionPath(sessionId))
            .then(response => buildApiResponse(response, response.data?.data))
    ),
    deleteImportSession: async ({ sessionId }: { sessionId: string }): Promise<void> => {
        // A missing session also returns HTTP 200 (success: false); both outcomes finish cleanup.
        // Keep cleanup without a deadline or a global 401 reload so the dialog owns the error.
        const config: Pick<ApiRequestConfig, 'ignoreError' | 'timeout'> = { ignoreError: true, timeout: 0 };
        try {
            await axios.delete(importSessionPath(sessionId), config);
        } catch (error) {
            if (axios.isAxiosError(error) && error.response) {
                throw new Error(`清理导入会话失败（HTTP ${error.response.status}）`);
            }
            throw error;
        }
    },
    getRecoverableImportSessions: (): ApiResponsePromise<ImportSessionSummary[]> => (
        axios.get<ApiDataResponse<ImportSessionSummary[]>>(
            'bills/import/v2/sessions/recoverable'
        ).then(response => buildApiResponse(response, response.data?.data || []))
    ),
    prepareImportConfirmPlan: ({ sessionId, previewUpdates, selectedIds, preserveUnpatchedSelection }: ImportConfirmReviewScope): ApiResponsePromise<ImportConfirmReviewPlan> => (
        axios.post<ApiDataResponse<ImportConfirmReviewPlan>>('bills/import/v2/confirm-plan', {
            session_id: sessionId,
            preview_updates: previewUpdates || [],
            preserve_unpatched_selection: !!preserveUnpatchedSelection,
            ...(selectedIds ? { selected_ids: selectedIds } : {})
        }, { timeout: DEFAULT_IMPORT_API_TIMEOUT } as ApiRequestConfig)
            .then(response => buildApiResponse(response, response.data?.data))
    ),
    // A previously reviewed command includes proof. Omitting it is only used to replay old terminal receipts.
    confirmImportPreview: ({
        sessionId,
        previewUpdates,
        preserveUnpatchedSelection,
        selectedIds,
        expectedSessionVersion,
        confirmPlanToken,
        historyRewriteAcknowledgement
    }: ImportPreviewConfirmCommand): ApiResponsePromise<ImportConfirmResult> => {
        const payload: ImportPreviewConfirmPayload = {
            session_id: sessionId,
            preserve_unpatched_selection: !!preserveUnpatchedSelection,
            preview_updates: previewUpdates || [],
            expected_session_version: expectedSessionVersion
        };
        if (selectedIds) {
            payload.selected_ids = selectedIds;
        }
        if (confirmPlanToken) {
            payload.confirm_plan_token = confirmPlanToken;
        }
        if (historyRewriteAcknowledgement) {
            payload['history_rewrite_acknowledgement'] = historyRewriteAcknowledgement;
        }

        return axios.post<ApiDataResponse<ImportConfirmResult>>('bills/import/v2/confirm', payload, {
            timeout: DEFAULT_IMPORT_API_TIMEOUT
        } as ApiRequestConfig).then(response => buildApiResponse(response, response.data?.data));
    }
};

export default importSessionServices;
