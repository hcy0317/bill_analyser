import { computed } from 'vue';

import { TransactionType } from '@/core/transaction.ts';
import type { ImportTransaction } from '@/models/imported_transaction.ts';
import {
    collectClassificationAbstentionEvidence,
    collectClassificationAbstentionReasons,
    type ClassificationAbstentionEvidence
} from '@/models/imported_transaction/matching.ts';

import {
    collectImportTransactionSelectionSummary,
    type ImportTransactionSelectionSummary
} from '../checkDataSelection.ts';
import { importPreviewMatchingHasUnknownSignalStatus } from '../check-data-matching/signalStatus.ts';

type MatchingAnnotationPayload = Record<string, unknown> | string | null | undefined;

export interface ImportCheckDataAnnotationsOptions {
    translate: (key: string) => string;
    isTransactionCategoryAccepted: (item: ImportTransaction) => boolean;
    isKnownAccountId: (accountId: string | number | null | undefined) => boolean;
    requiresDestinationAccount: (item: ImportTransaction) => boolean;
    getTrackedTransactionsForSelection: () => ImportTransaction[];
    getDisplayDateTime: (item: ImportTransaction) => string;
}

export function useImportCheckDataAnnotations(options: ImportCheckDataAnnotationsOptions) {
    function hasMissingCategoryIssue(item: ImportTransaction): boolean {
        return item.type !== TransactionType.ModifyBalance
            && !options.isTransactionCategoryAccepted(item);
    }

    function hasMissingSourceAccountIssue(item: ImportTransaction): boolean {
        return !options.isKnownAccountId(item.sourceAccountId);
    }

    function hasMissingDestinationAccountIssue(item: ImportTransaction): boolean {
        return options.requiresDestinationAccount(item)
            && !options.isKnownAccountId(item.destinationAccountId);
    }

    function hasTransferAccountReviewIssue(item: ImportTransaction): boolean {
        return options.requiresDestinationAccount(item)
            && options.isKnownAccountId(item.sourceAccountId)
            && options.isKnownAccountId(item.destinationAccountId)
            && item.sourceAccountId === item.destinationAccountId;
    }

    function getUnresolvedIdentityFields(item: ImportTransaction) {
        return {
            category: hasMissingCategoryIssue(item),
            source_account: hasMissingSourceAccountIssue(item),
            destination_account: hasMissingDestinationAccountIssue(item)
        };
    }

    function getClassificationAbstentionEvidence(item: ImportTransaction): ClassificationAbstentionEvidence[] {
        return collectClassificationAbstentionEvidence(
            item.matching?.classification_policy,
            getUnresolvedIdentityFields(item)
        );
    }

    function collectAnnotationIssues(item: ImportTransaction): string[] {
        const unresolved = getUnresolvedIdentityFields(item);
        const reasons: string[] = [];
        if (unresolved.category) {
            reasons.push(options.translate('Missing Category'));
        }
        if (unresolved.source_account) {
            reasons.push(options.translate('Missing Source Account'));
        }
        if (unresolved.destination_account) {
            reasons.push(options.translate('Missing Destination Account'));
        }
        if (hasTransferAccountReviewIssue(item)) {
            reasons.push(options.translate('Review Transfer Accounts'));
        }
        if (importPreviewMatchingHasUnknownSignalStatus(item.matching)) {
            reasons.push(options.translate('Unknown Signal State'));
        }
        reasons.push(...collectClassificationAbstentionReasons(item.matching?.classification_policy, unresolved));
        return reasons;
    }

    const importTransactionSelectionSummary = computed<ImportTransactionSelectionSummary>(() => {
        return collectImportTransactionSelectionSummary(
            options.getTrackedTransactionsForSelection(),
            collectAnnotationIssues
        );
    });

    function getAnnotationIssues(item: ImportTransaction): string[] {
        return collectAnnotationIssues(item);
    }

    function needsAnnotation(item: ImportTransaction): boolean {
        return getAnnotationIssues(item).length > 0;
    }

    function getMatchingAnnotationPayload(item: ImportTransaction): MatchingAnnotationPayload {
        return item.matching?.annotation as MatchingAnnotationPayload;
    }

    function getAnnotationText(annotation: MatchingAnnotationPayload): string {
        if (typeof annotation === 'string') {
            return annotation.trim();
        }
        if (annotation && typeof annotation === 'object') {
            for (const key of ['status', 'type', 'review_status', 'level', 'reason']) {
                const value = annotation[key];
                if (typeof value === 'string' && value.trim() !== '') {
                    return value.trim();
                }
            }
        }
        return '';
    }

    function getAnnotationType(annotation: MatchingAnnotationPayload): string {
        if (typeof annotation === 'string') {
            return annotation.trim().toLowerCase();
        }
        if (annotation && typeof annotation === 'object') {
            return getAnnotationText(annotation).trim().toLowerCase();
        }
        return '';
    }

    function hasCurrentPersistedMatchingAnnotationIssue(item: ImportTransaction): boolean {
        const annotation = getMatchingAnnotationPayload(item);
        if (getAnnotationText(annotation) === '') {
            return false;
        }

        const annotationType = getAnnotationType(annotation);
        if ([
            'category', 'category_missing', 'missing_category', 'missing-category', 'missing_classification',
            'category_rule_conflict', 'category_conflict', 'category_abstained'
        ].includes(annotationType)) {
            return hasMissingCategoryIssue(item);
        }
        if ([
            'account', 'missing_account', 'source_account', 'source_account_missing', 'missing_source_account', 'missing-source-account',
            'account_rule_conflict', 'source_account_conflict', 'source_account_abstained', 'source_account_rule_conflict'
        ].includes(annotationType)) {
            return hasMissingSourceAccountIssue(item);
        }
        if ([
            'destination_account', 'destination_account_missing', 'missing_destination_account', 'missing-destination-account',
            'destination_account_conflict', 'destination_account_abstained', 'destination_account_rule_conflict'
        ].includes(annotationType)) {
            return hasMissingDestinationAccountIssue(item);
        }
        if (['transfer_account_direction', 'transfer_accounts', 'review_transfer_accounts', 'same_transfer_accounts'].includes(annotationType)) {
            return hasMissingSourceAccountIssue(item)
                || hasMissingDestinationAccountIssue(item)
                || hasTransferAccountReviewIssue(item);
        }
        return getAnnotationText(annotation) !== '';
    }

    function hasCurrentAnnotationIssue(item: ImportTransaction): boolean {
        return collectAnnotationIssues(item).length > 0
            || hasCurrentPersistedMatchingAnnotationIssue(item);
    }

    function hasBaselineAnnotationIssue(item: ImportTransaction): boolean {
        return hasCurrentAnnotationIssue(item);
    }

    function getAnnotationSummary(item: ImportTransaction): string {
        return getAnnotationIssues(item).join(' · ');
    }

    function getAnnotationListTitle(item: ImportTransaction): string {
        const description = item.comment
            || item.counterparty
            || item.paymentMethod
            || options.translate('No description');
        return `${options.getDisplayDateTime(item)} · ${description}`;
    }

    return {
        getAnnotationIssues,
        getAnnotationListTitle,
        getAnnotationSummary,
        getClassificationAbstentionEvidence,
        hasBaselineAnnotationIssue,
        hasCurrentAnnotationIssue,
        hasCurrentPersistedMatchingAnnotationIssue,
        hasMissingCategoryIssue,
        hasMissingDestinationAccountIssue,
        hasMissingSourceAccountIssue,
        hasTransferAccountReviewIssue,
        importTransactionSelectionSummary,
        needsAnnotation
    };
}
