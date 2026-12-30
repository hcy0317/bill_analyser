import axios from 'axios';
import { normalizeTransferAllocationContext, type TransferAllocationCommand, type TransferAllocationContext } from '@/models/transfer_allocations.ts';
import { buildApiResponse, type ApiDataResponse, type ApiResponsePromise } from './http.ts';

interface AllocationResult { group: Record<string, unknown>; replayed: boolean }

export default {
    getTransferAllocationContext({ billId }: { billId: number }): ApiResponsePromise<TransferAllocationContext> {
        return axios.get<ApiDataResponse<unknown>>(`matching/bills/${encodeURIComponent(String(billId))}/transfer-allocations`)
            .then(response => buildApiResponse(response, normalizeTransferAllocationContext(response.data.data)));
    },
    acceptTransferAllocation(command: TransferAllocationCommand): ApiResponsePromise<AllocationResult> {
        return axios.post<ApiDataResponse<AllocationResult>>('matching/transfer-allocations', command)
            .then(response => buildApiResponse(response, response.data.data));
    },
    revokeTransferAllocation({ groupId, expectedGroupVersion }: { groupId: number; expectedGroupVersion: number }): ApiResponsePromise<AllocationResult> {
        return axios.delete<ApiDataResponse<AllocationResult>>(`matching/transfer-allocations/${encodeURIComponent(String(groupId))}`, { data: { expectedGroupVersion } })
            .then(response => buildApiResponse(response, response.data.data));
    }
};
