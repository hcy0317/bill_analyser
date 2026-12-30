export interface InvestmentScope {
    id: number;
    name: string;
    accountIds: number[];
    currency: string;
    startTime: number;
    version: number;
    closedAt: number | null;
}

export interface InvestmentScopeDraft {
    name: string;
    accountIds: number[];
    currency: string;
    startTime: number;
}

export interface InvestmentSnapshot {
    asOfTime: number;
    currency: string;
    totalAssetsMinorUnits: number;
    version: number;
}

export interface InvestmentSnapshotDraft {
    asOfTime: number;
    totalAssetsMinorUnits: number;
    expectedVersion: number | null;
}

export interface InvestmentFee {
    billId: number;
    alreadyIncluded: boolean;
    amountMinorUnits: number | null;
    currency: string | null;
    available: boolean;
    inPeriod: boolean;
}

export interface NativeInvestmentFlow {
    currency: string;
    contributionsMinorUnits: number;
    withdrawalsMinorUnits: number;
    internalTransfersMinorUnits: number;
    investmentIncomeMinorUnits: number;
    investmentExpensesMinorUnits: number;
    deductedFeesMinorUnits: number;
}

export interface InvestmentReport {
    scope: InvestmentScope;
    startTime: number;
    endTime: number;
    billCount: number;
    movementCount: number;
    movements: {
        billId: number;
        occurredAt: number;
        sourceAccountId: number | null;
        destinationAccountId: number | null;
        amountMinorUnits: number;
        destinationAmountMinorUnits: number | null;
        sourceCurrency: string | null;
        destinationCurrency: string | null;
    }[];
    basisToken: string;
    snapshots: InvestmentSnapshot[];
    fees: InvestmentFee[];
    closureHistory: { endTime: number; reopenedAt: number }[];
    missingEvidence: string[];
    profitBasis: 'period' | 'closed' | 'stale_closure';
    summary: {
        currency: string;
        cashFlowsComplete: boolean;
        issues: { billId: number; reason: string }[];
        contributionsMinorUnits: number;
        withdrawalsMinorUnits: number;
        internalTransfersMinorUnits: number;
        investmentIncomeMinorUnits: number;
        investmentExpensesMinorUnits: number;
        deductedFeesMinorUnits: number;
        netCashFlowMinorUnits: number;
        profitMinorUnits: number | null;
        nativeCurrencyFlows: NativeInvestmentFlow[];
    };
}

export interface InvestmentCloseRequest {
    expectedVersion: number;
    endTime: number;
    basisToken: string;
    confirmCompleteCashFlows: boolean;
    confirmZeroOpeningAssets: boolean;
    confirmNoRemainingAssets: boolean;
}

export interface InvestmentFeeCandidate {
    id: string;
    time: number;
    comment: string;
    amountCents: number;
    sourceAccountId: string;
}
