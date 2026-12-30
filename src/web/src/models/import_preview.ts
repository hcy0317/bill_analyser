import type { ImportMatchingPayload, ImportMatchingRawFlag } from './import_matching.ts';
import type { ImportPreviewStateSnapshot } from './import_preview_state.ts';

export interface ImportPreviewLLMMatchingPayload {
    suggested_type?: string;
    suggested_category_id?: number | string;
    suggested_main_category?: string;
    suggested_sub_category?: string;
    suggested_source_account?: string;
    suggested_destination_account?: string;
    confidence?: number | string;
    reason?: string;
    review_status?: string;
    status?: string;
    lifecycle_status?: string;
    signal_state?: string;
    suppressed?: ImportMatchingRawFlag;
}

export type ImportPreviewMatchingPayload = ImportMatchingPayload & {
    llm?: ImportPreviewLLMMatchingPayload;
};

export interface ImportPreviewRecord {
    id: number;
    row_version: number;
    category_id?: number | string | null;
    categoryId?: number | string | null;
    preview_type?: string;
    suggested_preview_type?: string;
    preview_date?: string;
    preview_amount_cents?: number;
    preview_destination_amount_cents?: number;
    preview_main_category?: string;
    preview_sub_category?: string;
    preview_source_account_id?: number | string | null;
    preview_destination_account_id?: number | string | null;
    preview_description?: string;
    preview_counterparty?: string;
    preview_payment_method?: string;
    transfer_suggestion_score?: number;
    transfer_suggestion_level?: string;
    transfer_suggestion_reason?: string;
    investment_signal_score?: number;
    investment_signal_level?: string;
    investment_signal_reason?: string;
    learning_recommendation_score?: number;
    learning_recommendation_level?: string;
    learning_recommendation_reason?: string;
    learning_recommendation_type?: string;
    learning_recommendation_summary?: string;
    investment_platform?: string;
    investment_product?: string;
    preview_recurring_id?: number;
    preview_recurring_name?: string;
    preview_recurring_candidate_count?: number;
    preview_recurring_match_score?: number;
    preview_recurring_match_reasons?: string;
    preview_recurring_matched_date?: string;
    dedup_type?: string;
    dedup_source_ids?: Array<number | string> | string;
    preview_parser_id?: string;
    preview_parser_tags?: string[];
    matching?: ImportPreviewMatchingPayload;
    preview_state?: ImportPreviewStateSnapshot;
    preview_is_manually_annotated?: boolean;
    preview_selected?: boolean;
    selected?: boolean;
}

export type ImportPreviewDecisionName = 'accept' | 'reject' | 'clear';

export interface ImportPreviewExpectedState {
    sessionId: string;
    rowVersion: number;
    reviewStatus?: string;
    previewType?: string;
    categoryId?: number | null;
    recurringId?: number | null;
    sourceAccountId?: number | null;
    destinationAccountId?: number | null;
    matchingFeedback?: ImportPreviewMatchingPayload;
}

export interface ImportPreviewCandidateActionPayload {
    expectedState?: ImportPreviewExpectedState;
    responseMode?: 'preview-item';
    modelVersion?: string;
    ruleId?: number;
}

export interface ImportTransferDecisionPayload {
    expectedState: ImportPreviewExpectedState;
    responseMode: 'preview-item';
}

export interface ImportPreviewDecisionResponse {
    previewId?: number;
    preview_id?: number;
    sessionId?: string;
    session_id?: string;
    decision?: ImportPreviewDecisionName;
    effect?: string;
    groupId?: number;
    groupVersion?: number;
    removed?: number[];
    upserted?: number[];
    removedPreviewIds?: number[];
    upsertedPreviewItems?: ImportPreviewRecord[];
    previewItem?: ImportPreviewRecord;
    preview?: ImportPreviewRecord[];
}

export interface ImportPreviewPatchPayload {
    [field: string]: unknown;
    id: number;
    expected_row_version: number;
    preview_type?: string;
    preview_amount_cents?: number;
    preview_destination_amount_cents?: number;
    preview_source_account_id?: number | null;
    preview_destination_account_id?: number | null;
    preview_recurring_id?: number | null;
    preview_recurring_name?: string;
    preview_recurring_candidate_count?: number;
    preview_recurring_match_score?: number;
    preview_recurring_match_reasons?: string;
    preview_recurring_matched_date?: string;
    category_id?: number | null;
    preview_main_category?: string;
    preview_sub_category?: string;
    clear_transfer_decision?: boolean;
    is_manually_annotated?: boolean;
    selected?: boolean;
}

export interface CanonicalImportPreviewActionFilters {
    min_datetime: string | null;
    max_datetime: string | null;
    transaction_type: string | null;
    category: string | null;
    account: string | null;
    tag: string | null;
    signal: string | null;
    annotation: string | null;
    description: string | null;
    selected_only: false;
}

export type ImportPreviewActionScope =
    | { kind: 'selected'; selection_hash: string }
    | { kind: 'all_matching'; filters: CanonicalImportPreviewActionFilters; filter_hash: string }
    | { kind: 'explicit_selected'; preview_ids: number[] };

export interface ImportPreviewHistoryRewriteSelectionScope {
    mode?: string;
    preserve_unpatched_selection?: boolean;
    selected_visible_history_rewrite_count?: number;
    selected_visible_count?: number;
    selected_count?: number;
    history_rewrite_count?: number;
}

export interface ImportPreviewHistoryRewriteAcknowledgementOperation {
    preview_id: number;
    operation_id: string;
    planned_operation: string;
    history_bill_id: number;
    history_bill_version: number;
    acknowledgement_token: string;
}

export interface ImportPreviewHistoryRewriteAcknowledgement {
    acknowledged: true;
    selected_preview_ids: number[];
    operations: ImportPreviewHistoryRewriteAcknowledgementOperation[];
    selection_scope: ImportPreviewHistoryRewriteSelectionScope;
}

export interface ImportConfirmReviewScope {
    sessionId: string;
    previewUpdates?: ImportPreviewPatchPayload[];
    preserveUnpatchedSelection?: boolean;
    selectedIds?: number[];
}

export interface ImportConfirmReviewPlan {
    session_version: number;
    selected_count: number;
    history_operations: ImportPreviewHistoryRewriteAcknowledgementOperation[];
    plan_token: string;
}

export interface ImportPreviewConfirmCommand extends ImportConfirmReviewScope {
    expectedSessionVersion: number;
    confirmPlanToken?: string;
    historyRewriteAcknowledgement?: ImportPreviewHistoryRewriteAcknowledgement | null;
}

export interface ImportPreviewConfirmPayload {
    session_id: string;
    preserve_unpatched_selection: boolean;
    preview_updates: ImportPreviewPatchPayload[];
    selected_ids?: number[];
    expected_session_version: number;
    confirm_plan_token?: string;
    history_rewrite_acknowledgement?: ImportPreviewHistoryRewriteAcknowledgement;
}

export interface ImportPreviewSourceIdentity {
    source_id: number;
    source_version: number;
}

export interface ImportPreviewSourceSummary extends ImportPreviewSourceIdentity {
    source_index: number;
    filename: string;
    parser_id: string;
    linked_preview_count: number;
}

export interface ImportPreviewPageData {
    preview: ImportPreviewRecord[];
    total: number;
    page: number;
    page_size: number;
    metadata?: ImportPreviewMetadata;
}

export interface ImportPreviewFacetEntry {
    value: string;
    label?: string | null;
    count: number;
}

export interface ImportPreviewMetadata {
    selection_hash?: string;
    facets?: {
        categories?: ImportPreviewFacetEntry[];
        accounts?: ImportPreviewFacetEntry[];
        tags?: ImportPreviewFacetEntry[];
    };
    counts?: {
        annotations?: Record<string, number>;
        signals?: Record<string, number>;
        selected?: number;
        selected_total?: number;
        selected_invalid?: number;
        total?: number;
    };
}

export interface ImportPreviewRowVersionConflict {
    expected_row_version: number;
    actual_row_version: number;
    previewItem: ImportPreviewRecord;
}

export interface ImportSessionSummary {
    session_id: string;
    session_version: number;
    status: string;
    created_at: string;
    parsed_count: number;
    preview_count: number;
    file_paths: unknown;
}

export interface ImportSessionVersionConflict {
    expected_session_version: number;
    actual_session_version: number;
    session: ImportSessionSummary;
}

export interface ImportConfirmResult {
    imported_count: number;
    skipped_count: number;
    errors: string[];
}

export interface ImportPreviewSelectionMetadata {
    selection_hash?: string;
    [field: string]: unknown;
}

export interface ImportPreviewSelectionPatchResponse {
    updated: number;
    selectionAction: 'patch';
    metadata: ImportPreviewSelectionMetadata;
}

export type ImportPreviewSelectionAction =
    | 'select_all'
    | 'select_valid'
    | 'select_invalid'
    | 'select_needs_annotation'
    | 'select_none'
    | 'invert';

export interface ImportPreviewSelectionActionResponse {
    updated: number;
    applied_preview_updates: number;
    selectionAction: ImportPreviewSelectionAction;
    metadata: ImportPreviewSelectionMetadata;
    previewItems: ImportPreviewRecord[];
}

export interface ImportPreviewSelectionConflict {
    expected_selection_hash: string;
    actual_selection_hash: string;
    metadata: ImportPreviewSelectionMetadata;
    previewItems: ImportPreviewRecord[];
}
