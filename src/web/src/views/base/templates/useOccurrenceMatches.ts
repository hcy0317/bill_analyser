import { ref, getCurrentScope, onScopeDispose } from 'vue';
import services from '@/lib/services.ts';
import { generateRandomUUID } from '@/lib/misc.ts';
import type { ActualBillCandidate, OccurrenceMatch, OccurrenceMatchReport, LinkOccurrenceBill } from '@/models/schedule_occurrence.ts';

export function useOccurrenceMatches(onChanged: () => void = () => undefined) {
    const targetId = ref<number | null>(null);
    const report = ref<OccurrenceMatchReport | null>(null);
    const bills = ref<ActualBillCandidate[]>([]);
    const billsHaveMore = ref(false);
    const busy = ref(false);
    const error = ref('');
    const selectedBill = ref<ActualBillCandidate | null>(null);
    const amountText = ref('');
    const effect = ref<'payment' | 'refund'>('payment');
    const billIdText = ref('');
    const pendingUnlink = ref<OccurrenceMatch | null>(null);
    let generation = 0;
    let disposed = false;
    let billOffset = 0;
    let matchOffset = 0;
    let retry: { signature: string; key: string } | null = null;
    const current = (token: number) => !disposed && token === generation;
    if (getCurrentScope()) onScopeDispose(() => { disposed = true; generation++; });

    async function readReport(id: number, token: number, append = false): Promise<void> {
        const response = await services.getOccurrenceMatches(id, append ? matchOffset : 0);
        const value = response.data.result;
        if (!response.data.success || value?.occurrenceId !== id || !Number.isSafeInteger(value.version)) throw new Error('Invalid match report');
        if (!current(token)) return;
        if (append && report.value?.version !== value.version) { await readReport(id, token); return; }
        const pageSize = value.matches.length;
        report.value = append && report.value ? { ...value, matches: [...new Map([...report.value.matches, ...value.matches].map(item => [item.id, item])).values()] } : value;
        matchOffset = (append ? matchOffset : 0) + pageSize;
    }
    function lookupId(): number | undefined {
        const text = billIdText.value.trim();
        if (!text) return undefined;
        const id = Number(text);
        if (!/^\d+$/.test(text) || !Number.isSafeInteger(id) || id <= 0) throw new Error('Invalid bill ID');
        return id;
    }
    async function readBills(id: number, token: number, append = false): Promise<void> {
        const response = await services.getOccurrenceBills(id, lookupId(), append ? billOffset : 0);
        if (!response.data.success || !Array.isArray(response.data.result?.items)) throw new Error('Invalid actual bill page');
        if (!current(token)) return;
        const page = response.data.result;
        bills.value = [...new Map((append ? [...bills.value, ...page.items] : page.items).map(item => [item.id, item])).values()];
        billOffset = (append ? billOffset : 0) + page.items.length;
        billsHaveMore.value = page.hasMore;
        if (selectedBill.value) selectedBill.value = bills.value.find(bill => bill.id === selectedBill.value?.id) ?? null;
    }
    async function run(action: (id: number, token: number) => Promise<void>): Promise<void> {
        if (disposed || busy.value || targetId.value === null) return;
        const token = generation, id = targetId.value;
        busy.value = true; error.value = '';
        try { await action(id, token); }
        catch { if (current(token)) error.value = 'Unable to load or update occurrence matches. Refresh and review before retrying.'; }
        finally { if (current(token)) busy.value = false; }
    }
    async function refresh(): Promise<void> {
        await run(async (id, token) => { await readReport(id, token); if (current(token)) await readBills(id, token); });
    }
    function close(): void {
        generation++; targetId.value = null; report.value = null; bills.value = []; selectedBill.value = null; pendingUnlink.value = null; retry = null; busy.value = false;
    }
    async function open(id: number): Promise<void> {
        if (disposed) return;
        close(); error.value = ''; amountText.value = ''; billIdText.value = ''; effect.value = 'payment';
        if (!Number.isSafeInteger(id) || id <= 0) { error.value = 'Invalid actual bill ID'; return; }
        targetId.value = id; await refresh();
    }
    async function loadMoreMatches(): Promise<void> { await run((id, token) => readReport(id, token, true)); }
    async function loadMoreBills(): Promise<void> { await run((id, token) => readBills(id, token, true)); }
    async function lookupBill(): Promise<void> {
        if (busy.value) return;
        selectedBill.value = null;
        await run((id, token) => readBills(id, token));
    }
    function selectBill(bill: ActualBillCandidate, format: (value: number) => string): void {
        if (busy.value || disposed) return;
        selectedBill.value = bill;
        const remaining = report.value?.amounts.remainingAmountCents;
        const available = bill.availableAmountCents ?? 0;
        amountText.value = format(effect.value === 'payment' && typeof remaining === 'number' && remaining > 0 ? Math.min(remaining, available) : available);
    }
    async function link(parse: (value: string) => number): Promise<void> {
        if (busy.value || disposed || !report.value || !selectedBill.value || targetId.value === null) return;
        const bill = selectedBill.value, amountCents = parse(amountText.value);
        if (!Number.isSafeInteger(amountCents) || amountCents <= 0 || amountCents > (bill.availableAmountCents ?? 0)
            || !(effect.value === 'payment' ? bill.paymentEligible : bill.refundEligible)) {
            error.value = 'Select an eligible bill and enter a valid allocation amount'; return;
        }
        const fields = { expectedVersion: report.value.version, billId: bill.id, expectedBillVersion: bill.version, amountCents, effect: effect.value };
        const signature = JSON.stringify([targetId.value, fields]);
        if (retry?.signature !== signature) retry = { signature, key: generateRandomUUID() };
        const command: LinkOccurrenceBill = { operationKey: retry.key, ...fields };
        await run(async (id, token) => {
            try {
                const response = await services.linkOccurrenceBill(id, command);
                if (!response.data.success || response.data.result?.occurrenceId !== id) throw new Error('Invalid allocation result');
                if (!current(token)) return;
                report.value = response.data.result; matchOffset = report.value.matches.length;
                selectedBill.value = null; retry = null; amountText.value = '';
                await readBills(id, token);
            } finally { await onChanged(); }
        });
    }
    function askUnlink(match: OccurrenceMatch): void { if (!busy.value && match.active) pendingUnlink.value = match; }
    async function unlink(): Promise<void> {
        if (!pendingUnlink.value || !report.value) return;
        const matchId = pendingUnlink.value.id, version = report.value.version;
        await run(async (id, token) => {
            try {
                const response = await services.unlinkOccurrenceBill(id, matchId, version);
                if (!response.data.success || response.data.result?.occurrenceId !== id) throw new Error('Invalid unlink result');
                if (!current(token)) return;
                report.value = response.data.result; matchOffset = report.value.matches.length; pendingUnlink.value = null;
                await readBills(id, token);
            } finally { await onChanged(); }
        });
    }
    return { targetId, report, bills, billsHaveMore, busy, error, selectedBill, amountText, effect, billIdText, pendingUnlink,
        open, close, refresh, loadMoreMatches, loadMoreBills, lookupBill, selectBill, link, askUnlink, unlink };
}
