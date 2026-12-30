import { beforeEach, describe, expect, jest, test } from '@jest/globals';
const { nextTick } = jest.requireActual('vue') as { nextTick(): Promise<void> };

const mockFetch = jest.fn<(...args: Array<any>) => Promise<any>>();
const mockShowMessage = jest.fn();
const mockGetLLMMemoryEvents = jest.fn<(...args: Array<unknown>) => Promise<any>>();
const mockLlmPreviewRecommend = jest.fn<(...args: Array<unknown>) => Promise<any>>();
const mockAnalyzeLLMTransactions = jest.fn<(...args: Array<unknown>) => Promise<any>>();
const mockGetImportLearningSuggestions = jest.fn<(...args: Array<unknown>) => Promise<any>>();
const mockPromoteImportLearning = jest.fn<(...args: Array<unknown>) => Promise<any>>();
const mockReclassifyImportPreview = jest.fn<(...args: Array<any>) => Promise<any>>();
const mockGetImportPreviewPage = jest.fn<(...args: Array<any>) => Promise<any>>();
const mockGetImportPreviewRowVersionConflict = jest.fn<(...args: Array<any>) => any>();
const mockGetImportPreviewSelectionConflict = jest.fn<(...args: Array<any>) => any>();
const mockReviewImportTransferDecision = jest.fn<(...args: Array<any>) => Promise<any>>();
const mockAcceptMatchingCandidate = jest.fn<(...args: Array<any>) => Promise<any>>();
const mockRejectMatchingCandidate = jest.fn<(...args: Array<any>) => Promise<any>>();
const mockClearMatchingCandidate = jest.fn<(...args: Array<any>) => Promise<any>>();
const mockUpdateImportPreviewItem = jest.fn<(...args: Array<any>) => Promise<any>>();
const mockLlmPreviewRecommendAccept = jest.fn<(...args: Array<any>) => Promise<any>>();
const mockLlmPreviewRecommendReject = jest.fn<(...args: Array<any>) => Promise<any>>();
const mockUpdateImportPreviewRecurringMatch = jest.fn<(...args: Array<any>) => Promise<any>>();
const mockGetImportPreviewRecurringCandidates = jest.fn<(...args: Array<any>) => Promise<any>>();
const mockUseImportCheckDataMenus = jest.fn<() => { filterMenus: any; toolMenus: any }>(() => ({ filterMenus: [], toolMenus: [] }));
const mockLoggerError = jest.fn();

const mockExpenseChild = {
    id: '8',
    parentId: '7',
    name: 'Cafe',
    type: 3,
    icon: 'food',
    color: '#ffaa00',
    hidden: false,
    subCategories: []
};
const mockExpenseParent = {
    id: '7',
    parentId: '0',
    name: 'Food',
    type: 3,
    icon: 'food',
    color: '#ffaa00',
    hidden: false,
    subCategories: [mockExpenseChild]
};
const mockWallet = {
    id: 'wallet',
    name: 'Wallet',
    currency: 'CNY',
    category: 1,
    icon: 'wallet',
    color: '#0088ff',
    hidden: false
};
const mockBank = {
    ...mockWallet,
    id: 'bank',
    name: 'Bank'
};

jest.mock('vue', () => {
    const actual = jest.requireActual('vue') as any;
    return {
        ...actual,
        useTemplateRef: () => actual.ref(null)
    };
});
jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({
        tt: (key: string, params?: Record<string, unknown>) => params ? `${key}:${JSON.stringify(params)}` : key,
        getCurrentNumeralSystemType: () => ({ formatNumber: (value: number) => String(value) }),
        formatUnixTimeToLongDateTime: (value: unknown) => String(value ?? ''),
        formatAmountToLocalizedNumeralsWithCurrency: (value: unknown, currency: string) => `${currency}:${value}`,
        getCategorizedAccountsWithDisplayBalance: () => []
    })
}));
jest.mock('@/stores/setting.ts', () => ({
    useSettingsStore: () => ({ appSettings: { showAccountBalance: false, timeZone: 'Asia/Shanghai' } })
}));
jest.mock('@/stores/user.ts', () => ({
    useUserStore: () => ({
        currentUserFirstDayOfWeek: 1,
        currentUserFiscalYearStart: 1,
        currentUserDefaultCurrency: 'CNY',
        currentUserCoordinateDisplayType: 0,
        currentUserCashTransferCategoryId: ''
    })
}));
jest.mock('@/stores/account.ts', () => ({
    useAccountsStore: () => ({
        allPlainAccounts: [mockWallet, mockBank],
        allVisiblePlainAccounts: [mockWallet, mockBank],
        allAccountsMap: { wallet: mockWallet, bank: mockBank },
        allAccounts: [mockWallet, mockBank],
        loadAllAccounts: jest.fn()
    })
}));
jest.mock('@/stores/transactionCategory.ts', () => ({
    useTransactionCategoriesStore: () => ({
        allTransactionCategories: { 3: [mockExpenseParent] },
        allTransactionCategoriesMap: { '7': mockExpenseParent, '8': mockExpenseChild },
        loadAllCategories: jest.fn()
    })
}));
jest.mock('@/stores/transactionTag.ts', () => ({
    useTransactionTagsStore: () => ({ allTransactionTags: [], allTransactionTagsMap: {} })
}));
jest.mock('@/lib/services.ts', () => ({
    __esModule: true,
    default: {
        getLLMMemoryEvents: mockGetLLMMemoryEvents,
        llmPreviewRecommend: mockLlmPreviewRecommend,
        analyzeLLMTransactions: mockAnalyzeLLMTransactions,
        getImportLearningSuggestions: mockGetImportLearningSuggestions,
        promoteImportLearning: mockPromoteImportLearning,
        reclassifyImportPreview: mockReclassifyImportPreview,
        getImportPreviewPage: mockGetImportPreviewPage,
        getImportPreviewRowVersionConflict: mockGetImportPreviewRowVersionConflict,
        getImportPreviewSelectionConflict: mockGetImportPreviewSelectionConflict,
        reviewImportTransferDecision: mockReviewImportTransferDecision,
        acceptMatchingCandidate: mockAcceptMatchingCandidate,
        rejectMatchingCandidate: mockRejectMatchingCandidate,
        clearMatchingCandidate: mockClearMatchingCandidate,
        updateImportPreviewItem: mockUpdateImportPreviewItem,
        llmPreviewRecommendAccept: mockLlmPreviewRecommendAccept,
        llmPreviewRecommendReject: mockLlmPreviewRecommendReject,
        updateImportPreviewRecurringMatch: mockUpdateImportPreviewRecurringMatch,
        getImportPreviewRecurringCandidates: mockGetImportPreviewRecurringCandidates
    }
}));
jest.mock('@/lib/server_settings.ts', () => ({ isTransactionFromAIImageRecognitionEnabled: () => false }));
jest.mock('@/lib/userstate.ts', () => ({ getCurrentToken: () => 'signal-matrix-token' }));
jest.mock('@/lib/logger.ts', () => ({
    __esModule: true,
    default: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: mockLoggerError }
}));
jest.mock('@/lib/ui/mobile.ts', () => ({
    showLoading: jest.fn(),
    hideLoading: jest.fn(),
    useI18nUIComponents: () => ({
        showAlert: jest.fn(),
        showConfirm: jest.fn(),
        showToast: jest.fn(),
        routeBackOnError: jest.fn()
    })
}));
jest.mock('@/views/desktop/transactions/import/check-data-tab/useImportCheckDataMenus.ts', () => ({
    useImportCheckDataMenus: () => mockUseImportCheckDataMenus()
}));
jest.mock('@/views/desktop/transactions/import/check-data-tab/useImportCheckDataBatchActions.ts', () => ({
    useImportCheckDataBatchActions: () => ({
        clearSelectedRecurringMatches: jest.fn(),
        convertTransactionType: jest.fn(),
        showBatchAddDialog: jest.fn(),
        showBatchCreateInvalidItemDialog: jest.fn(),
        showBatchReplaceDialog: jest.fn(),
        showReplaceAllTypesDialog: jest.fn(),
        showReplaceInvalidItemDialog: jest.fn()
    })
}));

for (const componentPath of [
    '@/components/desktop/PaginationButtons.vue',
    '@/components/desktop/SnackBar.vue',
    '@/views/desktop/transactions/import/tabs/ImportPreviewSignalCell.vue',
    '@/views/desktop/transactions/import/dialogs/BatchReplaceDialog.vue',
    '@/views/desktop/transactions/import/dialogs/BatchReplaceAllTypesDialog.vue',
    '@/views/desktop/transactions/import/dialogs/BatchCreateDialog.vue',
    '@/views/desktop/transactions/import/dialogs/ImportLearningSuggestionDialog.vue',
    '@/views/desktop/categories/list/dialogs/EditDialog.vue',
    '@/views/desktop/accounts/list/dialogs/EditDialog.vue',
    '@/views/desktop/transactions/list/dialogs/EditDialog.vue'
]) {
    jest.mock(componentPath, () => ({ __esModule: true, default: { name: 'SignalHistoryMatrixStub' } }));
}

import { ImportTransaction } from '@/models/imported_transaction.ts';
import ImportTransactionCheckDataTab from '@/views/desktop/transactions/import/tabs/ImportTransactionCheckDataTab.vue';
import { previewStateSnapshot } from '../../../../helpers/importPreviewState.ts';

type MatchingOverrides = Record<string, any>;

function createTransaction(
    id: number,
    options: { selected?: boolean, matching?: MatchingOverrides } = {}
): ImportTransaction {
    const matching: MatchingOverrides = {
        parser: {
            id: 'alipay',
            tags: ['wallet'],
            source_chain: [{ role: 'current', parser_id: 'alipay', label: 'Alipay row' }]
        },
        dedup: {
            type: '',
            source_ids: [],
            source_count: 0,
            source_labels: [],
            sources: []
        },
        transfer: { review_status: '', reviewed_type: '', suppressed: false },
        learning: {},
        llm: {},
        reconciliation: {},
        annotation: {},
        ...options.matching
    };
    const transaction = ImportTransaction.of({
        type: 3,
        categoryId: '8',
        originalCategoryName: 'Cafe',
        time: 1_788_480_000 + id,
        utcOffset: 480,
        sourceAccountId: 'wallet',
        originalSourceAccountName: 'Wallet',
        originalSourceAccountCurrency: 'CNY',
        destinationAccountId: '',
        originalDestinationAccountName: '',
        originalDestinationAccountCurrency: 'CNY',
        sourceAmountCents: -1_000 - id,
        destinationAmountCents: 0,
        tagIds: [],
        originalTagNames: [],
        comment: `row-${id}`,
        counterparty: `merchant-${id}`,
        paymentMethod: 'card',
        selected: options.selected ?? true,
        matching
    } as never, id);
    const signals: Array<'parser' | 'platform_duplicate' | 'transfer' | 'history' | 'learning' | 'llm'> = [];
    const statuses: Record<string, 'pending' | 'accepted' | 'rejected' | 'skipped'> = {};
    const meaningfulFamily = (family: 'learning' | 'llm'): boolean => {
        const section = matching[family] as Record<string, unknown>;
        if (section['review_status'] === null || section['suppressed'] === true) {
            return false;
        }
        return Object.entries(section).some(([key, value]) => (
            key !== 'review_status' && key !== 'suppressed' && value !== '' && value !== null && value !== 0
        )) || ['accepted', 'rejected', 'skipped'].includes(String(section['review_status'] || ''));
    };
    if (matching['dedup'].type === 'platform_bank') {
        signals.push('platform_duplicate');
    }
    if (['pending', 'accepted'].includes(String(matching['transfer'].review_status || ''))) {
        signals.push('transfer');
        statuses['transfer'] = matching['transfer'].review_status as 'pending' | 'accepted';
    }
    if (matching['reconciliation'].planned_operation) {
        signals.push('history');
        statuses['history'] = 'pending';
    }
    for (const family of ['learning', 'llm'] as const) {
        if (meaningfulFamily(family)) {
            signals.push(family);
            const status = String(matching[family].review_status || 'pending');
            statuses[family] = ['accepted', 'rejected', 'skipped'].includes(status)
                ? status as 'accepted' | 'rejected' | 'skipped'
                : 'pending';
        }
    }
    if (signals.length === 0) {
        signals.push('parser');
    }
    transaction.previewState = previewStateSnapshot(signals, statuses);
    (transaction as ImportTransaction & { _previewId: number })._previewId = id;
    return transaction;
}

function createBindings(
    transactions: ImportTransaction[],
    sessionId = 'signal-session',
    serverPaged = false,
    total = transactions.length
): { bindings: any, emit: jest.Mock } {
    const emit = jest.fn();
    const bindings = (ImportTransactionCheckDataTab as any).setup({
        importTransactions: transactions,
        sessionId,
        serverPaged,
        totalImportTransactionCount: total,
        previewMetadata: serverPaged ? {
            counts: {
                total: transactions.length,
                selected: transactions.filter(transaction => transaction.selected).length,
                selected_total: transactions.filter(transaction => transaction.selected).length
            },
            selection_hash: 'fnv1a32:12345678'
        } : null
    }, { emit, expose: jest.fn() });
    bindings.snackbar.value = { showMessage: mockShowMessage };
    return { bindings, emit };
}

beforeEach(() => {
    jest.clearAllMocks();
    mockUseImportCheckDataMenus.mockImplementation(() => ({ filterMenus: [], toolMenus: [] }));
    mockGetLLMMemoryEvents.mockResolvedValue({ data: { result: { events: [] } } });
    mockGetImportPreviewRowVersionConflict.mockReturnValue(null);
    mockGetImportPreviewSelectionConflict.mockReturnValue(null);
    Object.defineProperty(globalThis, 'fetch', { configurable: true, writable: true, value: mockFetch });
});

describe('desktop import signal, history, and annotation matrix', () => {
    test('builds each visible signal from payload evidence and respects authoritative absence', () => {
        const parser = createTransaction(1);
        const { bindings } = createBindings([parser]);

        expect(bindings.getImportPreviewSignalViewModel(parser)).toMatchObject({
            parser: { parserId: 'alipay', label: '支付宝' },
            dedup: null,
            transferSuggestion: null,
            historyRewrite: null,
            learning: null,
            llm: null
        });

        const platformDuplicate = createTransaction(2, {
            matching: {
                dedup: {
                    type: 'platform_bank',
                    source_ids: ['bank-1'],
                    source_count: 1,
                    source_labels: ['Bank row'],
                    sources: [{ role: 'duplicate', parser_id: 'ccb', label: 'Bank row' }]
                }
            }
        });
        const transfer = createTransaction(3, {
            matching: {
                transfer: {
                    candidate_type: 'cash_transfer',
                    review_status: 'pending',
                    reviewed_type: '',
                    suppressed: false,
                    reason: 'paired transfer'
                }
            }
        });
        const history = createTransaction(4, {
            matching: {
                reconciliation: {
                    candidate_type: 'history',
                    signal_label: 'History candidate',
                    planned_operation: 'update_history',
                    history_bill_id: 91,
                    history_bill_version: 2,
                    operation_id: 'operation-4',
                    acknowledgement_token: 'ack-4',
                    destructive_ack_required: true,
                    notice: 'history rewrite warning'
                }
            }
        });
        const learning = createTransaction(5, {
            matching: {
                learning: {
                    review_status: 'pending',
                    rule_id: 'rule-5',
                    score: 0.91,
                    confidence: 0.88,
                    margin: 0.12,
                    accepted_count: 3,
                    rejected_count: 1,
                    auto_applied_count: 2,
                    reason: 'merchant rule',
                    summary: 'Food/Cafe'
                }
            }
        });
        const llm = createTransaction(6, {
            matching: {
                llm: {
                    review_status: 'pending',
                    suggested_type: 'expense',
                    suggested_category_id: '8',
                    suggested_main_category: 'Food',
                    suggested_sub_category: 'Cafe',
                    suggested_source_account: 'Wallet',
                    reason: 'model evidence',
                    confidence: 0.83
                }
            }
        });

        expect(createBindings([platformDuplicate]).bindings.getImportPreviewSignalViewModel(platformDuplicate)).toMatchObject({
            parser: null,
            dedup: { dedupType: 'platform_bank', sourceCount: 1 }
        });
        expect(createBindings([transfer]).bindings.getImportPreviewSignalViewModel(transfer)).toMatchObject({
            parser: null,
            transferSuggestion: { status: 'pending', title: expect.stringContaining('paired transfer') }
        });
        expect(createBindings([history]).bindings.getImportPreviewSignalViewModel(history)).toMatchObject({
            parser: null,
            historyRewrite: { status: 'pending', labelKey: 'History Rewrite' }
        });
        expect(createBindings([learning]).bindings.getImportPreviewSignalViewModel(learning)).toMatchObject({
            parser: null,
            learning: {
                status: 'pending',
                title: expect.stringContaining('Food/Cafe'),
                detailLines: [expect.stringContaining('Food/Cafe')]
            }
        });
        expect(createBindings([llm]).bindings.getImportPreviewSignalViewModel(llm)).toMatchObject({
            parser: null,
            llm: {
                status: 'pending',
                title: expect.stringContaining('Food-Cafe'),
                detailLines: expect.arrayContaining([
                    expect.stringContaining('Food-Cafe'),
                    expect.stringContaining('Wallet'),
                    expect.stringContaining('83%')
                ])
            }
        });

        for (const family of ['learning', 'llm'] as const) {
            const authoritativeNull = createTransaction(20, {
                matching: { [family]: { review_status: null, reason: 'stale evidence', confidence: 0.9 } }
            });
            const absentStatus = createTransaction(21, {
                matching: { [family]: { reason: 'live evidence', confidence: 0.9 } }
            });
            const suppressed = createTransaction(22, {
                matching: { [family]: { review_status: 'pending', reason: 'hidden evidence', suppressed: true } }
            });
            const accepted = createTransaction(23, {
                matching: { [family]: { review_status: 'accepted' } }
            });
            authoritativeNull.matching![family]!.review_status = null as any;
            const familyBindings = createBindings([authoritativeNull, absentStatus, suppressed, accepted]).bindings;

            expect(familyBindings.getImportPreviewSignalViewModel(authoritativeNull)[family]).toBeNull();
            expect(familyBindings.getImportPreviewSignalViewModel(absentStatus)[family]?.status).toBe('pending');
            expect(familyBindings.getImportPreviewSignalViewModel(suppressed)[family]).toBeNull();
            expect(familyBindings.getImportPreviewSignalViewModel(accepted)[family]?.status).toBe('accepted');
        }
    });

    test('invalidates the view-model cache for learning, LLM, history, parser, and dedup business fields', () => {
        const transaction = createTransaction(30, {
            matching: {
                learning: { review_status: 'pending', rule_id: 'rule-a', score: 0.6, reason: 'first rule' },
                llm: {
                    review_status: 'pending',
                    suggested_category_id: '8',
                    suggested_main_category: 'Food',
                    suggested_sub_category: 'Cafe',
                    reason: 'first model',
                    confidence: 0.7
                },
                reconciliation: {
                    planned_operation: 'update_history',
                    history_bill_id: 91,
                    history_bill_version: 1,
                    history_role: 'source',
                    group_key: 'group-a',
                    operation_id: 'operation-a',
                    acknowledgement_token: 'ack-a',
                    destructive_ack_required: true
                }
            }
        });
        const { bindings } = createBindings([transaction]);
        const first = bindings.getImportPreviewSignalViewModel(transaction);
        expect(bindings.getImportPreviewSignalViewModel(transaction)).toBe(first);

        transaction.matching!.learning!.rule_id = 12;
        transaction.matching!.learning!.score = 0.92;
        transaction.matching!.learning!.confidence = 0.9;
        transaction.matching!.learning!.margin = 0.18;
        const afterLearning = bindings.getImportPreviewSignalViewModel(transaction);
        expect(afterLearning).not.toBe(first);
        expect(bindings.getImportPreviewSignalViewModel(transaction)).toBe(afterLearning);

        transaction.matching!.llm!.suggested_sub_category = 'Dinner';
        transaction.matching!.llm!.suggested_source_account = 'Cash';
        transaction.matching!.llm!.confidence = 0.94;
        const afterLlm = bindings.getImportPreviewSignalViewModel(transaction);
        expect(afterLlm).not.toBe(afterLearning);
        expect(afterLlm.llm.title).toContain('Food-Dinner');
        expect(afterLlm.llm.title).toContain('Cash');

        transaction.matching!.reconciliation!.group_key = 'group-b';
        transaction.matching!.reconciliation!.history_role = 'destination';
        transaction.matching!.reconciliation!.acknowledgement_token = 'ack-b';
        const afterHistory = bindings.getImportPreviewSignalViewModel(transaction);
        expect(afterHistory).not.toBe(afterLlm);

        transaction.parserId = 'wechat';
        transaction.parserTags = ['wallet', 'mobile'];
        transaction.dedupType = 'platform_bank';
        transaction.previewState!.signals.push('platform_duplicate');
        transaction.matching!.dedup!.source_count = 2;
        transaction.matching!.dedup!.source_labels = ['first', 'second'];
        const afterParserDedup = bindings.getImportPreviewSignalViewModel(transaction);
        expect(afterParserDedup).not.toBe(afterHistory);
        expect(afterParserDedup.dedup?.detailLines.join(' ')).toContain('second');
    });

    test('requires a complete history operation before exposing selected acknowledgement data', () => {
        const complete = createTransaction(41, {
            matching: {
                reconciliation: {
                    planned_operation: 'merge_transfer_history',
                    history_bill_id: 701,
                    history_bill_version: 4,
                    operation_id: 'operation-41',
                    acknowledgement_token: 'ack-41',
                    destructive_ack_required: true
                }
            }
        });
        const missingToken = createTransaction(42, {
            matching: {
                reconciliation: {
                    planned_operation: 'update_history',
                    history_bill_id: 702,
                    operation_id: 'operation-42',
                    destructive_ack_required: true
                }
            }
        });
        const incompleteIdentity = createTransaction(43, {
            matching: {
                reconciliation: {
                    planned_operation: 'update_history',
                    operation_id: 'operation-43',
                    acknowledgement_token: 'ack-43',
                    destructive_ack_required: true
                }
            }
        });
        const { bindings } = createBindings([complete, missingToken, incompleteIdentity]);

        expect(bindings.getImportPreviewHistoryRewriteOperation(complete)).toEqual({
            preview_id: 41,
            operation_id: 'operation-41',
            planned_operation: 'merge_transfer_history',
            history_bill_id: 701,
            history_bill_version: 4,
            acknowledgement_token: 'ack-41'
        });
        expect(bindings.getImportPreviewHistoryRewriteOperation(missingToken)).toBeNull();
        expect(bindings.getImportPreviewHistoryRewriteOperation(incompleteIdentity)).toBeNull();
        expect(bindings.getSelectedHistoryRewriteOperations()).toEqual([
            expect.objectContaining({ preview_id: 41, acknowledgement_token: 'ack-41' })
        ]);
        expect(bindings.getSelectedVisibleHistoryRewriteOperationCount()).toBe(1);
    });

    test('distinguishes raw persisted, current persisted, and baseline annotation issues', () => {
        const category = createTransaction(51, { matching: { annotation: { type: 'missing_category' } } });
        const source = createTransaction(52, { matching: { annotation: { status: 'missing_source_account' } } });
        const destination = createTransaction(53, { matching: { annotation: { reason: 'missing_destination_account' } } });
        const transfer = createTransaction(54, { matching: { annotation: { review_status: 'same_transfer_accounts' } } });
        const unknown = createTransaction(55, { matching: { annotation: 'manual_review' } });
        const empty = createTransaction(56, { matching: { annotation: { level: '   ' } } });
        category.matching!.annotation = { type: 'missing_category' } as any;
        source.matching!.annotation = { status: 'missing_source_account' } as any;
        destination.matching!.annotation = { reason: 'missing_destination_account' } as any;
        transfer.matching!.annotation = { review_status: 'same_transfer_accounts' } as any;
        unknown.matching!.annotation = 'manual_review' as any;
        empty.matching!.annotation = { level: '   ' } as any;
        category.categoryId = '';
        source.sourceAccountId = '';
        destination.type = 4;
        destination.destinationAccountId = '';
        transfer.type = 4;
        transfer.destinationAccountId = 'wallet';
        const { bindings } = createBindings([category, source, destination, transfer, unknown, empty]);

        for (const transaction of [category, source, destination, transfer, unknown]) {
            expect(bindings.hasCurrentAnnotationIssue(transaction)).toBe(true);
            expect(bindings.hasBaselineAnnotationIssue(transaction)).toBe(true);
            expect(bindings.getAnnotationSummary(transaction)).toEqual(expect.any(String));
        }
        expect(bindings.hasCurrentAnnotationIssue(empty)).toBe(false);

        category.categoryId = '8';
        source.sourceAccountId = 'wallet';
        destination.destinationAccountId = 'bank';
        transfer.type = 3;
        expect(bindings.hasCurrentAnnotationIssue(category)).toBe(false);
        expect(bindings.hasCurrentAnnotationIssue(source)).toBe(false);
        expect(bindings.hasCurrentAnnotationIssue(destination)).toBe(false);
        expect(bindings.hasCurrentAnnotationIssue(transfer)).toBe(false);
        expect(bindings.hasCurrentAnnotationIssue(unknown)).toBe(true);
    });

    test('canonical category patch clears stale missing-category signal while preserving missing-account review', () => {
        const transaction = createTransaction(57, {
            matching: {
                annotation: { status: 'missing_category' },
                identity_validation: {
                    review_status: 'requires_identity_review',
                    issues: [
                        { field: 'category_id', reason: 'missing' },
                        { field: 'source_account_id', reason: 'missing' }
                    ]
                }
            }
        });
        transaction.categoryId = '';
        transaction.sourceAccountId = '';
        const { bindings } = createBindings([transaction]);

        expect(bindings.getAnnotationIssues(transaction)).toStrictEqual([
            'Missing Category',
            'Missing Source Account'
        ]);

        bindings.syncTransactionFromPreviewDecision(transaction, {
            id: 57,
            preview_type: 'expense',
            category_id: 8,
            preview_source_account_id: null,
            preview_destination_account_id: null,
            matching: {
                annotation: { status: 'missing_category' },
                identity_validation: {
                    review_status: 'requires_identity_review',
                    issues: [
                        { field: 'category_id', reason: 'missing' },
                        { field: 'source_account_id', reason: 'missing' }
                    ]
                }
            }
        });

        expect(transaction.categoryId).toBe('8');
        expect(bindings.getAnnotationIssues(transaction)).toStrictEqual(['Missing Source Account']);
        expect(bindings.getAnnotationSummary(transaction)).toBe('Missing Source Account');
        expect(bindings.hasCurrentAnnotationIssue(transaction)).toBe(true);
        expect(transaction.matching?.identity_validation).toMatchObject({
            issues: [{ field: 'source_account_id', reason: 'missing' }]
        });
    });
});

describe('desktop import async action branch matrix', () => {
    test('reclassify includes versioned preview rows even when none are selected', async () => {
        const unselected = createTransaction(60, { selected: false });
        (unselected as ImportTransaction & { _rowVersion?: number })._rowVersion = 4;
        mockReclassifyImportPreview.mockResolvedValueOnce({
            data: { result: { preview: [{ id: 60, row_version: 5 }] } }
        });

        await createBindings([unselected]).bindings.reclassifySelected();

        expect(mockReclassifyImportPreview).toHaveBeenCalledWith({
            sessionId: 'signal-session',
            previewUpdates: [expect.objectContaining({
                id: 60,
                expected_row_version: 4
            })]
        });
    });

    test('server-paged reclassify loads row-version tokens for unvisited pages', async () => {
        const currentPageRow = createTransaction(81, { selected: false });
        (currentPageRow as ImportTransaction & { _rowVersion?: number })._rowVersion = 7;
        mockGetImportPreviewPage.mockResolvedValueOnce({
            data: {
                result: {
                    preview: [
                        { id: 81, row_version: 7 },
                        { id: 82, row_version: 9 }
                    ]
                }
            }
        });
        mockReclassifyImportPreview.mockResolvedValueOnce({
            data: { result: { preview: [{ id: 81, row_version: 8 }, { id: 82, row_version: 10 }] } }
        });

        await createBindings([currentPageRow], 'signal-session', true, 2).bindings.reclassifySelected();

        expect(mockGetImportPreviewPage).toHaveBeenCalledWith({
            sessionId: 'signal-session',
            page: 1,
            pageSize: 200
        });
        expect(mockReclassifyImportPreview).toHaveBeenCalledWith({
            sessionId: 'signal-session',
            previewUpdates: expect.arrayContaining([
                expect.objectContaining({ id: 81, expected_row_version: 7 }),
                { id: 82, expected_row_version: 9 }
            ])
        });
    });

    test('reclassify handles missing session, updated rows, zero rows, and failures', async () => {
        const selected = createTransaction(61);
        (selected as ImportTransaction & { _rowVersion?: number })._rowVersion = 5;
        const missing = createBindings([selected], '');
        await missing.bindings.reclassifySelected();
        expect(mockReclassifyImportPreview).not.toHaveBeenCalled();
        expect(mockShowMessage).toHaveBeenCalledWith('No session ID available');

        mockReclassifyImportPreview.mockResolvedValueOnce({
            data: { result: { preview: [{ id: 61, row_version: 6 }], session_samples_saved: 1 } }
        });
        const success = createBindings([selected]);
        await success.bindings.reclassifySelected();
        expect(mockReclassifyImportPreview).toHaveBeenCalledWith({
            sessionId: 'signal-session',
            previewUpdates: [expect.objectContaining({
                id: 61,
                expected_row_version: 5
            })]
        });
        expect(success.emit).toHaveBeenCalledWith('reclassified', [{ id: 61, row_version: 6 }], [61]);
        expect(mockShowMessage).toHaveBeenCalledWith(
            'format.misc.youHaveUpdatedTransactions',
            { count: '1' }
        );

        mockReclassifyImportPreview.mockResolvedValueOnce({
            data: { result: { preview: [] } }
        });
        await createBindings([selected]).bindings.reclassifySelected();
        expect(mockShowMessage).toHaveBeenCalledWith('No transactions updated');

        const conflictError = new Error('stale preview');
        mockReclassifyImportPreview.mockRejectedValueOnce(conflictError);
        mockGetImportPreviewRowVersionConflict.mockReturnValueOnce({
            expected_row_version: 5,
            actual_row_version: 7,
            previewItem: {
                id: 61,
                row_version: 7,
                preview_type: 'expense',
                preview_description: 'server reclassify description',
                preview_counterparty: 'server counterparty',
                preview_payment_method: 'server payment',
                preview_selected: true,
                matching: {}
            }
        });
        selected.comment = 'local unsaved comment';
        selected.categoryId = '101';
        selected.sourceAccountId = '201';
        (selected as ImportTransaction & { _rowVersion?: number })._rowVersion = 5;
        const conflictHarness = createBindings([selected]);
        await conflictHarness.bindings.reclassifySelected();
        // 409 conflict preserves user local edits while refreshing _rowVersion so a subsequent retry succeeds.
        expect((selected as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(7);
        expect(selected.comment).toBe('local unsaved comment');
        expect(selected.categoryId).toBe('101');
        expect(selected.sourceAccountId).toBe('201');
        expect(mockShowMessage).toHaveBeenCalledWith('stale preview');

        mockReclassifyImportPreview.mockResolvedValueOnce({
            data: { result: { preview: [{ id: 61, row_version: 8 }] } }
        });
        await conflictHarness.bindings.reclassifySelected();
        expect(mockReclassifyImportPreview).toHaveBeenLastCalledWith({
            sessionId: 'signal-session',
            previewUpdates: [expect.objectContaining({
                id: 61,
                expected_row_version: 7
            })]
        });
        expect((selected as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(8);
        expect(conflictHarness.emit).toHaveBeenCalledWith('reclassified', [{ id: 61, row_version: 8 }], [61]);
    });

    test('server-paged reclassify drops acknowledged drafts before the canonical page reload', async () => {
        const selected = createTransaction(62);
        (selected as ImportTransaction & { _rowVersion?: number })._rowVersion = 5;
        const { bindings } = createBindings([selected], 'signal-session', true);
        const baseline = bindings.captureImportPreviewEditableDraftState(selected);
        bindings.serverPagedDrafts.value = new Map([[62, selected]]);
        bindings.serverPagedDraftBaselines.value = new Map([[62, baseline]]);
        bindings.serverPagedSelectionBaselines.value = new Map([[62, true]]);
        mockReclassifyImportPreview.mockResolvedValueOnce({
            data: { result: { preview: [{ id: 62, row_version: 6 }] } }
        });

        await bindings.reclassifySelected();

        expect(bindings.serverPagedDrafts.value.has(62)).toBe(false);
        expect(bindings.serverPagedDraftBaselines.value.has(62)).toBe(false);
        expect(bindings.serverPagedSelectionBaselines.value.has(62)).toBe(false);
        expect((selected as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(6);
    });

    test('server-paged reclassify reconciles partial receipts, rejects stale row versions, preserves 409 drafts, and builds diff summary', async () => {
        const rowA = createTransaction(63);
        rowA.originalCategoryName = 'OldCat';
        rowA.originalSourceAccountName = 'OldAcc';
        const rowB = createTransaction(64);
        rowB.comment = 'keep draft B';
        (rowA as ImportTransaction & { _rowVersion?: number })._rowVersion = 5;
        (rowB as ImportTransaction & { _rowVersion?: number })._rowVersion = 8;
        const { bindings, emit } = createBindings([rowA, rowB], 'signal-session', true, 2);
        bindings.serverPagedDrafts.value = new Map([[63, rowA], [64, rowB]]);
        bindings.serverPagedDraftBaselines.value = new Map([
            [63, bindings.captureImportPreviewEditableDraftState(rowA)],
            [64, bindings.captureImportPreviewEditableDraftState(rowB)]
        ]);
        bindings.serverPagedSelectionBaselines.value = new Map([[63, true], [64, true]]);

        // Partial receipt: only row 63 is confirmed (with updated row_version 6); row 64 is missing from response.
        mockReclassifyImportPreview.mockResolvedValueOnce({
            data: {
                result: {
                    preview: [{
                        id: 63,
                        row_version: 6,
                        preview_main_category: 'Food',
                        preview_sub_category: 'Coffee',
                        preview_source_account_id: 77,
                        preview_destination_account_id: 88
                    }]
                }
            }
        });

        await bindings.reclassifySelected();

        expect(bindings.serverPagedDrafts.value.has(63)).toBe(false);
        expect(bindings.serverPagedDrafts.value.has(64)).toBe(true);
        expect(bindings.serverPagedDraftBaselines.value.has(64)).toBe(true);
        expect(bindings.serverPagedSelectionBaselines.value.has(64)).toBe(true);
        expect((rowA as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(6);
        expect(emit).toHaveBeenCalledWith('reclassified', [expect.objectContaining({ id: 63, row_version: 6 })], [63]);
        expect(bindings.reclassifyDiffSummary.value).toMatchObject({
            totalConfirmed: 1,
            changedRowCount: 1,
            categoryChangedCount: 1,
            accountChangedCount: 1,
            entries: [{
                previewId: 63,
                categoryChange: { before: 'Cafe', after: 'Coffee' },
                sourceAccountChange: { before: 'Wallet', after: '#77' },
                destinationAccountChange: { before: '', after: '#88' }
            }]
        });

        // Stale row_version (< expected_row_version) must NOT clear draft 64.
        mockReclassifyImportPreview.mockResolvedValueOnce({
            data: { result: { preview: [{ id: 64, row_version: 7 }] } }
        });
        await bindings.reclassifySelected();
        expect(bindings.serverPagedDrafts.value.has(64)).toBe(true);
        expect(mockShowMessage).toHaveBeenLastCalledWith('No transactions updated');

        // 409 conflict preserves serverPagedDrafts intact.
        mockReclassifyImportPreview.mockRejectedValueOnce(new Error('version conflict'));
        mockGetImportPreviewRowVersionConflict.mockReturnValueOnce({
            expected_row_version: 8,
            actual_row_version: 9,
            previewItem: { id: 64, row_version: 9, preview_description: 'server overwrite' }
        });
        emit.mockClear();
        await bindings.reclassifySelected();
        expect(bindings.serverPagedDrafts.value.has(64)).toBe(true);
        expect(rowB.comment).toBe('keep draft B');
        expect((rowB as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(9);
        expect((bindings.serverPagedDrafts.value.get(64) as (ImportTransaction & { _rowVersion?: number }) | undefined)?._rowVersion).toBe(9);
        expect(emit).toHaveBeenCalledWith('requestPage', 1, 10, expect.objectContaining({ replaceActive: true }));

        // Subsequent retry uses refreshed expected_row_version: 9 and succeeds.
        mockReclassifyImportPreview.mockResolvedValueOnce({
            data: { result: { preview: [{ id: 64, row_version: 10 }] } }
        });
        await bindings.reclassifySelected();
        expect(mockReclassifyImportPreview).toHaveBeenLastCalledWith({
            sessionId: 'signal-session',
            previewUpdates: expect.arrayContaining([expect.objectContaining({ id: 64, expected_row_version: 9 })])
        });
        expect((rowB as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(10);
        expect(bindings.serverPagedDrafts.value.has(64)).toBe(false);

        const {
            buildReclassifyDiffSummary,
            buildReclassifyPreviewUpdates,
            reconcileReclassifyPreviewResponse,
            sanitizeReclassifyNullClearFields
        } = require('@/views/desktop/transactions/import/reclassifyPreviewUpdates.ts') as any;
        const baselines = new Map([
            [10, { categoryId: '5', sourceAccountId: '', destinationAccountId: '9' }],
            [11, { categoryId: '', sourceAccountId: '', destinationAccountId: '' }]
        ]);
        const sanitized = sanitizeReclassifyNullClearFields([
            {
                id: 10,
                expected_row_version: 2,
                category_id: null,
                preview_main_category: '',
                preview_sub_category: '',
                preview_source_account_id: null,
                preview_destination_account_id: null
            },
            {
                id: 11,
                expected_row_version: 3,
                category_id: null,
                preview_main_category: '',
                preview_sub_category: '',
                preview_source_account_id: null,
                preview_destination_account_id: null
            }
        ], baselines);
        expect(sanitized[0].category_id).toBeNull();
        expect(sanitized[0]).not.toHaveProperty('preview_source_account_id');
        expect(sanitized[0].preview_destination_account_id).toBeNull();
        expect(sanitized[1]).not.toHaveProperty('category_id');
        expect(sanitized[1]).not.toHaveProperty('preview_source_account_id');
        expect(sanitized[1]).not.toHaveProperty('preview_destination_account_id');

        const nonPagedUpdates = await buildReclassifyPreviewUpdates('sess-1', false, 1, sanitized, baselines);
        expect(nonPagedUpdates).toHaveLength(2);

        const reconciled = reconcileReclassifyPreviewResponse(
            [
                { id: 10, expected_row_version: 2 },
                { id: 11, expected_row_version: 3 },
                { id: 13, expected_row_version: 4 },
                { id: 14, expected_row_version: 4 },
                { id: 15, expected_row_version: 4 },
                { id: 16 }
            ],
            [
                { id: 0, row_version: 9 },
                { id: 10, row_version: 3 },
                { id: 11, row_version: 2 },
                // 未请求的行即使携带合法版本也不得被确认。
                { id: 12, row_version: 1 },
                // 已请求但版本缺失、非整数或非正数的行同样拒绝。
                { id: 13 },
                { id: 14, row_version: 4.5 },
                { id: 15, row_version: '5' },
                // 请求缺少版本令牌的行无法核对，不确认。
                { id: 16, row_version: 7 }
            ]
        );
        expect(reconciled.confirmedPreviewIds).toEqual([10]);
        expect(reconciled.confirmedPreview).toEqual([{ id: 10, row_version: 3 }]);
        expect(reconciled.unconfirmedPreviewIds).toEqual([11, 13, 14, 15, 16]);
        expect(reconciled.rowVersionById.get(10)).toBe(3);
        expect(reconciled.rowVersionById.has(12)).toBe(false);

        // 空请求代表完整投影：仅接受具备合法正整数 row_version 的行。
        const fullProjection = reconcileReclassifyPreviewResponse([], [
            { id: 20, row_version: 2 },
            { id: 21 },
            { id: 22, row_version: 0 },
            { id: 0, row_version: 3 }
        ]);
        expect(fullProjection.confirmedPreviewIds).toEqual([20]);
        expect(fullProjection.unconfirmedPreviewIds).toEqual([]);
        expect(fullProjection.rowVersionById.get(20)).toBe(2);

        const before = new Map([
            [10, { previewId: 10, categoryLabel: 'Food', sourceAccountLabel: 'Cash', destinationAccountLabel: '' }],
            [12, { previewId: 12, categoryLabel: 'Same', sourceAccountLabel: 'Bank', destinationAccountLabel: '' }]
        ]);
        const summary = buildReclassifyDiffSummary(before, [
            { id: 10, row_version: 3 },
            { id: 12, row_version: 1 },
            { id: 99, row_version: 1 },
            { id: 0, row_version: 1 }
        ], (_preview: any, id: number) => id === 10
            ? { previewId: 10, categoryLabel: 'Dining', sourceAccountLabel: 'Wallet', destinationAccountLabel: 'Savings' }
            : { previewId: 12, categoryLabel: 'Same', sourceAccountLabel: 'Bank', destinationAccountLabel: '' });
        expect(summary).toEqual({
            totalConfirmed: 4,
            changedRowCount: 1,
            categoryChangedCount: 1,
            accountChangedCount: 1,
            entries: [{
                previewId: 10,
                categoryChange: { before: 'Food', after: 'Dining' },
                sourceAccountChange: { before: 'Cash', after: 'Wallet' },
                destinationAccountChange: { before: '', after: 'Savings' }
            }]
        });
    });

    test('server-paged reclassify diff summary reports category and account changes on unvisited pages', async () => {
        const visited = createTransaction(91, { selected: false });
        (visited as ImportTransaction & { _rowVersion?: number })._rowVersion = 3;
        mockGetImportPreviewPage.mockResolvedValueOnce({
            data: {
                result: {
                    preview: [
                        { id: 91, row_version: 3 },
                        {
                            id: 92,
                            row_version: 4,
                            preview_main_category: 'Old Main',
                            preview_sub_category: 'Old Sub',
                            preview_source_account_id: 'wallet',
                            preview_destination_account_id: null
                        }
                    ]
                }
            }
        });
        mockReclassifyImportPreview.mockResolvedValueOnce({
            data: {
                result: {
                    preview: [{
                        id: 92,
                        row_version: 5,
                        preview_main_category: 'New Main',
                        preview_sub_category: 'New Sub',
                        preview_source_account_id: 'bank',
                        preview_destination_account_id: 'wallet'
                    }]
                }
            }
        });
        const { bindings, emit } = createBindings([visited], 'signal-session', true, 2);

        await bindings.reclassifySelected();

        expect(mockReclassifyImportPreview).toHaveBeenCalledWith({
            sessionId: 'signal-session',
            previewUpdates: expect.arrayContaining([{ id: 92, expected_row_version: 4 }])
        });
        expect(emit).toHaveBeenCalledWith('reclassified', [expect.objectContaining({ id: 92, row_version: 5 })], [92]);
        expect(bindings.reclassifyDiffSummary.value).toEqual({
            totalConfirmed: 1,
            changedRowCount: 1,
            categoryChangedCount: 1,
            accountChangedCount: 1,
            entries: [{
                previewId: 92,
                categoryChange: { before: 'Old Sub', after: 'New Sub' },
                sourceAccountChange: { before: 'Wallet', after: 'Bank' },
                destinationAccountChange: { before: '', after: 'Wallet' }
            }]
        });

        const { buildReclassifyPreviewUpdates } = require('@/views/desktop/transactions/import/reclassifyPreviewUpdates.ts') as any;
        const unvisitedBaselines = new Map();
        mockGetImportPreviewPage.mockResolvedValueOnce({
            data: { result: { preview: [{ id: 93, row_version: 2, preview_source_account_id: 'bank' }] } }
        });
        const collected = await buildReclassifyPreviewUpdates('sess-2', true, 2, [{ id: 94, expected_row_version: 1 }], undefined, unvisitedBaselines);
        expect(collected).toEqual([{ id: 94, expected_row_version: 1 }, { id: 93, expected_row_version: 2 }]);
        expect(unvisitedBaselines.get(93)).toEqual({ id: 93, row_version: 2, preview_source_account_id: 'bank' });
        expect(unvisitedBaselines.has(94)).toBe(false);
    });

    test('in-flight reclassify guards editors and re-entry and preserves edits made before the deferred response', async () => {
        const first = createTransaction(71);
        const second = createTransaction(72);
        (first as ImportTransaction & { _rowVersion?: number })._rowVersion = 5;
        (second as ImportTransaction & { _rowVersion?: number })._rowVersion = 6;
        const { bindings, emit } = createBindings([first, second]);
        bindings.editTransaction(first);
        expect(bindings.editingTransaction.value?._previewId).toBe(71);
        let resolveReclassify!: (value: unknown) => void;
        mockReclassifyImportPreview.mockImplementationOnce(() => new Promise(resolve => { resolveReclassify = resolve; }));

        const pending = bindings.reclassifySelected();
        await Promise.resolve();
        await Promise.resolve();

        // 发起时提交并关闭当前编辑器；在途期间禁止重新打开编辑器与重复触发。
        expect(bindings.editingTransaction.value).toBeNull();
        expect(bindings.isReclassifying.value).toBe(true);
        bindings.editTransaction(second);
        expect(bindings.editingTransaction.value).toBeNull();
        await bindings.reclassifySelected();
        expect(mockReclassifyImportPreview).toHaveBeenCalledTimes(1);

        // 绕过 UI 锁的本地编辑（例如批量操作）必须在回执后保留。
        second.comment = 'edited while reclassify is pending';
        resolveReclassify({
            data: { result: { preview: [{ id: 71, row_version: 6 }, { id: 72, row_version: 7 }] } }
        });
        await pending;

        expect(emit).toHaveBeenCalledWith('reclassified', [{ id: 71, row_version: 6 }], [71]);
        expect((first as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(6);
        expect((second as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(7);
        expect(second.comment).toBe('edited while reclassify is pending');
        expect(bindings.isReclassifying.value).toBe(false);
        bindings.editTransaction(second);
        expect(bindings.editingTransaction.value?._previewId).toBe(72);

        // 全部确认行都在在途期间被改动时，不丢弃草稿也不发出替换，但同步服务端递增后的 _rowVersion。
        bindings.editTransaction(second);
        let resolveOnlyEdited!: (value: unknown) => void;
        mockReclassifyImportPreview.mockImplementationOnce(() => new Promise(resolve => { resolveOnlyEdited = resolve; }));
        emit.mockClear();
        const onlyEdited = bindings.reclassifySelected();
        await Promise.resolve();
        await Promise.resolve();
        first.comment = 'second in-flight edit';
        resolveOnlyEdited({ data: { result: { preview: [{ id: 71, row_version: 7 }] } } });
        await onlyEdited;
        expect(emit).not.toHaveBeenCalled();
        expect(first.comment).toBe('second in-flight edit');
        expect((first as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(7);
        expect(mockShowMessage).toHaveBeenLastCalledWith('No transactions updated');
    });

    test('server-paged in-flight reclassify keeps drafts edited after dispatch and drops untouched acknowledged drafts', async () => {
        const edited = createTransaction(73);
        const untouched = createTransaction(74);
        (edited as ImportTransaction & { _rowVersion?: number })._rowVersion = 2;
        (untouched as ImportTransaction & { _rowVersion?: number })._rowVersion = 3;
        const { bindings, emit } = createBindings([edited, untouched], 'signal-session', true, 2);
        bindings.serverPagedDrafts.value = new Map([[73, edited], [74, untouched]]);
        bindings.serverPagedDraftBaselines.value = new Map([
            [73, bindings.captureImportPreviewEditableDraftState(edited)],
            [74, bindings.captureImportPreviewEditableDraftState(untouched)]
        ]);
        let resolveReclassify!: (value: unknown) => void;
        mockReclassifyImportPreview.mockImplementationOnce(() => new Promise(resolve => { resolveReclassify = resolve; }));

        const pending = bindings.reclassifySelected();
        await Promise.resolve();
        await Promise.resolve();
        expect(mockReclassifyImportPreview).toHaveBeenCalledTimes(1);

        edited.comment = 'draft edited during flight';
        bindings.onTransactionDataDraftChange(edited);
        resolveReclassify({
            data: { result: { preview: [{ id: 73, row_version: 3 }, { id: 74, row_version: 4 }] } }
        });
        await pending;

        expect(bindings.serverPagedDrafts.value.get(73)?.comment).toBe('draft edited during flight');
        expect(bindings.serverPagedDraftBaselines.value.has(73)).toBe(true);
        expect(bindings.serverPagedDrafts.value.has(74)).toBe(false);
        expect(bindings.serverPagedDraftBaselines.value.has(74)).toBe(false);
        expect((edited as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(3);
        expect((bindings.serverPagedDrafts.value.get(73) as (ImportTransaction & { _rowVersion?: number }) | undefined)?._rowVersion).toBe(3);
        expect((untouched as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(4);
        expect(emit).toHaveBeenCalledWith('reclassified', [{ id: 74, row_version: 4 }], [74]);
    });

    test('in-flight reclassify locks selection, annotation, management dialogs, and pagination and refreshes when confirmedPreview is non-empty with empty settled', async () => {
        const row = createTransaction(75);
        row.categoryId = '';
        row.originalCategoryName = '';
        (row as ImportTransaction & { _rowVersion?: number })._rowVersion = 4;
        const { bindings, emit } = createBindings([row], 'signal-session', true, 25);
        bindings.serverPagedDrafts.value = new Map([[75, row]]);
        bindings.serverPagedDraftBaselines.value = new Map([[75, bindings.captureImportPreviewEditableDraftState(row)]]);

        let resolveReclassify!: (value: unknown) => void;
        mockReclassifyImportPreview.mockImplementationOnce(() => new Promise(resolve => { resolveReclassify = resolve; }));
        mockGetImportPreviewPage.mockResolvedValueOnce({ data: { result: { preview: [] } } });
        emit.mockClear();

        const pending = bindings.reclassifySelected();
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();

        expect(bindings.isReclassifying.value).toBe(true);
        expect(bindings.selectionInteractionBusy.value).toBe(true);
        expect(bindings.canImport.value).toBe(false);

        // Selection actions, annotation dialog, manage category/account dialogs, and pagination are all blocked while in flight.
        await bindings.selectNone();
        bindings.selectNoneInThisPage();
        bindings.updateTransactionSelection(row, false);
        expect(row.selected).toBe(true);
        bindings.openAnnotationDialog();
        expect(bindings.showAnnotationDialog.value).toBe(false);
        bindings.openCategoryManagement();
        expect(bindings.showCategorySelectDialog.value).toBe(false);
        bindings.openAccountManagement();
        expect(bindings.showAccountSelectDialog.value).toBe(false);
        bindings.updatePreviewTablePage(2);
        bindings.updatePreviewTablePageSize(50);
        expect(bindings.currentPage.value).toBe(1);
        expect(bindings.countPerPage.value).toBe(10);
        expect(emit).not.toHaveBeenCalled();

        // Concurrent edit makes settled empty while confirmedPreview is non-empty -> refresh still triggers without dropping local edits.
        row.comment = 'edited during flight on only confirmed row';
        bindings.onTransactionDataDraftChange(row);
        resolveReclassify({ data: { result: { preview: [{ id: 75, row_version: 5 }] } } });
        await pending;

        expect(bindings.isReclassifying.value).toBe(false);
        expect(bindings.selectionInteractionBusy.value).toBe(false);
        expect(row.comment).toBe('edited during flight on only confirmed row');
        expect((row as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(5);
        expect(bindings.serverPagedDrafts.value.get(75)?.comment).toBe('edited during flight on only confirmed row');
        expect((bindings.serverPagedDrafts.value.get(75) as (ImportTransaction & { _rowVersion?: number }) | undefined)?._rowVersion).toBe(5);
        expect(bindings.serverPagedDraftBaselines.value.has(75)).toBe(true);
        expect(emit).toHaveBeenCalledWith('requestPage', 1, 10, expect.objectContaining({ replaceActive: true }));
        expect(mockShowMessage).toHaveBeenLastCalledWith('No transactions updated');
    });

    test('in-flight reclassify blocks signal decisions and sort/filter dispatches while keeping forced post-reclassify refresh working', async () => {
        mockUseImportCheckDataMenus.mockReturnValueOnce({
            filterMenus: [{
                title: 'Signals',
                items: [
                    { title: 'All' },
                    { title: 'Category', items: [{ title: 'Cafe' }] }
                ]
            }],
            toolMenus: []
        });
        const row = createTransaction(77, {
            matching: {
                transfer: { review_status: 'pending', reviewed_type: '', suppressed: false },
                learning: { rule_id: 9, review_status: 'pending', source: 'rule' },
                llm: { review_status: 'pending', recommended_category: 'Food' }
            }
        });
        row.recurringTemplateId = '5';
        (row as ImportTransaction & { _rowVersion?: number })._rowVersion = 3;
        const { bindings, emit } = createBindings([row], 'signal-session', true, 25);
        bindings.serverPagedDrafts.value = new Map([[77, row]]);
        bindings.serverPagedDraftBaselines.value = new Map([[77, bindings.captureImportPreviewEditableDraftState(row)]]);

        expect(bindings.isImportTransactionColumnSortable('time')).toBe(true);
        expect(bindings.filterMenus.value[0].items[0].disabled).toBeUndefined();

        let resolveReclassify!: (value: unknown) => void;
        mockReclassifyImportPreview.mockImplementationOnce(() => new Promise(resolve => { resolveReclassify = resolve; }));
        mockGetImportPreviewPage.mockResolvedValueOnce({ data: { result: { preview: [] } } });
        emit.mockClear();

        const pending = bindings.reclassifySelected();
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();

        expect(bindings.isReclassifying.value).toBe(true);
        expect(bindings.isPreviewMatchingDecisionBusy(77)).toBe(true);
        expect(bindings.isPreviewMatchingDecisionBusy(null)).toBe(true);
        expect(bindings.isImportTransactionColumnSortable('time')).toBe(false);
        expect(bindings.filterMenus.value[0].items[0].disabled).toBe(true);
        expect(bindings.filterMenus.value[0].items[1].disabled).toBe(true);
        expect(bindings.filterMenus.value[0].items[1].items[0].disabled).toBe(true);

        // (a) Transfer/learning/LLM/recurring decision actions are blocked and do not call services.
        await bindings.reviewTransferSuggestion(row, 'accept');
        await bindings.reviewLearningSuggestion(row, 'accept');
        await bindings.reviewLLMRecommendation(row, 'accept');
        await bindings.clearRecurringMatch(row);
        await bindings.openRecurringCandidateDialog(row);
        expect(mockReviewImportTransferDecision).not.toHaveBeenCalled();
        expect(mockAcceptMatchingCandidate).not.toHaveBeenCalled();
        expect(mockRejectMatchingCandidate).not.toHaveBeenCalled();
        expect(mockClearMatchingCandidate).not.toHaveBeenCalled();
        expect(mockUpdateImportPreviewItem).not.toHaveBeenCalled();
        expect(mockLlmPreviewRecommendAccept).not.toHaveBeenCalled();
        expect(mockLlmPreviewRecommendReject).not.toHaveBeenCalled();
        expect(mockUpdateImportPreviewRecurringMatch).not.toHaveBeenCalled();
        expect(mockGetImportPreviewRecurringCandidates).not.toHaveBeenCalled();
        expect(bindings.showRecurringCandidateDialog.value).toBe(false);

        // (b) Sort, filter, custom date filter, and non-forced server page requests do not dispatch while in flight.
        bindings.updatePreviewTableSort([{ key: 'time', order: 'desc' }]);
        expect(bindings.tableSortBy.value).toEqual([]);
        bindings.filters.value.signal = 'learning';
        await nextTick();
        bindings.changeCustomDateFilter(100, 200);
        expect(bindings.filters.value.minDatetime).toBeNull();
        bindings.emitServerPagedRequest(2, 10);
        expect(emit).not.toHaveBeenCalled();

        // (c) Forced post-reclassify refresh still runs cleanly before isReclassifying clears.
        row.comment = 'in-flight edit keeps settled empty';
        bindings.onTransactionDataDraftChange(row);
        resolveReclassify({ data: { result: { preview: [{ id: 77, row_version: 4 }] } } });
        await pending;

        expect(bindings.isReclassifying.value).toBe(false);
        expect(bindings.isPreviewMatchingDecisionBusy(77)).toBe(false);
        expect(bindings.isImportTransactionColumnSortable('time')).toBe(true);
        expect(bindings.filterMenus.value[0].items[0].disabled).toBeUndefined();
        expect(emit).toHaveBeenCalledTimes(1);
        expect(emit).toHaveBeenCalledWith('requestPage', 1, 10, expect.objectContaining({ replaceActive: true }));

        // Once reclassify settles, sort and filter dispatches work again.
        emit.mockClear();
        bindings.updatePreviewTableSort([{ key: 'time', order: 'desc' }]);
        expect(emit).toHaveBeenCalledWith('requestPage', 1, 10, expect.objectContaining({
            sortBy: 'time',
            sortDirection: 'desc'
        }));
        emit.mockClear();
        bindings.filters.value.annotation = 'needs-review';
        await nextTick();
        expect(emit).toHaveBeenCalledWith('requestPage', 1, 10, expect.objectContaining({
            filters: expect.objectContaining({ annotation: 'needs-review' })
        }));
        emit.mockClear();
        bindings.changeCustomDateFilter(100, 200);
        await nextTick();
        expect(bindings.filters.value.minDatetime).toBe(100);
        expect(bindings.filters.value.maxDatetime).toBe(200);
        expect(emit).toHaveBeenCalledWith('requestPage', 1, 10, expect.objectContaining({
            filters: expect.objectContaining({ minDatetime: expect.any(String), maxDatetime: expect.any(String) })
        }));
    });

    test('reclassify diff summary reports 0 entries for unchanged raw account names and unresolved categories', async () => {
        const unchanged = createTransaction(76);
        unchanged.categoryId = '';
        unchanged.actualCategoryName = '';
        unchanged.originalCategoryName = '午餐';
        unchanged.sourceAccountId = '';
        unchanged.originalSourceAccountName = '招商银行';
        unchanged.destinationAccountId = '';
        unchanged.originalDestinationAccountName = '77';
        (unchanged as ImportTransaction & { _rowVersion?: number })._rowVersion = 2;
        const { bindings } = createBindings([unchanged]);
        mockReclassifyImportPreview.mockResolvedValueOnce({
            data: {
                result: {
                    preview: [{
                        id: 76,
                        row_version: 3,
                        preview_main_category: '餐饮',
                        preview_sub_category: '午餐',
                        preview_source_account_id: '招商银行',
                        preview_destination_account_id: 77
                    }]
                }
            }
        });

        await bindings.reclassifySelected();

        expect(bindings.reclassifyDiffSummary.value).toEqual({
            totalConfirmed: 1,
            changedRowCount: 0,
            categoryChangedCount: 0,
            accountChangedCount: 0,
            entries: []
        });

        const {
            normalizeReclassifyCategoryLabel,
            resolveReclassifyAccountLabel,
            resolveReclassifyCategoryLabel
        } = require('@/views/desktop/transactions/import/reclassifyPreviewUpdates.ts') as any;
        const accounts = { '10': { name: 'Cash' } };
        expect(resolveReclassifyAccountLabel('10', accounts)).toBe('Cash');
        expect(resolveReclassifyAccountLabel('', accounts, '10')).toBe('Cash');
        expect(resolveReclassifyAccountLabel('招商银行', accounts)).toBe('招商银行');
        expect(resolveReclassifyAccountLabel('', accounts, '招商银行')).toBe('招商银行');
        expect(resolveReclassifyAccountLabel('77', accounts, '77')).toBe('#77');
        expect(resolveReclassifyAccountLabel('77', accounts, 'Card 77')).toBe('Card 77');
        expect(resolveReclassifyAccountLabel('', accounts, '77')).toBe('#77');
        expect(resolveReclassifyAccountLabel('0', accounts, '0')).toBe('');
        expect(normalizeReclassifyCategoryLabel('餐饮 / 午餐')).toBe('午餐');
        expect(normalizeReclassifyCategoryLabel(' / ')).toBe('');
        expect(normalizeReclassifyCategoryLabel('')).toBe('');
        expect(resolveReclassifyCategoryLabel({ displayCategory: 'Cafe' })).toBe('Cafe');
        expect(resolveReclassifyCategoryLabel({ previewMainCategory: '餐饮', previewSubCategory: '午餐' })).toBe('午餐');
        expect(resolveReclassifyCategoryLabel({ previewMainCategory: '餐饮' })).toBe('餐饮');
        expect(resolveReclassifyCategoryLabel({ rawCategoryId: 999 })).toBe('999');
        expect(resolveReclassifyCategoryLabel({ rawCategoryId: 0 })).toBe('');
    });

    test('LLM bulk recommendation guards empty state and uses all-matching when no rows are selected', async () => {
        const selected = createTransaction(71);
        (selected as ImportTransaction & { _rowVersion?: number })._rowVersion = 11;
        const noSession = createBindings([selected], '').bindings;
        await noSession.applyLLMPreviewRecommendations();
        expect(mockLlmPreviewRecommend).not.toHaveBeenCalled();
        expect(mockShowMessage).toHaveBeenCalledWith('No session ID available');

        const busy = createBindings([selected]).bindings;
        busy.llmPreviewRecommending.value = true;
        await busy.applyLLMPreviewRecommendations();
        expect(mockLlmPreviewRecommend).not.toHaveBeenCalled();

        const empty = createBindings([]).bindings;
        await empty.applyLLMPreviewRecommendations();
        expect(mockLlmPreviewRecommend).not.toHaveBeenCalled();
        expect(mockShowMessage).toHaveBeenCalledWith('No preview rows available for LLM recommendation');

        mockLlmPreviewRecommend.mockResolvedValueOnce({ data: { result: { suggestions: [] } } });
        const unselected = createBindings([createTransaction(72, { selected: false })]).bindings;
        await unselected.applyLLMPreviewRecommendations();
        expect(mockLlmPreviewRecommend).toHaveBeenLastCalledWith(expect.objectContaining({
            sessionId: 'signal-session',
            previewUpdates: [],
            actionScope: expect.objectContaining({
                kind: 'all_matching',
                filter_hash: expect.stringMatching(/^fnv1a32:/)
            })
        }));
        expect(mockShowMessage).toHaveBeenCalledWith('LLM preview recommendation completed, but no suggestions were generated');
        expect(unselected.llmPreviewRecommending.value).toBe(false);

        mockLlmPreviewRecommend.mockResolvedValueOnce({
            data: { result: { suggestions: [{ preview_id: 71, matching: { llm: { review_status: 'pending', reason: 'fresh model' } } }] } }
        });
        const success = createBindings([selected]).bindings;
        await success.applyLLMPreviewRecommendations();
        expect(mockLlmPreviewRecommend).toHaveBeenCalledWith(expect.objectContaining({
            sessionId: 'signal-session',
            previewUpdates: [expect.objectContaining({
                id: 71,
                expected_row_version: 11
            })],
            actionScope: expect.objectContaining({
                kind: 'selected',
                selection_hash: expect.stringMatching(/^fnv1a32:/)
            })
        }));
        expect(selected.matching?.llm?.reason).toBe('fresh model');
        expect(mockGetLLMMemoryEvents).toHaveBeenCalledWith({ session_id: 'signal-session', limit: 500 });
        expect(mockShowMessage).toHaveBeenCalledWith(expect.stringContaining('LLM preview recommendation updated'));
        expect(success.llmPreviewRecommending.value).toBe(false);

        mockLlmPreviewRecommend.mockResolvedValueOnce({ data: { result: { suggestions: [] } } });
        await createBindings([selected]).bindings.applyLLMPreviewRecommendations();
        expect(mockShowMessage).toHaveBeenCalledWith('LLM preview recommendation completed, but no suggestions were generated');

        mockLlmPreviewRecommend.mockRejectedValueOnce(new Error('model unavailable'));
        const failure = createBindings([selected]).bindings;
        await failure.applyLLMPreviewRecommendations();
        expect(mockShowMessage).toHaveBeenCalledWith('model unavailable');
        expect(failure.llmPreviewRecommending.value).toBe(false);
    });

    test('LLM analysis guards empty state and analyzes all matching rows when no rows are selected', async () => {
        const selected = createTransaction(81);
        (selected as ImportTransaction & { _rowVersion?: number })._rowVersion = 12;
        const noSession = createBindings([selected], '').bindings;
        await noSession.analyzeSelectedPreviewWithLLM();
        expect(mockAnalyzeLLMTransactions).not.toHaveBeenCalled();

        const busy = createBindings([selected]).bindings;
        busy.llmSessionAnalyzing.value = true;
        await busy.analyzeSelectedPreviewWithLLM();
        expect(mockAnalyzeLLMTransactions).not.toHaveBeenCalled();

        const empty = createBindings([]).bindings;
        await empty.analyzeSelectedPreviewWithLLM();
        expect(mockAnalyzeLLMTransactions).not.toHaveBeenCalled();
        expect(mockShowMessage).toHaveBeenCalledWith('No preview rows available for LLM analysis');
        expect(empty.llmSessionAnalyzing.value).toBe(false);

        mockAnalyzeLLMTransactions.mockResolvedValueOnce({ data: { result: { candidates_created: 0 } } });
        const unselected = createBindings([createTransaction(82, { selected: false })]).bindings;
        await unselected.analyzeSelectedPreviewWithLLM();
        expect(mockAnalyzeLLMTransactions).toHaveBeenLastCalledWith(expect.objectContaining({
            sessionId: 'signal-session',
            previewUpdates: [],
            actionScope: expect.objectContaining({ kind: 'all_matching' })
        }));
        expect(mockShowMessage).toHaveBeenCalledWith(expect.stringContaining('no candidate rules'));

        mockAnalyzeLLMTransactions.mockResolvedValueOnce({ data: { result: { candidates_created: 2 } } });
        const created = createBindings([selected]).bindings;
        await created.analyzeSelectedPreviewWithLLM();
        expect(mockAnalyzeLLMTransactions).toHaveBeenCalledWith(expect.objectContaining({
            sessionId: 'signal-session',
            previewUpdates: [expect.objectContaining({
                id: 81,
                expected_row_version: 12
            })],
            actionScope: expect.objectContaining({ kind: 'selected' })
        }));
        expect(mockShowMessage).toHaveBeenCalledWith(expect.stringContaining('created'));
        expect(created.llmSessionAnalyzing.value).toBe(false);

        mockAnalyzeLLMTransactions.mockResolvedValueOnce({ data: { result: { candidates_created: 0 } } });
        await createBindings([selected]).bindings.analyzeSelectedPreviewWithLLM();
        expect(mockShowMessage).toHaveBeenCalledWith(expect.stringContaining('no candidate rules'));

        mockAnalyzeLLMTransactions.mockRejectedValueOnce({ response: { status: 409, data: { code: 'stale_preview' } } });
        const failed = createBindings([selected]).bindings;
        await failed.analyzeSelectedPreviewWithLLM();
        expect(mockShowMessage).toHaveBeenCalledWith(expect.any(String));
        expect(mockLoggerError).toHaveBeenCalledWith(expect.stringContaining('code=stale_preview'));
        expect(failed.llmSessionAnalyzing.value).toBe(false);
    });

    test('long-term learning guards empty state and uses explicit selected promotion after scoped suggestions', async () => {
        const selected = createTransaction(91);
        (selected as ImportTransaction & { _rowVersion?: number })._rowVersion = 13;
        await createBindings([selected], '').bindings.promoteSelectedToLongTermLearning();
        expect(mockGetImportLearningSuggestions).not.toHaveBeenCalled();

        await createBindings([]).bindings.promoteSelectedToLongTermLearning();
        expect(mockGetImportLearningSuggestions).not.toHaveBeenCalled();
        expect(mockShowMessage).toHaveBeenCalledWith('No preview rows available for learning');

        mockGetImportLearningSuggestions.mockResolvedValueOnce({ data: { result: { suggestions: [] } } });
        await createBindings([createTransaction(92, { selected: false })]).bindings.promoteSelectedToLongTermLearning();
        expect(mockGetImportLearningSuggestions).toHaveBeenLastCalledWith(expect.objectContaining({
            sessionId: 'signal-session',
            previewUpdates: [],
            actionScope: expect.objectContaining({ kind: 'all_matching' })
        }));

        mockGetImportLearningSuggestions.mockResolvedValueOnce({ data: { result: { suggestions: [] } } });
        await createBindings([selected]).bindings.promoteSelectedToLongTermLearning();
        expect(mockShowMessage).toHaveBeenCalledWith('No learning suggestions available for the selected preview rows');

        mockGetImportLearningSuggestions.mockResolvedValueOnce({ data: { result: { suggestions: [{ preview_id: 91 }] } } });
        const cancelled = createBindings([selected]).bindings;
        cancelled.importLearningSuggestionDialog.value = { open: jest.fn(async () => ({ previewIds: [] as number[] })) };
        await cancelled.promoteSelectedToLongTermLearning();
        expect(mockPromoteImportLearning).not.toHaveBeenCalled();

        mockGetImportLearningSuggestions.mockResolvedValueOnce({ data: { result: { suggestions: [{ preview_id: 91 }] } } });
        mockPromoteImportLearning.mockResolvedValueOnce({ data: { result: { rules_total: 3 } } });
        const success = createBindings([selected]).bindings;
        success.importLearningSuggestionDialog.value = { open: jest.fn(async () => ({ previewIds: [91] })) };
        await success.promoteSelectedToLongTermLearning();
        expect(mockGetImportLearningSuggestions).toHaveBeenCalledWith(expect.objectContaining({
            sessionId: 'signal-session',
            previewUpdates: [expect.objectContaining({
                id: 91,
                expected_row_version: 13
            })],
            actionScope: expect.objectContaining({ kind: 'selected' })
        }));
        expect(mockPromoteImportLearning).toHaveBeenCalledWith({
            sessionId: 'signal-session',
            actionScope: { kind: 'explicit_selected', preview_ids: [91] }
        });
        expect(mockShowMessage).toHaveBeenCalledWith(expect.stringContaining('Long-term learning saved'));

        mockGetImportLearningSuggestions.mockRejectedValueOnce(new Error('learning unavailable'));
        await createBindings([selected]).bindings.promoteSelectedToLongTermLearning();
        expect(mockShowMessage).toHaveBeenCalledWith('Promote failed: Error: learning unavailable');
    });

    test('action preflush row conflict rebases only the conflicted row and preserves other drafts', async () => {
        const conflicted = createTransaction(101);
        const untouched = createTransaction(102);
        conflicted.comment = 'local conflicted draft';
        untouched.comment = 'local untouched draft';
        (conflicted as ImportTransaction & { _rowVersion?: number })._rowVersion = 3;
        (untouched as ImportTransaction & { _rowVersion?: number })._rowVersion = 4;
        const error = new Error('row changed');
        mockLlmPreviewRecommend.mockRejectedValueOnce(error);
        mockGetImportPreviewRowVersionConflict.mockReturnValueOnce({
            expected_row_version: 3,
            actual_row_version: 5,
            previewItem: {
                id: 101,
                row_version: 5,
                preview_type: '支出',
                category_id: 8,
                preview_source_account_id: null,
                preview_destination_account_id: null,
                preview_amount_cents: 1_101,
                preview_destination_amount_cents: 0,
                preview_counterparty: 'server merchant',
                preview_payment_method: 'server payment',
                preview_description: 'server conflicted row',
                preview_selected: true,
                matching: {}
            }
        });

        const { bindings } = createBindings([conflicted, untouched], 'signal-session', true);
        await bindings.applyLLMPreviewRecommendations();

        expect(mockLlmPreviewRecommend).toHaveBeenCalledTimes(1);
        expect(conflicted.comment).toBe('server conflicted row');
        expect((conflicted as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(5);
        expect(untouched.comment).toBe('local untouched draft');
        expect((untouched as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(4);
        expect(bindings.serverPagedDrafts.value.get(102)?.comment).toBe('local untouched draft');
    });

    test('action preflush selection conflict rebases authoritative target rows without retrying', async () => {
        const selected = createTransaction(111);
        selected.comment = 'local selection draft';
        (selected as ImportTransaction & { _rowVersion?: number })._rowVersion = 6;
        const error = new Error('selection changed');
        mockGetImportLearningSuggestions.mockRejectedValueOnce(error);
        mockGetImportPreviewSelectionConflict.mockReturnValueOnce({
            expected_selection_hash: 'fnv1a32:11111111',
            actual_selection_hash: 'fnv1a32:22222222',
            metadata: {
                counts: { total: 1, selected: 1, selected_total: 1 },
                selection_hash: 'fnv1a32:22222222'
            },
            previewItems: [{
                id: 111,
                row_version: 7,
                preview_type: '支出',
                category_id: 8,
                preview_source_account_id: null,
                preview_destination_account_id: null,
                preview_amount_cents: 1_111,
                preview_destination_amount_cents: 0,
                preview_counterparty: 'server selection merchant',
                preview_payment_method: 'server selection payment',
                preview_description: 'server selection row',
                preview_selected: true,
                matching: {}
            }]
        });

        await createBindings([selected]).bindings.promoteSelectedToLongTermLearning();

        expect(mockGetImportLearningSuggestions).toHaveBeenCalledTimes(1);
        expect(mockPromoteImportLearning).not.toHaveBeenCalled();
        expect(selected.comment).toBe('server selection row');
        expect((selected as ImportTransaction & { _rowVersion?: number })._rowVersion).toBe(7);
    });
});
