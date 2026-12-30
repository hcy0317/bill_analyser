import axios from 'axios';
import { normalizeTransferPathContext, type TransferPathContext, type TransferPathCommand } from '@/models/transfer_paths.ts';
import { buildApiResponse, type ApiDataResponse, type ApiResponsePromise } from './http.ts';

interface PathResult { group: Record<string, unknown>; replayed: boolean }
export default {
    getTransferPathContext({ billId }: { billId: number }): ApiResponsePromise<TransferPathContext> {
        return axios.get<ApiDataResponse<unknown>>(`matching/bills/${encodeURIComponent(String(billId))}/transfer-paths`)
            .then(response => buildApiResponse(response, normalizeTransferPathContext(response.data.data)));
    },
    acceptTransferPath(command: TransferPathCommand): ApiResponsePromise<PathResult> {
        return axios.post<ApiDataResponse<PathResult>>('matching/transfer-paths', command).then(response => buildApiResponse(response, response.data.data));
    },
    revokeTransferPath({ groupId, expectedGroupVersion }: { groupId: number; expectedGroupVersion: number }): ApiResponsePromise<PathResult> {
        return axios.delete<ApiDataResponse<PathResult>>(`matching/transfer-paths/${encodeURIComponent(String(groupId))}`, { data: { expectedGroupVersion } }).then(response => buildApiResponse(response, response.data.data));
    }
};
