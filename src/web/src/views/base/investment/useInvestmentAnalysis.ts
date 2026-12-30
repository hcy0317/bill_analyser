import { computed, ref, watch } from 'vue';
import services from '@/lib/services.ts';
import { getApiErrorMessageOrDefault } from '@/lib/api_error.ts';
import type { InvestmentApi } from '@/lib/services/investment.ts';
import type { InvestmentReport, InvestmentScope, InvestmentScopeDraft, InvestmentSnapshot, InvestmentSnapshotDraft, InvestmentFeeCandidate } from '@/models/investment.ts';
import { assertSafeInvestmentNumbers } from './inputs.ts';

export function useInvestmentAnalysis(api: InvestmentApi = services) {
    const scopes = ref<InvestmentScope[]>([]);
    const selectedId = ref<number | null>(null);
    const report = ref<InvestmentReport | null>(null);
    const startTime = ref(0);
    const endTime = ref(Math.floor(Date.now() / 1000));
    const error = ref<string | null>(null);
    const listing = ref(false);
    const reading = ref(false);
    const saving = ref(false);
    const searchingFees = ref(false);
    const feeCandidates = ref<InvestmentFeeCandidate[]>([]);
    const loading = computed(() => listing.value || reading.value);
    const selectedScope = computed(() => scopes.value.find(scope => scope.id === selectedId.value));
    const isRangeDirty = computed(() =>
        report.value !== null && (startTime.value !== report.value.startTime || endTime.value !== report.value.endTime)
    );
    let listVersion = 0;
    let readVersion = 0;
    let feeVersion = 0;
    let boundScope: number | null = null;

    watch(selectedId, () => {
        ++readVersion;
        reading.value = false;
        report.value = null;
    }, { flush: 'sync' });

    watch([startTime, endTime], () => {
        ++readVersion;
        reading.value = false;
    }, { flush: 'sync' });

    async function loadReport(): Promise<boolean> {
        const version = ++readVersion;
        const id = selectedId.value;
        if (id === null) { report.value = null; reading.value = false; return false; }
        reading.value = true;
        error.value = null;
        try {
            if (!Number.isSafeInteger(startTime.value) || !Number.isSafeInteger(endTime.value) || endTime.value <= startTime.value) {
                throw new Error('Invalid investment interval');
            }
            const response = await api.getInvestmentReport(id, startTime.value, endTime.value);
            if (version !== readVersion || selectedId.value !== id) { return false; }
            if (!response.data.success || !response.data.result) { throw new Error('Failed to load investment analysis'); }
            assertSafeInvestmentNumbers(response.data.result);
            report.value = response.data.result;
            const freshScope = response.data.result.scope;
            const scopeIndex = scopes.value.findIndex(scope => scope.id === freshScope.id);
            if (scopeIndex >= 0 && freshScope.version > scopes.value[scopeIndex]!.version) {
                scopes.value = scopes.value.map((scope, index) => index === scopeIndex ? freshScope : scope);
            }
            return true;
        } catch (cause) {
            if (version === readVersion) { error.value = getApiErrorMessageOrDefault(cause, 'Failed to load investment analysis'); }
            return false;
        } finally {
            if (version === readVersion) { reading.value = false; }
        }
    }

    async function selectScope(id: number | null): Promise<boolean> {
        if (saving.value) { return false; }
        selectedId.value = id;
        boundScope = id;
        const scope = selectedScope.value;
        if (scope) {
            startTime.value = scope.startTime;
            endTime.value = scope.closedAt ?? Math.floor(Date.now() / 1000);
        }
        return loadReport();
    }

    async function load(): Promise<boolean> {
        const version = ++listVersion;
        ++readVersion;
        reading.value = false;
        listing.value = true;
        error.value = null;
        try {
            const response = await api.listInvestmentScopes();
            if (version !== listVersion) { return false; }
            if (!response.data.success) { throw new Error('Failed to load investment analysis'); }
            assertSafeInvestmentNumbers(response.data.result);
            scopes.value = response.data.result;
            if (!selectedScope.value) { selectedId.value = scopes.value[0]?.id ?? null; }
            if (selectedId.value === null) { report.value = null; }
            if (boundScope !== selectedId.value) {
                boundScope = selectedId.value;
                const scope = selectedScope.value;
                if (scope) { startTime.value = scope.startTime; endTime.value = scope.closedAt ?? Math.floor(Date.now() / 1000); }
            }
            return loadReport();
        } catch (cause) {
            if (version === listVersion) {
                error.value = getApiErrorMessageOrDefault(cause, 'Failed to load investment analysis');
            }
            return false;
        } finally {
            if (version === listVersion) { listing.value = false; }
        }
    }

    async function mutate(
        action: () => Promise<{ data: { success: boolean } }>,
        refresh: 'scope' | 'report' = 'scope'
    ): Promise<boolean> {
        if (saving.value || loading.value) { return false; }
        saving.value = true;
        error.value = null;
        ++readVersion;
        try {
            const response = await action();
            if (!response.data.success) { throw new Error('Failed to save investment analysis'); }
            if (refresh === 'report') {
                await loadReport();
            } else {
                await load();
            }
            return true;
        } catch (cause) {
            error.value = getApiErrorMessageOrDefault(cause, 'Failed to save investment analysis');
            return false;
        } finally {
            saving.value = false;
        }
    }

    function createScope(draft: InvestmentScopeDraft): Promise<boolean> {
        return mutate(async () => {
            const response = await api.createInvestmentScope(draft);
            if (response.data.success) { selectedId.value = response.data.result.id; }
            return response;
        }, 'scope');
    }

    function saveSnapshot(draft: InvestmentSnapshotDraft): Promise<boolean> {
        const id = selectedId.value;
        if (id === null || !Number.isSafeInteger(draft.totalAssetsMinorUnits)) { return Promise.resolve(false); }
        return mutate(() => api.putInvestmentSnapshot(id, draft), 'report');
    }

    function deleteSnapshot(snapshot: InvestmentSnapshot): Promise<boolean> {
        const id = selectedId.value;
        return id === null ? Promise.resolve(false) : mutate(() => api.deleteInvestmentSnapshot(id, snapshot.asOfTime, snapshot.version), 'report');
    }

    function setFee(billId: number, alreadyIncluded: boolean): Promise<boolean> {
        const current = report.value;
        return !current || !Number.isSafeInteger(billId) || billId <= 0
            ? Promise.resolve(false)
            : mutate(() => api.setInvestmentFee(current.scope.id, billId, alreadyIncluded, current.scope.version), 'report');
    }

    function removeFee(billId: number): Promise<boolean> {
        const current = report.value;
        return !current ? Promise.resolve(false) : mutate(() => api.removeInvestmentFee(current.scope.id, billId, current.scope.version), 'report');
    }

    function closeScope(confirmation: { complete: boolean; zeroOpening: boolean; empty: boolean }): Promise<boolean> {
        const current = report.value;
        if (!current || isRangeDirty.value || !confirmation.complete || !confirmation.zeroOpening || !confirmation.empty || current.startTime !== current.scope.startTime) {
            error.value = 'Confirm the complete investment interval before closing';
            return Promise.resolve(false);
        }
        return mutate(() => api.closeInvestmentScope(current.scope.id, {
            expectedVersion: current.scope.version, endTime: current.endTime, basisToken: current.basisToken,
            confirmCompleteCashFlows: confirmation.complete, confirmZeroOpeningAssets: confirmation.zeroOpening,
            confirmNoRemainingAssets: confirmation.empty
        }), 'scope');
    }

    function reopenScope(): Promise<boolean> {
        const scope = selectedScope.value;
        return !scope ? Promise.resolve(false) : mutate(() => api.reopenInvestmentScope(scope.id, scope.version), 'scope');
    }

    function deleteScope(): Promise<boolean> {
        const scope = selectedScope.value;
        return !scope ? Promise.resolve(false) : mutate(() => api.deleteInvestmentScope(scope.id, scope.version), 'scope');
    }

    async function searchFees(keyword: string): Promise<boolean> {
        const version = ++feeVersion;
        searchingFees.value = true;
        feeCandidates.value = [];
        try {
            const response = await api.findInvestmentFeeBills(keyword.trim());
            if (version !== feeVersion) { return false; }
            if (!response.data.success) { throw new Error('Failed to load investment fees'); }
            assertSafeInvestmentNumbers(response.data.result);
            feeCandidates.value = response.data.result.items;
            return true;
        } catch (cause) {
            if (version === feeVersion) { error.value = getApiErrorMessageOrDefault(cause, 'Failed to load investment fees'); }
            return false;
        } finally {
            if (version === feeVersion) { searchingFees.value = false; }
        }
    }

    return {
        scopes, selectedId, selectedScope, report, startTime, endTime, isRangeDirty, error, loading,
        saving, searchingFees, feeCandidates, load, loadReport, selectScope, createScope, saveSnapshot,
        deleteSnapshot, setFee, removeFee, closeScope, reopenScope, deleteScope, searchFees
    };
}
