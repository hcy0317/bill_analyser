import type { ImportConfirmReviewPlan, ImportConfirmReviewScope, ImportPreviewConfirmCommand, ImportPreviewExpectedState, ImportPreviewHistoryRewriteAcknowledgementOperation } from '@/models/import_preview.ts';

// Snapshot plain transport data before opening a dialog. Vue proxies and subsequent
// selection edits must not change a request the user has already reviewed.
export function captureImportConfirmScope(scope: ImportConfirmReviewScope): ImportConfirmReviewScope {
    return JSON.parse(JSON.stringify(scope)) as ImportConfirmReviewScope;
}

export function buildReviewedImportConfirmCommand(scope: ImportConfirmReviewScope, value: unknown): ImportPreviewConfirmCommand {
    const plan = value as ImportConfirmReviewPlan | null | undefined;
    if (!plan || typeof plan.plan_token !== 'string' || !/^[a-f0-9]{64}$/.test(plan.plan_token)
        || !Number.isSafeInteger(plan.session_version) || plan.session_version < 1
        || !Number.isSafeInteger(plan.selected_count) || plan.selected_count < 0
        || !Array.isArray(plan.history_operations) || plan.history_operations.length > plan.selected_count) {
        throw new Error('Invalid import confirmation plan');
    }
    const operations = plan.history_operations.map(operation => ({ ...operation }));
    return {
        ...scope,
        expectedSessionVersion: plan.session_version,
        confirmPlanToken: plan.plan_token,
        historyRewriteAcknowledgement: operations.length ? {
            acknowledged: true,
            selected_preview_ids: operations.map(operation => operation.preview_id),
            operations,
            selection_scope: { selected_count: plan.selected_count, history_rewrite_count: operations.length }
        } : undefined
    };
}

export function importConfirmHistoryDetails(plan: ImportConfirmReviewPlan): string[] {
    return plan.history_operations.map(operation => operation.planned_operation + ' #' + operation.history_bill_id + ' v' + operation.history_bill_version);
}

export function isUncertainImportConfirmError(error: unknown): boolean {
    const status = (error as { response?: { status?: number } } | null)?.response?.status;
    return !status || status === 408 || status >= 500;
}

export type ImportConfirmConflictKind =
    | 'history_changed'
    | 'preview_changed'
    | 'row_version_conflict'
    | 'session_version_conflict'
    | 'unknown_conflict';

const MOBILE_CONFIRM_CONFLICT_MESSAGES: Record<ImportConfirmConflictKind, string> = {
    history_changed: 'Matched history transaction changed, preview refreshed. Please review and confirm again.',
    preview_changed: 'Import preview changed, preview refreshed. Please review and confirm again.',
    row_version_conflict: 'A preview row changed, preview refreshed. Please review and confirm again.',
    session_version_conflict: 'Import session changed, preview refreshed. Please review and confirm again.',
    unknown_conflict: 'Import session changed, please refresh'
};

const DESKTOP_CONFIRM_CONFLICT_MESSAGES: Record<ImportConfirmConflictKind, string> = {
    history_changed: '匹配的历史账单已变化，预览已刷新，请重新核对后确认',
    preview_changed: '导入预览已变化，预览已刷新，请重新核对后确认',
    row_version_conflict: '预览行版本已变化，预览已刷新，请重新核对后确认',
    session_version_conflict: '导入会话已变化，预览已刷新，请重新核对后确认',
    unknown_conflict: '导入会话已变化，请刷新预览后重试'
};

export function getImportConfirmConflictKind(error: unknown): ImportConfirmConflictKind | null {
    const response = (error as {
        response?: { status?: unknown; data?: { code?: unknown; data?: { reason?: unknown } } };
    } | null)?.response;
    if (response?.status !== 409) {
        return null;
    }

    const code = response.data?.code;
    if (code === 'IMPORT_CONFIRM_REVIEW_CONFLICT') {
        return response.data?.data?.reason === 'history_changed' ? 'history_changed' : 'preview_changed';
    }
    if (code === 'PREVIEW_ROW_VERSION_CONFLICT') {
        return 'row_version_conflict';
    }
    if (code === 'IMPORT_SESSION_VERSION_CONFLICT') {
        return 'session_version_conflict';
    }
    return 'unknown_conflict';
}

export function formatImportConfirmConflictMessage(error: unknown, target: 'mobile' | 'desktop' = 'mobile'): string | null {
    const kind = getImportConfirmConflictKind(error);
    if (!kind) {
        return null;
    }
    return target === 'desktop' ? DESKTOP_CONFIRM_CONFLICT_MESSAGES[kind] : MOBILE_CONFIRM_CONFLICT_MESSAGES[kind];
}

export function normalizeTextValue(value: unknown): string {
    return typeof value === 'string' ? value.trim() : '';
}

export function normalizePositiveInteger(value: unknown): number {
    if (typeof value === 'number' && Number.isFinite(value)) {
        return Math.trunc(value);
    }

    if (typeof value === 'string') {
        const parsedValue = Number(value.trim());
        return Number.isFinite(parsedValue) ? Math.trunc(parsedValue) : 0;
    }

    return 0;
}

export function isImportPreviewHistoryRewriteOperation(rawOperation: string | undefined): boolean {
    const normalizedOperation = normalizeTextValue(rawOperation).toLowerCase();
    return normalizedOperation === 'update_history' || normalizedOperation === 'merge_transfer_history';
}

interface ImportPreviewHistoryRewriteEvidence {
    reconciliationPlannedOperation?: unknown;
    reconciliationOperationId?: unknown;
    reconciliationAcknowledgementToken?: unknown;
    reconciliationHistoryBillId?: unknown;
    reconciliationHistoryBillVersion?: unknown;
    // Legacy signal callers may provide this display flag; it is not write evidence.
    reconciliationDestructiveAckRequired?: boolean;
}

// 将单行预览的历史改写信号转换成 confirm API 需要的 acknowledgement operation，缺少 token 或历史账单身份时必须丢弃。
export function buildImportPreviewHistoryRewriteOperationAcknowledgement(
    previewId: number | string | null | undefined,
    state: ImportPreviewHistoryRewriteEvidence
): ImportPreviewHistoryRewriteAcknowledgementOperation | null {
    const normalizedPreviewId = normalizePositiveInteger(previewId);
    const plannedOperation = normalizeTextValue(state.reconciliationPlannedOperation);
    const operationId = normalizeTextValue(state.reconciliationOperationId);
    const acknowledgementToken = normalizeTextValue(state.reconciliationAcknowledgementToken);
    const historyBillId = normalizePositiveInteger(state.reconciliationHistoryBillId);
    const historyBillVersion = normalizePositiveInteger(state.reconciliationHistoryBillVersion) || 1;

    if (
        normalizedPreviewId <= 0
        || !isImportPreviewHistoryRewriteOperation(plannedOperation)
        || !operationId
        || !acknowledgementToken
        || historyBillId <= 0
    ) {
        return null;
    }

    return {
        preview_id: normalizedPreviewId,
        operation_id: operationId,
        planned_operation: plannedOperation,
        history_bill_id: historyBillId,
        history_bill_version: historyBillVersion,
        acknowledgement_token: acknowledgementToken
    };
}

export function withImportPreviewRowVersion<T extends Omit<ImportPreviewExpectedState, 'rowVersion'>>(
    expectedState: T,
    rowVersion: unknown
): T & { rowVersion: number } {
    if (Number.isInteger(rowVersion) && Number(rowVersion) > 0) {
        return { ...expectedState, rowVersion: Number(rowVersion) };
    }
    throw new Error('Import preview row version is required.');
}
