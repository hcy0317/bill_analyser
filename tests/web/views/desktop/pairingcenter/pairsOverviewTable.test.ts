/* eslint-disable @typescript-eslint/no-explicit-any */
import { beforeEach, describe, expect, jest, test } from '@jest/globals';
import { collectHostCallbacks, hostNodes, hostText, mountWithHostRenderer } from '../../../helpers/hostRenderer';

const actualVue = jest.requireActual('vue') as any;
const mockRouterPush = jest.fn<(...args: any[]) => Promise<void>>();
const mockFormatAmount = jest.fn<(value: number) => string>((value: number) => (value / 100).toFixed(2));

jest.mock('vue-router', () => ({
    useRouter: () => ({ push: mockRouterPush }),
}));

jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({
        tt: (key: string) => key,
        formatAmountToLocalizedNumerals: mockFormatAmount,
    }),
}));

import PairsOverviewTable from '@/views/desktop/pairingcenter/components/PairsOverviewTable.vue';

const uiStubs = ['v-text-field', 'v-chip', 'v-btn', 'v-table', 'v-icon', 'v-tooltip', 'v-empty-state'];

function createPair(overrides: Record<string, unknown> = {}): any {
    return {
        id: 1,
        pairType: 'transfer',
        source: 'manual',
        leftBillId: 101,
        rightBillId: 102,
        leftBill: {
            id: 101,
            description: 'Alipay Transfer Out',
            amountCents: 12345,
            date: '2026-07-10',
        },
        rightBill: {
            id: 102,
            description: 'Bank Card Transfer In',
            amountCents: 12345,
            date: '2026-07-10',
        },
        createdAt: '2026-07-10 12:00:00',
        ...overrides,
    };
}

beforeEach(() => {
    jest.clearAllMocks();
    mockRouterPush.mockResolvedValue(undefined);
});

describe('PairsOverviewTable behavior and rendering', () => {
    test('formats types, sources, amounts, search filtering, and transaction navigation', () => {
        const pairs = [
            createPair({ id: 1, pairType: 'transfer', source: 'manual' }),
            createPair({ id: 2, pairType: 'investment', source: 'auto', leftBill: { id: 201, description: 'Fund Buy', amountCents: 50000, date: '2026-07-11' }, rightBill: null, rightBillId: 202 }),
            createPair({ id: 3, pairType: 'duplicate', source: 'system', leftBill: null, leftBillId: 301, rightBill: { id: 302, description: 'Coffee Shop', amountCents: 3800, date: '2026-07-12' } }),
            createPair({ id: 4, pairType: 'reconciliation_duplicate', source: 'custom_src', leftBill: null, rightBill: null }),
            createPair({ id: 5, pairType: 'learning', source: 'manual', leftBill: null, rightBill: null }),
            createPair({ id: 6, pairType: 'other_type', source: 'auto', leftBill: null, rightBill: null }),
        ];
        const emit = jest.fn();
        const bindings = (PairsOverviewTable as any).setup({
            pairs,
            deletingPairId: null,
            emptyHeadline: 'No Pairs',
            emptyText: 'Empty',
        }, { emit, expose: jest.fn() });

        expect(bindings.pairTypeColor('transfer')).toBe('primary');
        expect(bindings.pairTypeColor('investment')).toBe('success');
        expect(bindings.pairTypeColor('duplicate')).toBe('warning');
        expect(bindings.pairTypeColor('reconciliation_duplicate')).toBe('warning');
        expect(bindings.pairTypeColor('learning')).toBe('info');
        expect(bindings.pairTypeColor('other')).toBe('default');

        expect(bindings.pairTypeLabel('transfer')).toBe('Transfer');
        expect(bindings.pairTypeLabel('investment')).toBe('Investment');
        expect(bindings.pairTypeLabel('duplicate')).toBe('Duplicate');
        expect(bindings.pairTypeLabel('reconciliation_duplicate')).toBe('Duplicate');
        expect(bindings.pairTypeLabel('learning')).toBe('Learning');
        expect(bindings.pairTypeLabel('other')).toBe('other');

        expect(bindings.pairSourceColor('manual')).toBe('primary');
        expect(bindings.pairSourceColor('auto')).toBe('info');
        expect(bindings.pairSourceColor('system')).toBe('secondary');
        expect(bindings.pairSourceColor('custom')).toBe('default');

        expect(bindings.pairSourceLabel('manual')).toBe('Pair Source Manual');
        expect(bindings.pairSourceLabel('auto')).toBe('Pair Source Auto');
        expect(bindings.pairSourceLabel('system')).toBe('Pair Source System');
        expect(bindings.pairSourceLabel('custom')).toBe('custom');

        expect(bindings.formatAmount(12345)).toBe('123.45');
        expect(bindings.formatAmount(Number.NaN)).toBe('0.00');
        expect(mockFormatAmount).toHaveBeenCalledWith(12345);
        expect(mockFormatAmount).toHaveBeenCalledWith(0);

        expect(bindings.filteredPairs.value).toHaveLength(6);
        bindings.searchKeyword.value = 'coffee';
        expect(bindings.hasSearchFilter.value).toBe(true);
        expect(bindings.filteredPairs.value.map((p: any) => p.id)).toStrictEqual([3]);
        bindings.searchKeyword.value = null as any;
        expect(bindings.filteredPairs.value).toHaveLength(6);
        bindings.searchKeyword.value = 'Pair Source System';
        expect(bindings.filteredPairs.value.map((p: any) => p.id)).toStrictEqual([3]);
        bindings.clearSearch();
        expect(bindings.searchKeyword.value).toBe('');

        bindings.openInTransactions('  Coffee Shop  ');
        expect(mockRouterPush).toHaveBeenCalledWith({ path: '/transaction/list', query: { keyword: 'Coffee Shop' } });
        mockRouterPush.mockClear();
        bindings.openInTransactions('   ');
        bindings.openInTransactions(null);
        expect(mockRouterPush).not.toHaveBeenCalled();
    });

    test('mounts populated, filtered-empty, and completely empty states and invokes click handlers', async () => {
        const onDelete = jest.fn();
        const mounted = mountWithHostRenderer(PairsOverviewTable as any, {
            pairs: [
                createPair({ id: 1 }),
                createPair({ id: 2, leftBill: null, rightBill: null }),
            ],
            deletingPairId: 1,
            emptyHeadline: 'No Transfer Pairs',
            onDelete,
        }, uiStubs);

        const callbacks = collectHostCallbacks(mounted.root);
        for (const { name, callback } of callbacks) {
            if (name === 'onClick') {
                callback({ stopPropagation: jest.fn(), preventDefault: jest.fn() });
            }
        }
        expect(mockRouterPush).toHaveBeenCalledWith({ path: '/transaction/list', query: { keyword: 'Alipay Transfer Out' } });
        expect(mockRouterPush).toHaveBeenCalledWith({ path: '/transaction/list', query: { keyword: 'Bank Card Transfer In' } });
        expect(onDelete).toHaveBeenCalled();

        const searchUpdate = callbacks.find(c => c.name === 'onUpdate:modelValue');
        expect(searchUpdate).toBeDefined();
        searchUpdate!.callback('no-match-keyword');
        await actualVue.nextTick();

        expect(hostText(mounted.root)).toContain('No matching pairs found');
        expect(hostText(mounted.root)).not.toContain('No Transfer Pairs');
        expect(hostNodes(mounted.root).some(n => n.type === 'td')).toBe(false);
        for (const { name, callback } of collectHostCallbacks(mounted.root)) {
            if (name === 'onClick') {
                callback({ stopPropagation: jest.fn(), preventDefault: jest.fn() });
            }
        }
        await actualVue.nextTick();
        expect(hostText(mounted.root)).toContain('Alipay Transfer Out');
        mounted.app.unmount();

        const emptyMounted = mountWithHostRenderer(PairsOverviewTable as any, {
            pairs: [],
            deletingPairId: null,
            emptyHeadline: 'No Transfer Pairs',
            emptyText: 'Nothing here',
        }, uiStubs);
        expect(hostText(emptyMounted.root)).toContain('No Transfer Pairs');
        expect(hostText(emptyMounted.root)).toContain('Nothing here');
        expect(hostText(emptyMounted.root)).not.toContain('No matching pairs found');
        emptyMounted.app.unmount();
    });
});
