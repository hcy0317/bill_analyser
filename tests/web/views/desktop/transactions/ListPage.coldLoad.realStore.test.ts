import { afterEach, beforeEach, describe, expect, jest, test } from '@jest/globals';
import { createPinia, setActivePinia } from 'pinia';

jest.mock('vue', () => {
    const actual = jest.requireActual('vue') as typeof import('../../../../../src/web/node_modules/vue');
    return {
        ...actual,
        onBeforeUnmount: actual.onScopeDispose,
        useTemplateRef: () => actual.ref(null)
    };
});

const { effectScope, ref } = jest.requireActual('vue') as typeof import('../../../../../src/web/node_modules/vue');

import { AccountCategory, AccountType } from '@/core/account.ts';
import { CategoryType } from '@/core/category.ts';
import { DateRange } from '@/core/datetime.ts';
import { TransactionType } from '@/core/transaction.ts';
import type { AccountInfoResponse } from '@/models/account.ts';
import type { TransactionCategoryInfoResponse } from '@/models/transaction_category.ts';
import type { TransactionInfoPageWrapperResponse, TransactionInfoResponse } from '@/models/transaction.ts';
import { useAccountsStore } from '@/stores/account.ts';
import { useSettingsStore } from '@/stores/setting.ts';
import { useTransactionCategoriesStore } from '@/stores/transactionCategory.ts';
import { useTransactionsStore } from '@/stores/transaction.ts';
import { TransactionListPageType } from '@/views/base/transactions/TransactionListPageBase.ts';

const memStore = new Map<string, string>();
(globalThis as unknown as { localStorage: Storage }).localStorage = {
    getItem: (key: string) => memStore.get(key) ?? null,
    setItem: (key: string, value: string) => { memStore.set(key, value); },
    removeItem: (key: string) => { memStore.delete(key); },
    clear: () => { memStore.clear(); },
    key: (index: number) => Array.from(memStore.keys())[index] ?? null,
    get length() { return memStore.size; }
} as unknown as Storage;
(globalThis as unknown as { window: { location: { pathname: string; origin: string } } }).window = {
    location: { pathname: '/', origin: 'http://localhost' }
};

type ApiResponse<T> = {
    data: {
        success: boolean;
        result: T;
    };
};

function createDeferred<T>() {
    let resolve!: (value: T) => void;
    let reject!: (reason?: unknown) => void;
    const promise = new Promise<T>((res, rej) => {
        resolve = res;
        reject = rej;
    });
    return { promise, resolve, reject };
}

const mockGetAllAccounts = jest.fn<() => Promise<ApiResponse<AccountInfoResponse[]>>>();
const mockGetAllTransactionCategories = jest.fn<() => Promise<ApiResponse<Record<number, TransactionCategoryInfoResponse[]>>>>();
const mockGetAllTransactionTags = jest.fn<() => Promise<ApiResponse<unknown[]>>>();
const mockGetAllTransactionTemplates = jest.fn<() => Promise<ApiResponse<unknown[]>>>();
const mockGetTransactions = jest.fn<(req: Record<string, unknown>) => Promise<ApiResponse<TransactionInfoPageWrapperResponse>>>();
const mockGetAllTransactionsByMonth = jest.fn<(req: Record<string, unknown>) => Promise<ApiResponse<TransactionInfoPageWrapperResponse>>>();

jest.mock('@/lib/services.ts', () => ({
    __esModule: true,
    default: {
        getAllAccounts: () => mockGetAllAccounts(),
        getAllTransactionCategories: () => mockGetAllTransactionCategories(),
        getAllTransactionTags: () => mockGetAllTransactionTags(),
        getAllTransactionTemplates: () => mockGetAllTransactionTemplates(),
        getTransactions: (req: Record<string, unknown>) => mockGetTransactions(req),
        getAllTransactionsByMonth: (req: Record<string, unknown>) => mockGetAllTransactionsByMonth(req)
    }
}));

const mockRouteCallbacks: Array<(to: { query?: Record<string, string> }) => void> = [];
const mockRouter = {
    push: jest.fn((target: string) => {
        const queryIndex = target.indexOf('?');
        const query: Record<string, string> = {};
        if (queryIndex >= 0) {
            const params = new URLSearchParams(target.slice(queryIndex + 1));
            params.forEach((value, key) => { query[key] = value; });
        }
        return Promise.resolve().then(() => {
            mockRouteCallbacks.forEach(cb => cb({ query }));
        });
    })
};

jest.mock('vue-router', () => ({
    useRouter: () => mockRouter,
    onBeforeRouteUpdate: (callback: (to: { query?: Record<string, string> }) => void) => {
        mockRouteCallbacks.push(callback);
    }
}));

jest.mock('vuetify', () => ({
    useDisplay: () => ({ mdAndUp: ref(true) }),
    useTheme: () => ({ global: { name: ref('light') } })
}));
jest.mock('vuetify/components/VMenu', () => ({ VMenu: { name: 'VMenu' } }));
jest.mock('@/lib/vue_external_template.ts', () => ({ useExternalTemplateBindings: jest.fn() }));
jest.mock('@/lib/logger.ts', () => ({
    __esModule: true,
    default: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() }
}));
jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({
        t: (key: string) => key,
        tt: (key: string) => key,
        ti: (key: string) => key,
        te: () => false,
        getLocale: () => 'en',
        setLocale: () => undefined,
        getCurrentLanguageInfo: () => ({ name: 'en', alternativeLanguageTag: 'en' }),
        getCurrentLanguageDisplayName: () => 'English',
        getCurrentLanguageTag: () => 'en',
        getAllDateRanges: () => [],
        getAllRecentMonthDateRanges: () => [],
        getAllTransactionTagFilterTypes: () => [],
        getWeekdayLongName: () => 'Mon',
        getCurrentNumeralSystemType: () => ({ replaceWesternArabicDigitsToLocalizedDigits: (v: string) => v }),
        formatUnixTimeToShortTime: () => '12:00',
        formatUnixTimeToLongDate: () => '2026-07-15',
        formatUnixTimeToGregorianLikeLongYearMonth: () => '2026-07',
        formatAmountToLocalizedNumeralsWithCurrency: (v: number) => String(v)
    })
}));
jest.mock('@mdi/js', () => new Proxy({}, { get: (_target, key) => String(key) }));

for (const componentPath of [
    '@/components/desktop/PaginationButtons.vue',
    '@/components/desktop/ConfirmDialog.vue',
    '@/components/desktop/SnackBar.vue',
    '@/views/desktop/transactions/list/dialogs/EditDialog.vue',
    '@/views/desktop/transactions/list/dialogs/BatchManualEntryDialog.vue',
    '@/views/desktop/transactions/list/dialogs/AIImageRecognitionDialog.vue',
    '@/views/desktop/transactions/import/ImportDialog.vue',
    '@/views/desktop/common/cards/AccountFilterSettingsCard.vue',
    '@/views/desktop/common/cards/CategoryFilterSettingsCard.vue',
    '@/views/desktop/common/cards/TransactionTagFilterSettingsCard.vue'
]) {
    jest.mock(componentPath, () => ({ __esModule: true, default: { name: 'RealStoreListPageStub' } }));
}

import ListPage from '@/views/desktop/transactions/ListPage.vue';

function makeAccountsPayload(): AccountInfoResponse[] {
    return [
        {
            id: 'acc-cash',
            name: '现金账户',
            parentId: '0',
            category: AccountCategory.Cash.type,
            type: AccountType.SingleAccount.type,
            icon: '1',
            color: '000000',
            currency: 'CNY',
            balanceCents: 100000,
            comment: '',
            displayOrder: 1,
            hidden: false
        },
        {
            id: 'parent-1',
            name: '主卡组',
            parentId: '0',
            category: AccountCategory.CheckingAccount.type,
            type: AccountType.MultiSubAccounts.type,
            icon: '2',
            color: '000000',
            currency: 'CNY',
            balanceCents: 0,
            comment: '',
            displayOrder: 2,
            hidden: false,
            subAccounts: [
                {
                    id: 'sub-1',
                    name: '储蓄卡A',
                    parentId: 'parent-1',
                    category: AccountCategory.CheckingAccount.type,
                    type: AccountType.SingleAccount.type,
                    icon: '2',
                    color: '000000',
                    currency: 'CNY',
                    balanceCents: 50000,
                    comment: '',
                    displayOrder: 1,
                    hidden: false
                },
                {
                    id: 'sub-2',
                    name: '储蓄卡B',
                    parentId: 'parent-1',
                    category: AccountCategory.CheckingAccount.type,
                    type: AccountType.SingleAccount.type,
                    icon: '2',
                    color: '000000',
                    currency: 'CNY',
                    balanceCents: 30000,
                    comment: '',
                    displayOrder: 2,
                    hidden: false
                }
            ]
        }
    ];
}

function makeCategoriesPayload(): Record<number, TransactionCategoryInfoResponse[]> {
    return {
        [CategoryType.Income]: [],
        [CategoryType.Expense]: [
            {
                id: 'cat-food',
                name: '餐饮美食',
                parentId: '0',
                type: CategoryType.Expense,
                icon: '1',
                color: '000000',
                comment: '',
                displayOrder: 1,
                hidden: false,
                subCategories: []
            }
        ],
        [CategoryType.Transfer]: []
    };
}

// Matches record_presenters.rs: empty category/sourceAccount/destinationAccount relations
function makeRawTransaction(overrides: Partial<TransactionInfoResponse> = {}): TransactionInfoResponse {
    return {
        id: 'bill-1',
        timeSequenceId: '1752552000001',
        type: TransactionType.Expense,
        categoryId: 'cat-food',
        time: 1752552000, // 2025-07-15 12:00:00 UTC+8
        utcOffset: 480,
        sourceAccountId: 'acc-cash',
        destinationAccountId: '0',
        sourceAmountCents: 12500,
        destinationAmountCents: 0,
        hideAmount: false,
        tagIds: [],
        comment: '午餐',
        editable: true,
        gregorianCalendarYearDashMonthDashDay: '2025-07-15',
        gregorianCalendarDayOfMonth: 15,
        displayDayOfWeek: 2,
        ...overrides
    };
}

async function flush(turns = 10): Promise<void> {
    for (let i = 0; i < turns; i++) {
        await Promise.resolve();
    }
}

let scope: ReturnType<typeof effectScope>;

beforeEach(() => {
    jest.clearAllMocks();
    memStore.clear();
    mockRouteCallbacks.length = 0;
    setActivePinia(createPinia());
    useSettingsStore().localeDefaultSettings.currency = 'CNY';
    scope = effectScope();
    mockGetAllTransactionTags.mockResolvedValue({ data: { success: true, result: [] } });
    mockGetAllTransactionTemplates.mockResolvedValue({ data: { success: true, result: [] } });
});

afterEach(() => {
    scope.stop();
});

function setupListPage(props: Record<string, unknown> = {}) {
    return scope.run(() => (ListPage as unknown as { setup: (p: Record<string, unknown>, ctx: { expose: jest.Mock }) => any }).setup(props, { expose: jest.fn() }))!;
}

describe('ListPage + real Pinia stores cold-load race regression tests', () => {
    test('(a) cold load with ?accountIds=parent-1 waits only for accounts, expands sub-accounts, and keeps categories concurrent', async () => {
        const accountsDeferred = createDeferred<ApiResponse<AccountInfoResponse[]>>();
        const categoriesDeferred = createDeferred<ApiResponse<Record<number, TransactionCategoryInfoResponse[]>>>();
        const billsDeferred = createDeferred<ApiResponse<TransactionInfoPageWrapperResponse>>();

        mockGetAllAccounts.mockReturnValueOnce(accountsDeferred.promise);
        mockGetAllTransactionCategories.mockReturnValueOnce(categoriesDeferred.promise);
        mockGetTransactions.mockReturnValueOnce(billsDeferred.promise);

        const transactionsStore = useTransactionsStore();
        const bindings = setupListPage({ initAccountIds: 'parent-1' });

        // Accounts, categories, and tags start immediately; /api/bills waits for accounts before expanding parent-1
        expect(mockGetAllAccounts).toHaveBeenCalledTimes(1);
        expect(mockGetAllTransactionCategories).toHaveBeenCalledTimes(1);
        expect(mockGetAllTransactionTags).toHaveBeenCalledTimes(1);
        expect(mockGetTransactions).not.toHaveBeenCalled();

        // Resolve accounts while categories are still pending -> /api/bills launches immediately with expanded sub-accounts
        accountsDeferred.resolve({ data: { success: true, result: makeAccountsPayload() } });
        await flush();

        expect(mockGetTransactions).toHaveBeenCalledTimes(1);
        expect(mockGetTransactions).toHaveBeenCalledWith(expect.objectContaining({
            accountIds: 'sub-1,sub-2'
        }));

        // /api/bills resolves before categories -> store must NOT commit/freeze Unknown category yet
        billsDeferred.resolve({
            data: {
                success: true,
                result: {
                    items: [makeRawTransaction({ id: 'bill-sub', sourceAccountId: 'sub-1', sourceAmountCents: 6800 })],
                    totalCount: 1
                }
            }
        });
        await flush();
        expect(transactionsStore.transactions).toHaveLength(0);
        expect(bindings.loading.value).toBe(true);

        // Now categories resolve -> store hydrates and freezes real category & account names and non-zero totals
        categoriesDeferred.resolve({ data: { success: true, result: makeCategoriesPayload() } });
        await flush();

        expect(bindings.loading.value).toBe(false);
        expect(transactionsStore.transactions).toHaveLength(1);
        const month = transactionsStore.transactions[0]!;
        expect(month.items[0]?.category?.name).toBe('餐饮美食');
        expect(month.items[0]?.sourceAccount?.name).toBe('储蓄卡A');
        expect(month.totalAmountCents.expenseCents).toBe(6800);
    });

    test('(b) unfiltered cold load where /api/bills resolves BEFORE /api/accounts and /api/categories still hydrates real names and totals (list & monthly modes)', async () => {
        const accountsDeferred = createDeferred<ApiResponse<AccountInfoResponse[]>>();
        const categoriesDeferred = createDeferred<ApiResponse<Record<number, TransactionCategoryInfoResponse[]>>>();
        const billsDeferred = createDeferred<ApiResponse<TransactionInfoPageWrapperResponse>>();

        mockGetAllAccounts.mockReturnValueOnce(accountsDeferred.promise);
        mockGetAllTransactionCategories.mockReturnValueOnce(categoriesDeferred.promise);
        mockGetTransactions.mockReturnValueOnce(billsDeferred.promise);

        const transactionsStore = useTransactionsStore();
        const bindings = setupListPage({});

        // Unfiltered cold load fires all HTTP calls in parallel immediately
        expect(mockGetAllAccounts).toHaveBeenCalledTimes(1);
        expect(mockGetAllTransactionCategories).toHaveBeenCalledTimes(1);
        expect(mockGetTransactions).toHaveBeenCalledTimes(1);

        // /api/bills finishes FIRST before accounts & categories resolve
        billsDeferred.resolve({
            data: {
                success: true,
                result: {
                    items: [makeRawTransaction()],
                    totalCount: 1
                }
            }
        });
        await flush();
        expect(transactionsStore.transactions).toHaveLength(0);

        // Accounts & categories resolve afterwards -> real hydration & non-zero monthly/daily totals
        accountsDeferred.resolve({ data: { success: true, result: makeAccountsPayload() } });
        categoriesDeferred.resolve({ data: { success: true, result: makeCategoriesPayload() } });
        await flush();

        expect(bindings.loading.value).toBe(false);
        expect(transactionsStore.transactions).toHaveLength(1);
        const month = transactionsStore.transactions[0]!;
        expect(month.items[0]?.category?.name).toBe('餐饮美食');
        expect(month.items[0]?.sourceAccount?.name).toBe('现金账户');
        expect(month.totalAmountCents.expenseCents).toBe(12500);
        expect(month.dailyTotalAmountsCents['15']?.expenseCents).toBe(12500);

        // Also verify Calendar / loadMonthlyAllTransactions path with fresh cold stores
        const accountsStore = useAccountsStore();
        const categoriesStore = useTransactionCategoriesStore();
        accountsStore.resetAccounts();
        categoriesStore.resetTransactionCategories();
        transactionsStore.resetTransactions();

        const monthlyAccounts = createDeferred<ApiResponse<AccountInfoResponse[]>>();
        const monthlyCategories = createDeferred<ApiResponse<Record<number, TransactionCategoryInfoResponse[]>>>();
        const monthlyBills = createDeferred<ApiResponse<TransactionInfoPageWrapperResponse>>();
        mockGetAllAccounts.mockReturnValueOnce(monthlyAccounts.promise);
        mockGetAllTransactionCategories.mockReturnValueOnce(monthlyCategories.promise);
        mockGetAllTransactionsByMonth.mockReturnValueOnce(monthlyBills.promise);

        const calendarPromise = transactionsStore.loadMonthlyAllTransactions({
            year: 2025,
            month: 7,
            autoExpand: true,
            defaultCurrency: 'CNY',
            waitForTaxonomy: Promise.all([
                accountsStore.loadAllAccounts({ force: false }),
                categoriesStore.loadAllCategories({ force: false })
            ])
        });

        monthlyBills.resolve({
            data: {
                success: true,
                result: {
                    items: [makeRawTransaction({ id: 'bill-monthly', sourceAmountCents: 4200 })],
                    totalCount: 1
                }
            }
        });
        await flush();
        expect(transactionsStore.transactions).toHaveLength(0);

        monthlyAccounts.resolve({ data: { success: true, result: makeAccountsPayload() } });
        monthlyCategories.resolve({ data: { success: true, result: makeCategoriesPayload() } });
        await calendarPromise;

        expect(transactionsStore.transactions).toHaveLength(1);
        expect(transactionsStore.transactions[0]?.items[0]?.category?.name).toBe('餐饮美食');
        expect(transactionsStore.transactions[0]?.items[0]?.sourceAccount?.name).toBe('现金账户');
        expect(transactionsStore.transactions[0]?.totalAmountCents.expenseCents).toBe(4200);
        expect(transactionsStore.transactions[0]?.dailyTotalAmountsCents['15']?.expenseCents).toBe(4200);
    });

    test('(c) taxonomy rejection prevents Unknown commits, and superseding generation discards stale responses cleanly', async () => {
        const transactionsStore = useTransactionsStore();
        const accountsStore = useAccountsStore();
        const categoriesStore = useTransactionCategoriesStore();

        // Case c1: /api/bills succeeds, then taxonomy rejects -> store commits NO rows and marks list invalid
        const accountsDeferred = createDeferred<ApiResponse<AccountInfoResponse[]>>();
        const categoriesDeferred = createDeferred<ApiResponse<Record<number, TransactionCategoryInfoResponse[]>>>();
        const billsDeferred = createDeferred<ApiResponse<TransactionInfoPageWrapperResponse>>();

        mockGetAllAccounts.mockReturnValueOnce(accountsDeferred.promise);
        mockGetAllTransactionCategories.mockReturnValueOnce(categoriesDeferred.promise);
        mockGetTransactions.mockReturnValueOnce(billsDeferred.promise);

        const bindings = setupListPage({});
        const showError = jest.fn();
        bindings.snackbar.value = { showError, showMessage: jest.fn() };

        billsDeferred.resolve({
            data: { success: true, result: { items: [makeRawTransaction()], totalCount: 1 } }
        });
        await flush();
        expect(transactionsStore.transactions).toHaveLength(0);

        categoriesDeferred.reject(new Error('categories unavailable'));
        accountsDeferred.resolve({ data: { success: true, result: makeAccountsPayload() } });
        await flush();

        expect(transactionsStore.transactions).toHaveLength(0);
        expect(transactionsStore.transactionListStateInvalid).toBe(true);
        expect(bindings.loading.value).toBe(false);
        expect(showError).toHaveBeenCalledTimes(1);

        // Case c2: Store is initially valid, taxonomy rejects on a subsequent load -> flips list invalid without committing
        mockGetAllTransactionCategories.mockResolvedValueOnce({ data: { success: true, result: makeCategoriesPayload() } });
        await categoriesStore.loadAllCategories({ force: true });
        mockGetTransactions.mockResolvedValueOnce({
            data: { success: true, result: { items: [makeRawTransaction({ id: 'bill-valid' })], totalCount: 1 } }
        });
        await transactionsStore.loadTransactions({ reload: true, autoExpand: true, defaultCurrency: 'CNY' });
        expect(transactionsStore.transactionListStateInvalid).toBe(false);

        const failingTaxonomy = createDeferred<void>();
        mockGetTransactions.mockResolvedValueOnce({
            data: { success: true, result: { items: [makeRawTransaction({ id: 'bill-should-not-commit' })], totalCount: 1 } }
        });
        const rejectedLoad = transactionsStore.loadTransactions({
            reload: true,
            autoExpand: true,
            defaultCurrency: 'CNY',
            waitForTaxonomy: failingTaxonomy.promise
        });
        await flush();
        failingTaxonomy.reject(new Error('taxonomy failed'));
        await expect(rejectedLoad).rejects.toThrow('taxonomy failed');
        expect(transactionsStore.transactionListStateInvalid).toBe(true);
        expect(transactionsStore.transactions[0]?.items[0]?.id).toBe('bill-valid');

        // Also verify monthly load handles waitForTaxonomy rejection cleanly
        const failingMonthlyTaxonomy = createDeferred<void>();
        mockGetAllTransactionsByMonth.mockResolvedValueOnce({
            data: { success: true, result: { items: [makeRawTransaction({ id: 'monthly-should-not-commit' })], totalCount: 1 } }
        });
        const rejectedMonthlyLoad = transactionsStore.loadMonthlyAllTransactions({
            year: 2025,
            month: 7,
            autoExpand: true,
            defaultCurrency: 'CNY',
            waitForTaxonomy: failingMonthlyTaxonomy.promise
        });
        failingMonthlyTaxonomy.reject(new Error('monthly taxonomy failed'));
        await expect(rejectedMonthlyLoad).rejects.toThrow('monthly taxonomy failed');
        expect(transactionsStore.transactions[0]?.items[0]?.id).toBe('bill-valid');

        // Case c3: Generation superseded while awaiting waitForTaxonomy (both resolve and reject paths)
        const staleTaxonomyResolve = createDeferred<void>();
        mockGetTransactions.mockResolvedValueOnce({
            data: { success: true, result: { items: [makeRawTransaction({ id: 'stale-resolve' })], totalCount: 1 } }
        });
        const staleReq1 = transactionsStore.loadTransactions({
            reload: true,
            autoExpand: true,
            defaultCurrency: 'CNY',
            waitForTaxonomy: staleTaxonomyResolve.promise
        });
        await flush();

        const staleTaxonomyReject = createDeferred<void>();
        mockGetTransactions.mockResolvedValueOnce({
            data: { success: true, result: { items: [makeRawTransaction({ id: 'stale-reject' })], totalCount: 1 } }
        });
        const staleReq2 = transactionsStore.loadTransactions({
            reload: true,
            autoExpand: true,
            defaultCurrency: 'CNY',
            waitForTaxonomy: staleTaxonomyReject.promise
        });
        await flush();

        mockGetTransactions.mockResolvedValueOnce({
            data: { success: true, result: { items: [makeRawTransaction({ id: 'fresh-winner', sourceAmountCents: 9900 })], totalCount: 1 } }
        });
        await transactionsStore.loadTransactions({
            reload: true,
            autoExpand: true,
            defaultCurrency: 'CNY',
            waitForTaxonomy: Promise.resolve()
        });
        expect(transactionsStore.transactions[0]?.items[0]?.id).toBe('fresh-winner');
        expect(transactionsStore.transactionListStateInvalid).toBe(false);

        staleTaxonomyResolve.resolve(undefined);
        staleTaxonomyReject.reject(new Error('stale taxonomy failure'));
        await staleReq1;
        await staleReq2;

        expect(transactionsStore.transactions[0]?.items[0]?.id).toBe('fresh-winner');
        expect(transactionsStore.transactions[0]?.totalAmountCents.expenseCents).toBe(9900);
        expect(transactionsStore.transactionListStateInvalid).toBe(false);
        expect(accountsStore.allAccountsMap['acc-cash']?.name).toBe('现金账户');
    });

    test('a disposed filtered month never dispatches over a remounted unfiltered month sharing the account load', async () => {
        const accounts = createDeferred<ApiResponse<AccountInfoResponse[]>>();
        mockGetAllAccounts.mockReturnValueOnce(accounts.promise);
        mockGetAllTransactionCategories.mockResolvedValue({ data: { success: true, result: makeCategoriesPayload() } });
        mockGetAllTransactionsByMonth.mockResolvedValue({
            data: { success: true, result: { items: [makeRawTransaction({ id: 'active' })], totalCount: 1 } }
        });
        const store = useTransactionsStore();
        const monthly = jest.spyOn(store, 'loadMonthlyAllTransactions');
        const paged = jest.spyOn(store, 'loadTransactions');

        setupListPage({ initDateType: String(DateRange.LastMonth.type), initAccountIds: 'parent-1' });
        expect(monthly).not.toHaveBeenCalled();
        scope.stop();
        scope = effectScope();
        const active = setupListPage({ initDateType: String(DateRange.ThisMonth.type) });
        expect(mockGetAllAccounts).toHaveBeenCalledTimes(1);
        expect(monthly).toHaveBeenCalledTimes(1);

        accounts.resolve({ data: { success: true, result: makeAccountsPayload() } });
        await flush(20);
        expect(monthly).toHaveBeenCalledTimes(1);
        expect(paged).not.toHaveBeenCalled();
        expect(store.transactionListStateInvalid).toBe(false);
        expect(store.transactions[0]?.items[0]?.id).toBe('active');
        expect(active.currentPageTransactions.value[0]?.id).toBe('active');
        expect(active.loading.value).toBe(false);
    });

    test.each(['before', 'after'])('rejecting tags %s a multi-page monthly response prevents a valid commit', async timing => {
        const tags = createDeferred<ApiResponse<unknown[]>>();
        const bills = createDeferred<ApiResponse<TransactionInfoPageWrapperResponse>>();
        mockGetAllAccounts.mockResolvedValueOnce({ data: { success: true, result: makeAccountsPayload() } });
        mockGetAllTransactionCategories.mockResolvedValueOnce({ data: { success: true, result: makeCategoriesPayload() } });
        mockGetAllTransactionTags.mockReturnValueOnce(tags.promise);
        mockGetAllTransactionsByMonth.mockReturnValueOnce(bills.promise);

        const store = useTransactionsStore();
        const page = setupListPage({ initDateType: String(DateRange.ThisMonth.type) });
        const showError = jest.fn();
        page.snackbar.value = { showError, showMessage: jest.fn() };
        expect(mockGetAllTransactionsByMonth).toHaveBeenCalledTimes(1);
        const items = Array.from({ length: page.countPerPage.value + 1 }, (_, index) => makeRawTransaction({ id: `bill-${index}` }));
        const rejectTags = () => tags.reject(new Error('tags unavailable'));
        const resolveBills = () => bills.resolve({ data: { success: true, result: { items, totalCount: items.length } } });

        if (timing === 'before') {
            rejectTags();
            await flush();
            resolveBills();
        } else {
            resolveBills();
            await flush();
            expect(store.transactions).toHaveLength(0);
            rejectTags();
        }
        await flush(20);

        expect(store.transactions).toHaveLength(0);
        expect(store.transactionListStateInvalid).toBe(true);
        expect(page.currentPageTransactions.value).toHaveLength(0);
        expect(page.totalCount.value).toBe(1);
        expect(page.loading.value).toBe(false);
        expect(showError).toHaveBeenCalledTimes(1);
    });

    test('(d) real Vue watch + route update triggers only one monthly reload on changeCustomMonthDateFilter in Calendar mode', async () => {
        mockGetAllAccounts.mockResolvedValue({ data: { success: true, result: makeAccountsPayload() } });
        mockGetAllTransactionCategories.mockResolvedValue({ data: { success: true, result: makeCategoriesPayload() } });
        mockGetAllTransactionsByMonth.mockResolvedValue({
            data: { success: true, result: { items: [], totalCount: 0 } }
        });

        const bindings = setupListPage({
            initPageType: String(TransactionListPageType.Calendar.type),
            initDateType: '7'
        });
        await flush(15);
        mockGetAllTransactionsByMonth.mockClear();
        mockRouter.push.mockClear();

        // Switch to an earlier custom month (e.g., 2025-05, 0-based month = 4)
        bindings.changeCustomMonthDateFilter({ year: 2025, month0base: 4 });
        await flush(20);

        expect(mockRouter.push).toHaveBeenCalledTimes(1);
        expect(mockRouter.push).toHaveBeenCalledWith(expect.stringContaining('/transaction/list?'));
        expect(mockGetAllTransactionsByMonth).toHaveBeenCalledTimes(1);
    });
});
