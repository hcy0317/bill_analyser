import type { WriteRecoveryItem, WriteRecoveryItemState } from '@/lib/writeRecovery.ts';

export type ActionCenterAnomalyType = 'large_transaction' | 'duplicate_charge' | 'category_spike';
export type ActionCenterSeverity = 'error' | 'warning' | 'info';
export type ActionCenterPlatform = 'desktop' | 'mobile';

export interface ActionCenterAnomaly {
    key: string;
    type: ActionCenterAnomalyType;
    severity: ActionCenterSeverity;
    billIds: number[];
    amountCents: number;
    occurredOn: string;
    category: string;
    counterparty: string;
    description: string;
    message: string;
}

export interface ActionCenterAnomalyResponse {
    items: ActionCenterAnomaly[];
    totalCount: number;
    analyzedBills: number;
    analyzedMonths: number;
    startDate: string;
    endDate: string;
}

export interface DesktopActionTarget {
    path: string;
    query?: Record<string, string>;
}

export interface ActionCenterSummary {
    total: number;
    anomalyCount: number;
    recurringCount: number;
    importCount: number;
    writeRecoveryCount: number;
    hasWork: boolean;
}

export interface ImportAction {
    key: string;
    sessionId: string;
    version: number;
    previewCount: number;
    createdAt: string;
}

export function normalizeRecoverableImportActions(payload: unknown): ImportAction[] {
    const actions = new Map<string, ImportAction>();
    for (const value of Array.isArray(payload) ? payload : []) {
        const record = toRecord(value);
        const sessionId = toString(record['session_id']);
        const previewCount = toNonNegativeInteger(record['preview_count']);
        const version = toNonNegativeInteger(record['session_version']);
        if (!sessionId || record['status'] !== 'preview' || !previewCount || !version) continue;
        const key = `import:${sessionId}`;
        if ((actions.get(key)?.version ?? 0) > version) continue;
        actions.set(key, { key, sessionId, version, previewCount, createdAt: toString(record['created_at']) });
    }
    return [...actions.values()];
}

function toRecord(value: unknown): Record<string, unknown> {
    return value && typeof value === 'object' && !Array.isArray(value)
        ? value as Record<string, unknown>
        : {};
}

function toString(value: unknown): string {
    return typeof value === 'string' ? value.trim() : '';
}

function toNonNegativeInteger(value: unknown): number {
    const parsed = typeof value === 'number'
        ? value
        : typeof value === 'string' && /^\d+$/u.test(value.trim())
            ? Number(value)
            : 0;
    return Number.isSafeInteger(parsed) && parsed >= 0 ? parsed : 0;
}

function toPositiveId(value: unknown): number | null {
    const parsed = toNonNegativeInteger(value);
    return parsed > 0 ? parsed : null;
}

function anomalyType(value: unknown): ActionCenterAnomalyType | null {
    return value === 'large_transaction' || value === 'duplicate_charge' || value === 'category_spike'
        ? value
        : null;
}

function severity(value: unknown): ActionCenterSeverity {
    return value === 'error' || value === 'warning' || value === 'info' ? value : 'info';
}

function billIds(record: Record<string, unknown>): number[] {
    const candidates = Array.isArray(record['billIds'])
        ? record['billIds']
        : [record['billId']];
    return Array.from(new Set(candidates.map(toPositiveId).filter((id): id is number => id !== null))).sort((a, b) => a - b);
}

function occurredOn(record: Record<string, unknown>, type: ActionCenterAnomalyType): string {
    if (type === 'category_spike') return toString(record['month']);
    const dates = Array.isArray(record['dates'])
        ? record['dates'].map(toString).filter(Boolean).sort()
        : [];
    return dates.at(-1) || toString(record['date']);
}

function amountCents(record: Record<string, unknown>, type: ActionCenterAnomalyType): number {
    return toNonNegativeInteger(type === 'category_spike'
        ? record['currentAmountCents']
        : record['amountCents']);
}

function anomalyKey(
    type: ActionCenterAnomalyType,
    record: Record<string, unknown>,
    ids: number[],
    date: string
): string {
    if (type === 'category_spike') {
        return `${type}:${date}:${toString(record['category'])}`;
    }
    return `${type}:${ids.join(':') || date || 'unknown'}`;
}

function normalizeAnomaly(value: unknown): ActionCenterAnomaly | null {
    const record = toRecord(value);
    const type = anomalyType(record['type']);
    if (!type) return null;

    const ids = billIds(record);
    const date = occurredOn(record, type);
    return {
        key: anomalyKey(type, record, ids, date),
        type,
        severity: severity(record['severity']),
        billIds: ids,
        amountCents: amountCents(record, type),
        occurredOn: date,
        category: toString(record['category']),
        counterparty: toString(record['counterparty']),
        description: toString(record['description']),
        message: toString(record['message'])
    };
}

export function normalizeActionCenterAnomalyResponse(payload: unknown): ActionCenterAnomalyResponse {
    const record = toRecord(payload);
    const rawItems = Array.isArray(record['anomalies']) ? record['anomalies'] : [];
    const items = [...new Map(rawItems.map(normalizeAnomaly)
        .filter((item): item is ActionCenterAnomaly => item !== null)
        .map(item => [item.key, item])).values()];
    return {
        items,
        totalCount: toNonNegativeInteger(record['totalCount']) || items.length,
        analyzedBills: toNonNegativeInteger(record['analyzedBills']),
        analyzedMonths: toNonNegativeInteger(record['analyzedMonths']),
        startDate: toString(record['startDate']),
        endDate: toString(record['endDate'])
    };
}

function transactionKeyword(anomaly: ActionCenterAnomaly): string {
    return anomaly.counterparty || anomaly.description || anomaly.category;
}

export function buildAnomalyActionTarget(
    anomaly: ActionCenterAnomaly,
    platform: ActionCenterPlatform
): DesktopActionTarget | string {
    const statisticsPath = platform === 'mobile' ? '/statistic/transaction' : '/statistics/transaction';
    if (anomaly.type === 'category_spike') {
        return platform === 'mobile' ? statisticsPath : { path: statisticsPath };
    }

    const keyword = transactionKeyword(anomaly);
    if (platform === 'desktop') {
        return keyword
            ? { path: '/transaction/list', query: { keyword } }
            : { path: '/transaction/list' };
    }
    return keyword
        ? `/transaction/list?keyword=${encodeURIComponent(keyword)}`
        : '/transaction/list';
}

export function summarizeActionCenter(counts: {
    anomalyCount: number;
    recurringCount: number;
    importCount?: number;
    writeRecoveryCount?: number;
}): ActionCenterSummary {
    const anomalyCount = toNonNegativeInteger(counts.anomalyCount);
    const recurringCount = toNonNegativeInteger(counts.recurringCount);
    const importCount = toNonNegativeInteger(counts.importCount);
    const writeRecoveryCount = toNonNegativeInteger(counts.writeRecoveryCount);
    const total = anomalyCount + recurringCount + importCount + writeRecoveryCount;
    return { total, anomalyCount, recurringCount, importCount, writeRecoveryCount, hasWork: total > 0 };
}

export function writeRecoveryStateLabel(
    item: Pick<WriteRecoveryItem, 'state' | 'statusCode'>
): { key: string; params?: Record<string, string | number> } {
    if (item.state === 'completed') {
        return { key: 'Write receipt completed', params: { status: item.statusCode ?? 200 } };
    }
    if (item.state === 'completed_error') {
        return { key: 'Write receipt server error', params: { status: item.statusCode ?? 500 } };
    }
    if (item.state === 'pending') {
        return { key: 'Write receipt pending' };
    }
    return { key: 'Write receipt unverified' };
}

export function writeRecoveryStateHint(state: WriteRecoveryItemState): string {
    if (state === 'completed') {
        return 'Server completed this write. Check your records and confirm to resume writing without duplicates.';
    }
    if (state === 'completed_error') {
        return 'Server returned an error for this write. Check your records before confirming to unlock writing.';
    }
    if (state === 'pending') {
        return 'Write outcome is still unconfirmed on the server. Check your records before confirming to unlock writing.';
    }
    return 'Unable to verify this write receipt with the server right now. Retry when the server is reachable.';
}

export function writeRecoveryStateColor(state: WriteRecoveryItemState): ActionCenterSeverity | 'success' {
    if (state === 'completed') return 'success';
    if (state === 'pending') return 'warning';
    return 'error';
}

export const DISMISSED_ANOMALIES_STORAGE_PREFIX = 'ebk_dismissed_anomalies:';

export interface DismissedAnomalyUserIdentity {
    username?: string | null;
    id?: string | number | null;
}

export function resolveDismissedAnomaliesScope(
    user?: DismissedAnomalyUserIdentity | null
): string | null {
    const username = typeof user?.username === 'string' ? user.username.trim() : '';
    if (username) {
        return `user:${username}`;
    }
    const id = typeof user?.id === 'string'
        ? user.id.trim()
        : typeof user?.id === 'number' && Number.isSafeInteger(user.id) && user.id > 0
            ? String(user.id)
            : '';
    if (id) {
        return `id:${id}`;
    }
    return null;
}

export function getDismissedAnomaliesStorageKey(userScope: string | null | undefined): string | null {
    const scope = typeof userScope === 'string' ? userScope.trim() : '';
    return scope ? `${DISMISSED_ANOMALIES_STORAGE_PREFIX}${scope}` : null;
}

function normalizeDismissedAnomalyKeys(keys: Iterable<unknown>): string[] {
    return Array.from(new Set(
        Array.from(keys)
            .filter((item): item is string => typeof item === 'string')
            .map(item => item.trim())
            .filter(Boolean)
    ));
}

export function loadDismissedAnomalyKeys(
    userScope: string | null | undefined,
    storage?: Pick<Storage, 'getItem'> | null
): string[] {
    const storageKey = getDismissedAnomaliesStorageKey(userScope);
    if (!storageKey) return [];
    try {
        const target = storage ?? (typeof localStorage !== 'undefined' ? localStorage : null);
        if (!target || typeof target.getItem !== 'function') return [];
        const raw = target.getItem(storageKey);
        if (!raw) return [];
        const parsed: unknown = JSON.parse(raw);
        return Array.isArray(parsed) ? normalizeDismissedAnomalyKeys(parsed) : [];
    } catch {
        return [];
    }
}

export function saveDismissedAnomalyKeys(
    userScope: string | null | undefined,
    keys: Iterable<string>,
    storage?: Pick<Storage, 'setItem' | 'removeItem'> | null
): string[] {
    const normalized = normalizeDismissedAnomalyKeys(keys);
    const storageKey = getDismissedAnomaliesStorageKey(userScope);
    if (!storageKey) return normalized;
    try {
        const target = storage ?? (typeof localStorage !== 'undefined' ? localStorage : null);
        if (!target) return normalized;
        if (normalized.length === 0) {
            if (typeof target.removeItem === 'function') {
                target.removeItem(storageKey);
            }
        } else if (typeof target.setItem === 'function') {
            target.setItem(storageKey, JSON.stringify(normalized));
        }
    } catch {
        // Ignore storage write errors in private/SSR/Node environments.
    }
    return normalized;
}

export function filterVisibleAnomalies(
    anomalies: readonly ActionCenterAnomaly[],
    dismissedKeys: ReadonlySet<string> | readonly string[]
): ActionCenterAnomaly[] {
    const dismissed = dismissedKeys instanceof Set ? dismissedKeys : new Set(dismissedKeys);
    if (dismissed.size === 0) return [...anomalies];
    return anomalies.filter(anomaly => !dismissed.has(anomaly.key));
}
