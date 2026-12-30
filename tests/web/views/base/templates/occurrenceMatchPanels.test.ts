import { describe, expect, jest, test } from '@jest/globals';
import { mountWithHostRenderer, collectHostCallbacks } from '../../../helpers/hostRenderer.ts';
const vue = jest.requireActual('vue') as any;
let state: any;
jest.mock('@/views/base/templates/useOccurrenceMatches.ts', () => ({ useOccurrenceMatches: () => state }));
jest.mock('@/locales/helpers.ts', () => ({ useI18n: () => ({ tt: (s: string) => s, formatAmountToLocalizedNumerals: (n: number) => (n / 100).toFixed(2), parseAmountFromLocalizedNumerals: (s: string) => Number(s) * 100 }) }));
import Desktop from '@/views/desktop/templates/OccurrenceMatches.vue';
import Mobile from '@/views/mobile/templates/OccurrenceMatches.vue';

const names = [
    'VCard', 'VCardTitle', 'VCardText', 'VBtn', 'VSelect', 'VTextField', 'VList', 'VListItem', 'VProgressLinear',
    'VChip', 'VIcon', 'VDivider', 'VSpacer',
    'F7BlockTitle', 'F7Block', 'F7Button', 'F7List', 'F7ListInput', 'F7ListItem', 'F7Preloader'
];

describe.each([['desktop', Desktop], ['mobile', Mobile]])('%s actual allocation controls', (_name, component) => {
    test('reads the selected period, preserves unknown amounts, and requires explicit unlink confirmation', async () => {
        state = Object.fromEntries(['open', 'close', 'refresh', 'loadMoreMatches', 'loadMoreBills', 'lookupBill', 'selectBill', 'link', 'askUnlink', 'unlink'].map(name => [name, jest.fn()]));
        Object.assign(state, {
            report: vue.ref(null),
            bills: vue.ref([]),
            billsHaveMore: vue.ref(false),
            busy: vue.ref(false),
            error: vue.ref(''),
            selectedBill: vue.ref(null),
            amountText: vue.ref(''),
            effect: vue.ref('payment'),
            billIdText: vue.ref(''),
            pendingUnlink: vue.ref(null)
        });
        const onClose = jest.fn();
        const mounted = mountWithHostRenderer(component, { occurrenceId: 12, currency: 'CNY', onClose }, names);
        expect(state.open).toHaveBeenCalledWith(12);
        state.report.value = {
            amounts: { matchedAmountCents: null, remainingAmountCents: 0, overpaymentCents: 100 },
            matches: [
                { id: 1, billIdentity: 6, amountCents: 300, effect: 'payment', active: true, evidenceState: 'valid', billSnapshot: { description: 'actual rent' } },
                { id: 2, billIdentity: 7, amountCents: 100, effect: 'refund', active: true, evidenceState: 'stale', billSnapshot: {} },
                { id: 3, billIdentity: 8, amountCents: 200, effect: 'payment', active: false, evidenceState: 'deleted', billSnapshot: {} },
                { id: 4, billIdentity: 9, amountCents: 150, effect: 'refund', active: false, evidenceState: 'revoked', billSnapshot: {} }
            ],
            hasMoreMatches: true
        };
        state.bills.value = [
            { id: 7, date: '2026-10-05', description: 'rent', availableAmountCents: null, currency: null, paymentEligible: false, refundEligible: true, alreadyLinked: false },
            { id: 8, date: '2026-10-06', description: null, availableAmountCents: 5000, currency: 'CNY', paymentEligible: true, refundEligible: false, alreadyLinked: true }
        ];
        state.billsHaveMore.value = true;
        state.error.value = 'retry';
        state.selectedBill.value = state.bills.value[0];
        state.pendingUnlink.value = state.report.value.matches[0];
        await vue.nextTick();
        for (const event of collectHostCallbacks(mounted.root)) {
            if (event.name.startsWith('onUpdate')) event.callback('12');
            else event.callback({ preventDefault() {}, stopPropagation() {} });
        }
        expect(state.refresh).toHaveBeenCalled();
        expect(state.link).toHaveBeenCalled();
        expect(state.lookupBill).toHaveBeenCalled();
        expect(state.selectBill).toHaveBeenCalled();
        expect(state.askUnlink).toHaveBeenCalled();
        expect(state.unlink).toHaveBeenCalled();
        expect(state.loadMoreMatches).toHaveBeenCalled();
        expect(state.loadMoreBills).toHaveBeenCalled();
        state.effect.value = 'refund';
        state.report.value = { amounts: { matchedAmountCents: 500, remainingAmountCents: null, overpaymentCents: 0 }, matches: [], hasMoreMatches: false };
        state.bills.value = [];
        state.busy.value = false;
        await vue.nextTick();
        state.busy.value = true;
        await vue.nextTick();
        mounted.app.unmount();
    });
});

describe('desktop occurrence matches fallback currency and review banner', () => {
    test('renders fallback currency placeholder when currency prop is omitted', async () => {
        state = Object.fromEntries(['open', 'close', 'refresh', 'loadMoreMatches', 'loadMoreBills', 'lookupBill', 'selectBill', 'link', 'askUnlink', 'unlink'].map(name => [name, jest.fn()]));
        Object.assign(state, {
            report: vue.ref({ amounts: { matchedAmountCents: 1000, remainingAmountCents: 500, overpaymentCents: null }, matches: [], hasMoreMatches: false }),
            bills: vue.ref([]),
            billsHaveMore: vue.ref(false),
            busy: vue.ref(false),
            error: vue.ref(''),
            selectedBill: vue.ref(null),
            amountText: vue.ref(''),
            effect: vue.ref('payment'),
            billIdText: vue.ref(''),
            pendingUnlink: vue.ref(null)
        });
        const mounted = mountWithHostRenderer(Desktop, { occurrenceId: 15, currency: null }, names);
        await vue.nextTick();
        expect(state.open).toHaveBeenCalledWith(15);
        const serialize = (node: any): string => (
            typeof node === 'string'
                ? node
                : (node?.text ?? '') + JSON.stringify(node?.props ?? {}) + (node?.children ?? []).map(serialize).join('')
        );
        const rendered = serialize(mounted.root);
        expect(rendered).toContain('finance-summary-row finance-summary-row--bordered');
        expect(rendered).not.toContain('ba-metric-ribbon');
        expect(rendered).not.toContain('ba-icon-badge');
        expect(rendered).toContain('occurrence-matches-split');
        expect(rendered).toContain('No occurrences in this view');
        mounted.app.unmount();
    });
});
