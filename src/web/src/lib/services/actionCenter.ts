import axios from 'axios';

import type {
    RecurringAcceptResponse,
    RecurringDetectResponse,
    RecurringSuggestionsResponse
} from '@/models/recurring_suggestion.ts';
import {
    normalizeDetectResponse,
    normalizeSuggestionsResponse
} from '@/models/recurring_suggestion.ts';
import {
    normalizeActionCenterAnomalyResponse,
    type ActionCenterAnomalyResponse
} from '@/views/base/action-center/actionCenterModel.ts';
import type { AnomalyListRequest, PagedStatusRequest } from './contracts.ts';
import type { ApiResponse } from '@/core/api.ts';
import type { WriteOperationStatusResult } from '@/lib/writeRecovery.ts';
import {
    buildApiResponse,
    type ApiDataResponse,
    type ApiResponsePromise
} from './http.ts';

const actionCenterServices = {
    getRecurringSuggestions: (
        { status, limit, offset }: PagedStatusRequest = {}
    ): ApiResponsePromise<RecurringSuggestionsResponse> => {
        return axios.get<ApiDataResponse<RecurringSuggestionsResponse>>('recurring/suggestions', {
            params: { status, limit, offset }
        }).then(response => buildApiResponse(response, normalizeSuggestionsResponse(response.data?.data)));
    },

    detectRecurringPatterns: (): ApiResponsePromise<RecurringDetectResponse> => {
        return axios.post<ApiDataResponse<RecurringDetectResponse>>('recurring/suggestions/detect')
            .then(response => buildApiResponse(response, normalizeDetectResponse(response.data?.data)));
    },

    acceptRecurringSuggestion: (
        { suggestionId }: { suggestionId: number }
    ): ApiResponsePromise<RecurringAcceptResponse> => {
        return axios.post<ApiDataResponse<RecurringAcceptResponse>>(`recurring/suggestions/${suggestionId}/accept`)
            .then(response => buildApiResponse(response, response.data?.data));
    },

    rejectRecurringSuggestion: (
        { suggestionId }: { suggestionId: number }
    ): ApiResponsePromise<unknown> => {
        return axios.post(`recurring/suggestions/${suggestionId}/reject`)
            .then(response => buildApiResponse(response, response.data?.data));
    },

    getAnomalies: (
        { months }: AnomalyListRequest = {}
    ): ApiResponsePromise<ActionCenterAnomalyResponse> => {
        return axios.get<ApiDataResponse<unknown>>('insights/anomalies', { params: { months } })
            .then(response => buildApiResponse(
                response,
                normalizeActionCenterAnomalyResponse(response.data?.data)
            ));
    },

    getPendingWriteOperations: (): ApiResponsePromise<string[]> => {
        return axios.get<ApiResponse<string[]>>('system/write-operations');
    },

    getWriteOperationStatus: (operationKey: string): ApiResponsePromise<WriteOperationStatusResult> => {
        return axios.get<ApiResponse<WriteOperationStatusResult>>(`system/write-operations/${encodeURIComponent(operationKey)}`);
    },

    reviewWriteOperation: (operationKey: string): ApiResponsePromise<boolean> => {
        return axios.post<ApiResponse<boolean>>(`system/write-operations/${encodeURIComponent(operationKey)}/review`, {});
    }
};

export default actionCenterServices;
