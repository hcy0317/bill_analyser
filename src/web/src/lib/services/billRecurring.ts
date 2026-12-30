import axios, { type AxiosResponse } from 'axios';

import { getApiErrorMessage } from '@/lib/api_error.ts';

export interface RecurringCandidateItem {
    id: string | number;
    name: string;
    matchScore?: number;
    matchedOccurrenceDate?: string;
    matchReasons?: string[];
}

interface BillRecurringCandidatesResult {
    billId?: string | number;
    candidates?: RecurringCandidateItem[];
    linkedRecurringId?: string | number | null;
    linkedRecurringName?: string | null;
}

interface BillRecurringResponse<T> {
    success: boolean;
    error?: string;
    result?: T;
}

async function readRecurringResult<T>(
    request: Promise<AxiosResponse<BillRecurringResponse<T>>>,
    failurePrefix: string
): Promise<T | undefined> {
    const { data } = await request.catch((error: unknown) => {
        if (!axios.isAxiosError(error) || !error.response) {
            throw error;
        }
        const { status, data } = error.response;
        // The write interceptor already supplies recovery guidance for an uncertain outcome.
        if (error.config && 'billOperation' in error.config && (data?.outcome === 'pending' || (status >= 500 && data?.outcome !== 'not-started'))) {
            throw error;
        }
        const reason = getApiErrorMessage({ response: error.response });
        throw new Error(`${failurePrefix}: ${status} ${reason && !reason.startsWith('<') ? reason : 'Unknown error'}`);
    });
    if (!data?.success) {
        throw new Error(data?.error || 'Unknown error');
    }
    return data.result;
}

export function getBillRecurringCandidates(billId: string, options?: { signal?: AbortSignal }): Promise<BillRecurringCandidatesResult | undefined> {
    return readRecurringResult<BillRecurringCandidatesResult>(
        axios.get(`bills/${billId}/recurring-candidates`, {
            params: { toleranceDays: 3 },
            ...(options?.signal && { signal: options.signal })
        }),
        'Load recurring candidates failed'
    );
}

export async function bindBillRecurringMatch(billId: string, recurringId: string): Promise<void> {
    await readRecurringResult(axios.put(`bills/${billId}/recurring-match`, { recurringId }), 'Bind recurring match failed');
}

export async function clearBillRecurringMatch(billId: string): Promise<void> {
    // The handler needs no fields, but a JSON object opts DELETE into guarded write receipts.
    await readRecurringResult(axios.delete(`bills/${billId}/recurring-match`, { data: {} }), 'Clear recurring match failed');
}
