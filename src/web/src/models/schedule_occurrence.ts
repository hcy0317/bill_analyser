export interface ScheduleOccurrence {
    id: number;
    templateId: number | null;
    planIdentity: number;
    occurrenceDate: string;
    expectedDate: string;
    amountCents: number;
    status: 'pending' | 'to_match' | 'skipped';
    comment: string;
    version: number;
    matchedAmountCents?: number | null;
    remainingAmountCents?: number | null;
    overpaymentCents?: number | null;
    templateSnapshot: { name: string; sourceCurrency?: string | null; utcOffset?: number };
}

export interface OccurrenceChange {
    expectedVersion: number;
    status?: ScheduleOccurrence['status'];
    amountCents?: number;
    expectedDate?: string;
    comment?: string;
}

export interface OccurrenceDiscovery {
    created: number;
    invalidPlanIds: number[];
    nextTemplateId: number | null;
    hasDateBacklog: boolean;
}

export interface OccurrenceAmounts {
    matchedAmountCents: number | null;
    remainingAmountCents: number | null;
    overpaymentCents: number | null;
}
export interface OccurrenceMatch {
    id: number;
    billId: number | null;
    billIdentity: number;
    amountCents: number;
    effect: 'payment' | 'refund';
    active: boolean;
    evidenceState: 'valid' | 'stale' | 'deleted' | 'revoked';
    billSnapshot: { description?: string | null; date?: string; currency?: string | null; amountCents?: number };
}
export interface OccurrenceMatchReport {
    occurrenceId: number;
    version: number;
    amounts: OccurrenceAmounts;
    matches: OccurrenceMatch[];
    hasMoreMatches: boolean;
}
export interface ActualBillCandidate {
    id: number;
    version: number;
    date: string;
    description: string | null;
    currency: string | null;
    amountCents: number | null;
    availableAmountCents: number | null;
    paymentEligible: boolean;
    refundEligible: boolean;
    alreadyLinked: boolean;
}
export interface ActualBillCandidates { items: ActualBillCandidate[]; hasMore: boolean }
export interface LinkOccurrenceBill {
    operationKey: string;
    expectedVersion: number;
    billId: number;
    expectedBillVersion: number;
    amountCents: number;
    effect: 'payment' | 'refund';
}

export function occurrenceStatusLabel(item: ScheduleOccurrence): string {
    if (item.status === 'skipped') return 'Skipped';
    if (item.remainingAmountCents === null) return 'Occurrence Requires Review';
    if (item.status === 'to_match' && item.remainingAmountCents === 0) return 'Fully Matched';
    return item.status === 'to_match' ? 'To Match' : 'Pending';
}
