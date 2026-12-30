import axios from 'axios';
import type { ApiResponse } from '@/core/api.ts';
import type { InvestmentScope, InvestmentScopeDraft, InvestmentReport, InvestmentSnapshot, InvestmentSnapshotDraft, InvestmentCloseRequest, InvestmentFeeCandidate } from '@/models/investment.ts';

const root = 'statistics/investment-scopes';
const investmentServices = {
    listInvestmentScopes: () => axios.get<ApiResponse<InvestmentScope[]>>(root),
    createInvestmentScope: (draft: InvestmentScopeDraft) => axios.post<ApiResponse<InvestmentScope>>(root, draft),
    getInvestmentReport: (id: number, startTime: number, endTime: number) =>
        axios.get<ApiResponse<InvestmentReport>>(`${root}/${id}/report`, { params: { startTime, endTime } }),
    putInvestmentSnapshot: (id: number, draft: InvestmentSnapshotDraft) =>
        axios.put<ApiResponse<InvestmentSnapshot>>(`${root}/${id}/snapshots`, draft),
    deleteInvestmentSnapshot: (id: number, time: number, expectedVersion: number) =>
        axios.delete<ApiResponse<null>>(`${root}/${id}/snapshots/${time}`, { params: { expectedVersion } }),
    setInvestmentFee: (id: number, billId: number, alreadyIncluded: boolean, expectedVersion: number) =>
        axios.put<ApiResponse<null>>(`${root}/${id}/fees/${billId}`, { alreadyIncluded, expectedVersion }),
    removeInvestmentFee: (id: number, billId: number, expectedVersion: number) =>
        axios.delete<ApiResponse<null>>(`${root}/${id}/fees/${billId}`, { params: { expectedVersion } }),
    closeInvestmentScope: (id: number, draft: InvestmentCloseRequest) =>
        axios.post<ApiResponse<InvestmentScope>>(`${root}/${id}/close`, draft),
    reopenInvestmentScope: (id: number, expectedVersion: number) =>
        axios.post<ApiResponse<InvestmentScope>>(`${root}/${id}/reopen`, { expectedVersion }),
    deleteInvestmentScope: (id: number, expectedVersion: number) =>
        axios.delete<ApiResponse<null>>(`${root}/${id}`, { params: { expectedVersion } }),
    findInvestmentFeeBills: (keyword: string) =>
        axios.get<ApiResponse<{ items: InvestmentFeeCandidate[] }>>('bills', { params: { type: 'expense', keyword, page: 1, pageSize: 20 } })
};

export type InvestmentApi = typeof investmentServices;
export default investmentServices;
