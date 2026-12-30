import { beforeEach, describe, expect, jest, test } from '@jest/globals';

const mockLlmPreviewRecommendAccept = jest.fn<(...args: Array<unknown>) => Promise<any>>();
const mockGetLLMMemoryEvents = jest.fn<(...args: Array<unknown>) => Promise<any>>();

jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({
        tt: (key: string) => key,
        getCurrentNumeralSystemType: () => ({ formatNumber: (value: number) => String(value) }),
        formatUnixTimeToLongDateTime: (value: unknown) => String(value ?? ''),
        formatAmountToLocalizedNumeralsWithCurrency: (value: unknown) => String(value ?? 0),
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
        currentUserCoordinateDisplayType: 0
    })
}));
jest.mock('@/stores/account.ts', () => ({
    useAccountsStore: () => ({
        allPlainAccounts: [],
        allVisiblePlainAccounts: [],
        allAccountsMap: {},
        allAccounts: []
    })
}));
jest.mock('@/stores/transactionCategory.ts', () => ({
    useTransactionCategoriesStore: () => ({
        allTransactionCategories: {},
        allTransactionCategoriesMap: {}
    })
}));
jest.mock('@/stores/transactionTag.ts', () => ({
    useTransactionTagsStore: () => ({ allTransactionTags: [], allTransactionTagsMap: {} })
}));
jest.mock('@/lib/services.ts', () => ({
    __esModule: true,
    default: {
        getLLMMemoryEvents: mockGetLLMMemoryEvents,
        getImportPreviewRowVersionConflict: () => null,
        llmPreviewRecommendAccept: mockLlmPreviewRecommendAccept
    }
}));
jest.mock('@/lib/server_settings.ts', () => ({
    isTransactionFromAIImageRecognitionEnabled: () => false
}));
jest.mock('@/lib/userstate.ts', () => ({ getCurrentToken: () => '' }));
jest.mock('@/lib/logger.ts', () => ({
    __esModule: true,
    default: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() }
}));
jest.mock('@/views/desktop/transactions/import/check-data-tab/useImportCheckDataMenus.ts', () => ({
    useImportCheckDataMenus: () => ({ filterMenus: [], toolMenus: [] })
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
    '@/views/desktop/accounts/list/dialogs/EditDialog.vue'
]) {
    jest.mock(componentPath, () => ({
        __esModule: true,
        default: { name: 'StateWritebackStub' }
    }));
}

import { ImportTransaction } from '@/models/imported_transaction.ts';
import type { ImportPreviewStateSnapshot } from '@/models/import_preview_state.ts';
import ImportTransactionCheckDataTab from '@/views/desktop/transactions/import/tabs/ImportTransactionCheckDataTab.vue';
import { previewStateSnapshot } from '../../../../helpers/importPreviewState.ts';

const SESSION_ID = 'snapshot-writeback-session';

function createTransaction(id: number): ImportTransaction {
    const transaction = ImportTransaction.of({
        type: 3,
        categoryId: '1',
        originalCategoryName: '餐饮',
        time: 1_788_480_000,
        utcOffset: 480,
        sourceAccountId: 'wallet',
        originalSourceAccountName: '钱包',
        originalSourceAccountCurrency: 'CNY',
        tagIds: [],
        originalTagNames: [],
        sourceAmountCents: 1_234,
        comment: '午餐',
        counterparty: '测试商户',
        paymentMethod: '微信支付',
        matching: {
            parser: { id: 'wechat', tags: ['parser:wechat'] },
            llm: { review_status: 'pending', reason: '待审核候选', suggested_category_id: 7 }
        }
    } as never, id);
    transaction.previewState = previewStateSnapshot(['llm'], { llm: 'pending' });
    (transaction as ImportTransaction & { _previewId: number; _rowVersion: number })._previewId = id;
    (transaction as ImportTransaction & { _previewId: number; _rowVersion: number })._rowVersion = 5;
    return transaction;
}

function createBindings(transaction: ImportTransaction): any {
    const warnSpy = jest.spyOn(console, 'warn').mockImplementation(() => undefined);
    try {
        return (ImportTransactionCheckDataTab as any).setup({
            importTransactions: [transaction],
            sessionId: SESSION_ID,
            serverPaged: false,
            totalImportTransactionCount: 1,
            previewMetadata: null
        }, {
            emit: jest.fn(),
            expose: jest.fn()
        });
    } finally {
        warnSpy.mockRestore();
    }
}

function acceptedSnapshot(): ImportPreviewStateSnapshot {
    return previewStateSnapshot(['llm'], { llm: 'accepted' });
}

beforeEach(() => {
    jest.clearAllMocks();
    mockGetLLMMemoryEvents.mockResolvedValue({ data: { result: { events: [] } } });
});

describe('import preview signal state writeback', () => {
    test('accepting an llm recommendation flips the list signal status to accepted', async () => {
        const transaction = createTransaction(62);
        const bindings = createBindings(transaction);
        mockLlmPreviewRecommendAccept.mockResolvedValueOnce({
            data: {
                result: {
                    session_id: SESSION_ID,
                    preview_id: 62,
                    preview: {
                        id: 62,
                        row_version: 6,
                        preview_state: acceptedSnapshot()
                    },
                    matching: { llm: { review_status: 'accepted', reason: 'accepted evidence' } }
                }
            }
        });

        expect(bindings.getImportPreviewSignalViewModel(transaction).llm).toMatchObject({
            status: 'pending',
            labelKey: 'LLM Suggestion'
        });

        await bindings.reviewLLMRecommendation(transaction, 'accept');

        expect(transaction.previewState?.decisions.llm.status).toBe('accepted');
        expect(bindings.getImportPreviewSignalViewModel(transaction).llm).toMatchObject({
            status: 'accepted',
            labelKey: 'LLM Suggestion Accepted'
        });
        expect(bindings.getImportPreviewSignalViewModel(transaction).llm?.actions.map((action: any) => action.decision))
            .not.toContain('accept');
    });

    test('a transfer decision response snapshot flips the shared signal state', () => {
        const transaction = createTransaction(63);
        const bindings = createBindings(transaction);

        bindings.syncTransactionFromPreviewDecision(transaction, {
            id: 63,
            row_version: 7,
            preview_type: '支出',
            preview_category_id: '1',
            preview_source_account_id: 'wallet',
            preview_state: previewStateSnapshot(['transfer'], { transfer: 'accepted' })
        });

        expect(transaction.previewState?.decisions.transfer.status).toBe('accepted');
        expect(bindings.getImportPreviewSignalViewModel(transaction).transferSuggestion).toMatchObject({
            status: 'accepted',
            labelKey: 'Transfer Suggestion Accepted'
        });
    });
});
