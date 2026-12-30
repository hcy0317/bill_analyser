import services from '@/lib/services.ts';
import type { ImportPreviewRecord } from '@/models/import_preview.ts';

import { getPreviewUpdateId, type ImportPreviewUpdatePayload } from './importPreviewUpdates.ts';

export interface ReclassifyPreviewReconciliation {
    confirmedPreview: ImportPreviewRecord[];
    confirmedPreviewIds: number[];
    unconfirmedPreviewIds: number[];
    rowVersionById: Map<number, number>;
}

export interface ReclassifyRowSnapshot {
    previewId: number;
    categoryLabel: string;
    sourceAccountLabel: string;
    destinationAccountLabel: string;
}

export interface ReclassifyRowDiff {
    previewId: number;
    categoryChange?: { before: string; after: string };
    sourceAccountChange?: { before: string; after: string };
    destinationAccountChange?: { before: string; after: string };
}

export interface ReclassifyDiffSummary {
    totalConfirmed: number;
    changedRowCount: number;
    categoryChangedCount: number;
    accountChangedCount: number;
    entries: ReclassifyRowDiff[];
}

export interface ReclassifyIdentityBaseline {
    categoryId: string;
    sourceAccountId: string;
    destinationAccountId: string;
}

export interface ReclassifyAccountLookupEntry {
    name?: string;
}

function hasBaselineIdentityValue(value: string | null | undefined): boolean {
    const normalized = String(value || '').trim();
    return normalized !== '' && normalized !== '0';
}

/** 中文说明：重分类请求仅对用户显式清空的字段保留 null；原本为空或未改动的字段一律省略以允许后端重新匹配。 */
export function sanitizeReclassifyNullClearFields(
    updates: readonly ImportPreviewUpdatePayload[],
    baselineById?: ReadonlyMap<number, ReclassifyIdentityBaseline>
): ImportPreviewUpdatePayload[] {
    return updates.map(update => {
        const previewId = getPreviewUpdateId(update);
        const baseline = previewId !== null ? baselineById?.get(previewId) : undefined;
        const next: ImportPreviewUpdatePayload = { ...update };
        if (next.category_id === null && !hasBaselineIdentityValue(baseline?.categoryId)) {
            delete next.category_id;
            delete next.preview_main_category;
            delete next.preview_sub_category;
        }
        if (next.preview_source_account_id === null && !hasBaselineIdentityValue(baseline?.sourceAccountId)) {
            delete next.preview_source_account_id;
        }
        if (next.preview_destination_account_id === null && !hasBaselineIdentityValue(baseline?.destinationAccountId)) {
            delete next.preview_destination_account_id;
        }
        return next;
    });
}

/** 中文说明：为整会话重新分类合并已浏览草稿，并分页补齐未浏览行的并发版本令牌；可选收集未浏览行的分类/账户基线供变更摘要使用。 */
export async function buildReclassifyPreviewUpdates(
    sessionId: string,
    serverPaged: boolean,
    totalPreviewCount: number,
    trackedUpdates: ImportPreviewUpdatePayload[],
    baselineById?: ReadonlyMap<number, ReclassifyIdentityBaseline>,
    unvisitedBaselineById?: Map<number, ImportPreviewRecord>
): Promise<ImportPreviewUpdatePayload[]> {
    const sanitizedTrackedUpdates = sanitizeReclassifyNullClearFields(trackedUpdates, baselineById);
    if (!serverPaged) {
        return sanitizedTrackedUpdates;
    }

    const updatesById = new Map<number, ImportPreviewUpdatePayload>();
    for (const update of sanitizedTrackedUpdates) {
        const previewId = getPreviewUpdateId(update);
        if (previewId !== null) {
            updatesById.set(previewId, update);
        }
    }
    if (updatesById.size >= totalPreviewCount) {
        return Array.from(updatesById.values());
    }

    const pageSize = 200;
    const totalPages = Math.ceil(totalPreviewCount / pageSize);
    for (let page = 1; page <= totalPages; page += 1) {
        const response = await services.getImportPreviewPage({ sessionId, page, pageSize });
        for (const preview of response.data.result?.preview || []) {
            if (!updatesById.has(preview.id)) {
                updatesById.set(preview.id, {
                    id: preview.id,
                    expected_row_version: preview.row_version
                });
                unvisitedBaselineById?.set(preview.id, preview);
            }
        }
    }
    return Array.from(updatesById.values());
}

function parsePositiveRowVersion(value: unknown): number | null {
    return typeof value === 'number' && Number.isInteger(value) && value > 0 ? value : null;
}

/**
 * 中文说明：按响应回执逐行核对 preview id 与递增/持平的 row_version，仅确认真实落库的草稿。
 * 非空请求只接受本次请求中携带合法版本令牌的行，未请求的行或缺失/非法版本一律不确认；
 * 空请求代表完整预览投影，仍要求每行具备合法正整数 row_version。
 */
export function reconcileReclassifyPreviewResponse(
    requestedUpdates: readonly ImportPreviewUpdatePayload[],
    responsePreview: readonly ImportPreviewRecord[]
): ReclassifyPreviewReconciliation {
    const requestedPreviewIds = new Set<number>();
    const expectedVersionById = new Map<number, number>();
    for (const update of requestedUpdates) {
        const previewId = getPreviewUpdateId(update);
        if (previewId === null) continue;
        requestedPreviewIds.add(previewId);
        const expectedVersion = parsePositiveRowVersion(update.expected_row_version);
        if (expectedVersion !== null) {
            expectedVersionById.set(previewId, expectedVersion);
        }
    }
    const targetedRequest = requestedPreviewIds.size > 0;

    const confirmedById = new Map<number, ImportPreviewRecord>();
    const rowVersionById = new Map<number, number>();
    for (const preview of responsePreview) {
        const previewId = getPreviewUpdateId(preview as unknown as Record<string, unknown>);
        const rowVersion = parsePositiveRowVersion(preview.row_version);
        if (previewId === null || rowVersion === null) continue;
        if (targetedRequest) {
            const expectedVersion = expectedVersionById.get(previewId);
            if (expectedVersion === undefined || rowVersion < expectedVersion) continue;
        }
        confirmedById.set(previewId, preview);
        rowVersionById.set(previewId, rowVersion);
    }

    const confirmedPreview = Array.from(confirmedById.values());
    const confirmedPreviewIds = Array.from(confirmedById.keys());
    const unconfirmedPreviewIds = Array.from(requestedPreviewIds).filter(id => !confirmedById.has(id));
    return { confirmedPreview, confirmedPreviewIds, unconfirmedPreviewIds, rowVersionById };
}

/** 中文说明：对预览记录与前端草稿采用对称的账户标签归一化，非数字原始账户名不加 # 前缀。 */
export function resolveReclassifyAccountLabel(
    accountId: string | number | null | undefined,
    accountsById: Record<string, ReclassifyAccountLookupEntry | undefined>,
    fallbackName = ''
): string {
    const normalizedId = accountId !== null && accountId !== undefined ? String(accountId).trim() : '';
    const normalizedFallback = fallbackName.trim();
    const resolveCandidate = (candidate: string, alternate: string): string => {
        const matchedName = accountsById[candidate]?.name?.trim();
        if (matchedName) {
            return matchedName;
        }
        if (/^[1-9]\d*$/.test(candidate)) {
            return alternate && alternate !== candidate ? alternate : `#${candidate}`;
        }
        return candidate;
    };
    if (normalizedId && normalizedId !== '0') {
        return resolveCandidate(normalizedId, normalizedFallback);
    }
    if (normalizedFallback && normalizedFallback !== '0') {
        return resolveCandidate(normalizedFallback, '');
    }
    return '';
}

/** 中文说明：将未解析的主/子分类统一归一化到展示叶类名称，避免主/子拼接格式制造假变更。 */
export function normalizeReclassifyCategoryLabel(rawLabel: string | null | undefined): string {
    const normalized = String(rawLabel || '').trim();
    if (!normalized) {
        return '';
    }
    const segments = normalized.split('/').map(segment => segment.trim()).filter(Boolean);
    return segments.length > 0 ? segments[segments.length - 1]! : '';
}

export function resolveReclassifyCategoryLabel(options: {
    displayCategory?: string | null;
    actualCategoryName?: string | null;
    originalCategoryName?: string | null;
    previewMainCategory?: string | null;
    previewSubCategory?: string | null;
    rawCategoryId?: number | string | null;
}): string {
    const resolvedDisplay = String(options.displayCategory || '').trim();
    if (resolvedDisplay) {
        return resolvedDisplay;
    }
    const normalizedRawId = options.rawCategoryId !== null && options.rawCategoryId !== undefined
        ? String(options.rawCategoryId).trim()
        : '';
    const fallback = options.actualCategoryName
        || options.originalCategoryName
        || options.previewSubCategory
        || options.previewMainCategory
        || (normalizedRawId && normalizedRawId !== '0' ? normalizedRawId : '');
    return normalizeReclassifyCategoryLabel(fallback);
}

/** 中文说明：对比重新分类前后的分类与账户快照，生成供用户核验的变更摘要。 */
export function buildReclassifyDiffSummary(
    beforeById: ReadonlyMap<number, ReclassifyRowSnapshot>,
    confirmedPreview: readonly ImportPreviewRecord[],
    resolveAfterSnapshot: (preview: ImportPreviewRecord, previewId: number) => ReclassifyRowSnapshot
): ReclassifyDiffSummary {
    const entries: ReclassifyRowDiff[] = [];
    let categoryChangedCount = 0;
    let accountChangedCount = 0;

    for (const preview of confirmedPreview) {
        const previewId = getPreviewUpdateId(preview as unknown as Record<string, unknown>);
        if (previewId === null) continue;
        const before = beforeById.get(previewId);
        if (!before) continue;
        const after = resolveAfterSnapshot(preview, previewId);
        const diff: ReclassifyRowDiff = { previewId };
        let accountChanged = false;
        if (before.categoryLabel !== after.categoryLabel) {
            diff.categoryChange = { before: before.categoryLabel, after: after.categoryLabel };
            categoryChangedCount += 1;
        }
        if (before.sourceAccountLabel !== after.sourceAccountLabel) {
            diff.sourceAccountChange = { before: before.sourceAccountLabel, after: after.sourceAccountLabel };
            accountChanged = true;
        }
        if (before.destinationAccountLabel !== after.destinationAccountLabel) {
            diff.destinationAccountChange = { before: before.destinationAccountLabel, after: after.destinationAccountLabel };
            accountChanged = true;
        }
        if (accountChanged) {
            accountChangedCount += 1;
        }
        if (diff.categoryChange || diff.sourceAccountChange || diff.destinationAccountChange) {
            entries.push(diff);
        }
    }

    return {
        totalConfirmed: confirmedPreview.length,
        changedRowCount: entries.length,
        categoryChangedCount,
        accountChangedCount,
        entries,
    };
}
