import axios from 'axios';
import type { ApiResponse } from '@/core/api';
import type { AuthResponse } from '@/models/auth_response';

export interface DesktopProof { requestId: string; verifier: string }
export default {
    request: (requestId: string) => axios.get<ApiResponse<{clientName:string}>>('auth/desktop/request', {params:{requestId}}),
    approve: (requestId: string, userCode: string, approve: boolean) => axios.post<ApiResponse<boolean>>('auth/desktop/approve', {requestId,userCode,approve}),
    exchange: (proof: DesktopProof) => axios.post<ApiResponse<AuthResponse>>('auth/desktop/exchange',proof)
};
