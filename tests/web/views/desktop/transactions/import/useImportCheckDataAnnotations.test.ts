import { describe, expect, test } from '@jest/globals';

import { TransactionType } from '@/core/transaction.ts';
import { ImportTransaction } from '@/models/imported_transaction.ts';
import { useImportCheckDataAnnotations } from '@/views/desktop/transactions/import/check-data-tab/useImportCheckDataAnnotations.ts';

function createTransaction(overrides: Record<string, unknown> = {}): ImportTransaction {
    return ImportTransaction.of({
        type: TransactionType.Transfer,
        categoryId: '',
        originalCategoryName: '',
        time: 1_788_480_000,
        utcOffset: 480,
        sourceAccountId: '',
        originalSourceAccountName: '',
        originalSourceAccountCurrency: 'CNY',
        destinationAccountId: '',
        tagIds: [],
        originalTagNames: [],
        sourceAmountCents: 500,
        destinationAmountCents: 500,
        comment: '',
        counterparty: '对方',
        paymentMethod: '',
        selected: true,
        matching: {},
        ...overrides
    } as never, Number(overrides['index'] || 0));
}

function createAnnotations(transactions: ImportTransaction[]) {
    return useImportCheckDataAnnotations({
        translate: key => key,
        isTransactionCategoryAccepted: item => item.categoryId !== '',
        isKnownAccountId: accountId => ['source', 'destination'].includes(String(accountId || '')),
        requiresDestinationAccount: item => item.type === TransactionType.Transfer || item.type === TransactionType.Investment,
        getTrackedTransactionsForSelection: () => transactions,
        getDisplayDateTime: item => `date-${item.index}`
    });
}

describe('useImportCheckDataAnnotations', () => {
    test('preserves and explains abstention only while its identity is unresolved', () => {
        const transaction = createTransaction({ matching: { classification_policy: {
            category: { status: 'abstained', code: 'category_rule_conflict', reason: '同优先级分类冲突' },
            source_account: { status: 'abstained', code: 'account_rule_conflict', reason: '来源账户冲突' },
            destination_account: { status: 'abstained', code: 'account_rule_invalid_target', reason: '目标账户已失效' }
        } } });
        const annotations = createAnnotations([transaction]);
        expect(annotations.getAnnotationSummary(transaction)).toContain('同优先级分类冲突');
        expect(annotations.getAnnotationSummary(transaction)).toContain('来源账户冲突');
        expect(annotations.getAnnotationSummary(transaction)).toContain('目标账户已失效');
        transaction.categoryId = 'food';
        transaction.sourceAccountId = 'source';
        transaction.destinationAccountId = 'destination';
        expect(annotations.getAnnotationIssues(transaction)).toStrictEqual([]);
    });

    test.each([null, 'bad', { status: 'pending', reason: 'ignored' }, { status: 'abstained', reason: 42 }, { status: 'abstained', reason: ' ' }])('ignores malformed or inactive abstention %p', issue => {
        const transaction = createTransaction({ matching: { classification_policy: { category: issue } } });
        expect(createAnnotations([transaction]).getAnnotationIssues(transaction)).toStrictEqual([
            'Missing Category', 'Missing Source Account', 'Missing Destination Account'
        ]);
    });
    test('collects missing identity reasons and selection summaries', () => {
        const transaction = createTransaction();
        const annotations = createAnnotations([transaction]);

        expect(annotations.getAnnotationSummary(transaction)).toBe(
            'Missing Category · Missing Source Account · Missing Destination Account'
        );
        expect(annotations.needsAnnotation(transaction)).toBe(true);
        expect(annotations.importTransactionSelectionSummary.value).toMatchObject({
            selectedCount: 1,
            selectedTransferCount: 1,
            selectedAnnotationCount: 1,
            annotationCount: 1
        });
        expect(annotations.getAnnotationListTitle(transaction)).toBe('date-0 · 对方');
    });

    test('flags same transfer accounts and clears resolved typed annotations', () => {
        const sameAccounts = createTransaction({
            categoryId: 'transfer',
            sourceAccountId: 'source',
            destinationAccountId: 'source'
        });
        const resolved = createTransaction({
            index: 1,
            categoryId: 'food',
            sourceAccountId: 'source',
            destinationAccountId: 'destination',
            matching: { annotation: { type: 'missing_category' } }
        });
        resolved.matching!.annotation.type = 'missing_category';
        const annotations = createAnnotations([sameAccounts, resolved]);

        expect(annotations.hasTransferAccountReviewIssue(sameAccounts)).toBe(true);
        expect(annotations.hasCurrentAnnotationIssue(sameAccounts)).toBe(true);
        expect(annotations.hasCurrentAnnotationIssue(resolved)).toBe(false);
        expect(annotations.hasBaselineAnnotationIssue(resolved)).toBe(false);
    });

    test('derives resolved category issues from the current row without a manual refresh', () => {
        const transaction = createTransaction({
            categoryId: '',
            sourceAccountId: 'source',
            destinationAccountId: 'destination'
        });
        const annotations = createAnnotations([transaction]);

        expect(annotations.getAnnotationIssues(transaction)).toStrictEqual(['Missing Category']);

        transaction.categoryId = 'food';

        expect(annotations.getAnnotationIssues(transaction)).toStrictEqual([]);
        expect(annotations.needsAnnotation(transaction)).toBe(false);
        expect(annotations.importTransactionSelectionSummary.value).toMatchObject({
            annotationCount: 0,
            selectedAnnotationCount: 0
        });
    });

    test.each([
        ['missing_category', { categoryId: '', sourceAccountId: 'source', destinationAccountId: 'destination' }],
        ['missing_source_account', { categoryId: 'transfer', sourceAccountId: '', destinationAccountId: 'destination' }],
        ['missing_destination_account', { categoryId: 'transfer', sourceAccountId: 'source', destinationAccountId: '' }],
        ['review_transfer_accounts', { categoryId: 'transfer', sourceAccountId: 'source', destinationAccountId: 'source' }]
    ])('keeps unresolved persisted %s annotations', (annotationType, overrides) => {
        const transaction = createTransaction(overrides);
        transaction.matching!.annotation.type = annotationType;
        const annotations = createAnnotations([transaction]);
        expect(annotations.hasCurrentPersistedMatchingAnnotationIssue(transaction)).toBe(true);
    });

    test('retains unknown persisted annotations and uses the no-description fallback', () => {
        const transaction = createTransaction({
            type: TransactionType.ModifyBalance,
            categoryId: '',
            sourceAccountId: 'source',
            counterparty: '',
            matching: { annotation: { type: 'manual_review' } }
        });
        transaction.matching!.annotation.type = 'manual_review';
        const annotations = createAnnotations([transaction]);

        expect(annotations.hasMissingCategoryIssue(transaction)).toBe(false);
        expect(annotations.hasMissingSourceAccountIssue(transaction)).toBe(false);
        expect(annotations.hasMissingDestinationAccountIssue(transaction)).toBe(false);
        expect(annotations.hasCurrentAnnotationIssue(transaction)).toBe(true);
        expect(annotations.getAnnotationListTitle(transaction)).toBe('date-0 · No description');

        transaction.matching!.annotation = ' manual_review ' as never;
        expect(annotations.hasCurrentPersistedMatchingAnnotationIssue(transaction)).toBe(true);

        transaction.matching!.annotation = { is_manually_annotated: false };
        expect(annotations.hasCurrentPersistedMatchingAnnotationIssue(transaction)).toBe(false);
    });

    test('marks unknown signal statuses for review without discarding their evidence', () => {
        const transaction = createTransaction({
            categoryId: 'transfer',
            sourceAccountId: 'source',
            destinationAccountId: 'destination',
            matching: {
                transfer: {
                    review_status: '__future_unknown__',
                    candidate_type: 'cash_transfer',
                    reason: 'transfer evidence'
                },
                learning: {
                    review_status: '__future_unknown__',
                    reason: 'learning evidence'
                },
                llm: {
                    review_status: '__future_unknown__',
                    reason: 'LLM evidence'
                },
                reconciliation: {
                    status: '__future_unknown__',
                    planned_operation: 'update_history',
                    reason: 'history evidence'
                }
            }
        });
        const annotations = createAnnotations([transaction]);

        expect(annotations.getAnnotationIssues(transaction)).toStrictEqual(['Unknown Signal State']);
        expect(annotations.needsAnnotation(transaction)).toBe(true);
        expect(annotations.importTransactionSelectionSummary.value.selectedAnnotationCount).toBe(1);
        expect(transaction.matching?.transfer.reason).toBe('transfer evidence');
        expect(transaction.matching?.learning.reason).toBe('learning evidence');
        expect(transaction.matching?.llm?.reason).toBe('LLM evidence');
        expect(transaction.matching?.reconciliation?.reason).toBe('history evidence');
    });

    test('marks an isolated unknown history decision for review', () => {
        const transaction = createTransaction({
            categoryId: 'transfer',
            sourceAccountId: 'source',
            destinationAccountId: 'destination',
            matching: {
                reconciliation: {
                    status: '__future_unknown__',
                    planned_operation: 'update_history'
                }
            }
        });

        expect(createAnnotations([transaction]).getAnnotationIssues(transaction))
            .toStrictEqual(['Unknown Signal State']);
    });

    test('gates conflict and abstention evidence strictly to unresolved fields', () => {
        const transaction = createTransaction({
            matching: {
                annotation: { type: 'category_rule_conflict', reason: 'category conflict' },
                classification_policy: {
                    category: {
                        status: 'conflict',
                        code: 'category_rule_conflict',
                        reason: '分类同优先级冲突',
                        candidate_ids: [12, 15, 0, -1]
                    },
                    source_account: {
                        status: 'abstained',
                        code: 'account_rule_conflict',
                        reason: '来源账户冲突',
                        candidate_ids: [31, 32]
                    },
                    destination_account: {
                        status: 'abstained',
                        code: 'destination_account_conflict',
                        reason: '目标账户冲突',
                        candidate_ids: [41]
                    }
                }
            }
        });
        const annotations = createAnnotations([transaction]);
        expect(annotations.getClassificationAbstentionEvidence(transaction)).toStrictEqual([
            { field: 'category', code: 'category_rule_conflict', reason: '分类同优先级冲突', candidateIds: [12, 15] },
            { field: 'source_account', code: 'account_rule_conflict', reason: '来源账户冲突', candidateIds: [31, 32] },
            { field: 'destination_account', code: 'destination_account_conflict', reason: '目标账户冲突', candidateIds: [41] }
        ]);
        expect(annotations.getAnnotationSummary(transaction)).toContain('分类同优先级冲突 (#12, #15)');
        expect(annotations.getAnnotationSummary(transaction)).toContain('来源账户冲突 (#31, #32)');
        expect(annotations.getAnnotationSummary(transaction)).toContain('目标账户冲突 (#41)');

        // Resolving category clears category conflict evidence & persisted category_rule_conflict immediately.
        transaction.categoryId = 'food';
        expect(annotations.getClassificationAbstentionEvidence(transaction).map(e => e.field)).toStrictEqual([
            'source_account', 'destination_account'
        ]);
        expect(annotations.getAnnotationSummary(transaction)).not.toContain('分类同优先级冲突');
        expect(annotations.hasCurrentPersistedMatchingAnnotationIssue(transaction)).toBe(false);

        // Resolving source & destination accounts clears all remaining conflict evidence.
        transaction.sourceAccountId = 'source';
        transaction.destinationAccountId = 'destination';
        expect(annotations.getClassificationAbstentionEvidence(transaction)).toStrictEqual([]);
        expect(annotations.getAnnotationIssues(transaction)).toStrictEqual([]);
        expect(annotations.needsAnnotation(transaction)).toBe(false);
    });

    test('clears persisted source and destination account conflict annotations when resolved', () => {
        const sourceConflict = createTransaction({
            categoryId: 'transfer',
            sourceAccountId: 'source',
            destinationAccountId: 'destination',
            matching: { annotation: { type: 'source_account_conflict' } }
        });
        const destinationConflict = createTransaction({
            categoryId: 'transfer',
            sourceAccountId: 'source',
            destinationAccountId: 'destination',
            matching: { annotation: { type: 'destination_account_abstained' } }
        });
        const annotations = createAnnotations([sourceConflict, destinationConflict]);
        expect(annotations.hasCurrentPersistedMatchingAnnotationIssue(sourceConflict)).toBe(false);
        expect(annotations.hasCurrentPersistedMatchingAnnotationIssue(destinationConflict)).toBe(false);
    });
});
