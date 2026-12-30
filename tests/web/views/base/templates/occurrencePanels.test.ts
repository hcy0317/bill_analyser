import { describe, expect, jest, test } from '@jest/globals';
import { mountWithHostRenderer, collectHostCallbacks } from '../../../helpers/hostRenderer.ts';
const vue = jest.requireActual('vue') as any;
let state: any;
const invalidateBudgetList = jest.fn();
const matchStub = { props: ['occurrenceId', 'currency'], emits: ['changed', 'close'], setup: (_props: any, { emit }: any) => () => vue.h('button', { onClick: () => { emit('changed'); emit('close'); } }, 'match child') };
jest.mock('@/views/desktop/templates/OccurrenceMatches.vue', () => ({ __esModule: true, default: matchStub }));
jest.mock('@/views/mobile/templates/OccurrenceMatches.vue', () => ({ __esModule: true, default: matchStub }));
jest.mock('@/stores/budget.ts', () => ({ useBudgetStore: () => ({ invalidateBudgetList }) }));
jest.mock('@/views/base/templates/useScheduleOccurrences.ts', () => ({ useScheduleOccurrences: () => state }));
jest.mock('@/locales/helpers.ts', () => ({ useI18n: () => ({ tt: (s: string) => s, formatAmountToLocalizedNumerals: (n: number) => (n / 100).toFixed(2), parseAmountFromLocalizedNumerals: (s: string) => Number(s) * 100 }) }));
import Desktop from '@/views/desktop/templates/OccurrencePanel.vue';
import Mobile from '@/views/mobile/templates/OccurrencePanel.vue';

const names = [
    'VCard', 'VCardTitle', 'VCardText', 'VSpacer', 'VBtn', 'VSelect', 'VProgressLinear',
    'VList', 'VListItem', 'VForm', 'VTextField', 'VChip', 'VIcon', 'VDivider',
    'F7BlockTitle', 'F7Block', 'F7Button', 'F7List', 'F7ListInput', 'F7ListItem', 'F7Preloader', 'F7ListButton'
];

function reset() {
    invalidateBudgetList.mockClear();
    state = {
        items: vue.ref([]),
        status: vue.ref('pending'),
        busy: vue.ref(false),
        error: vue.ref(''),
        discovery: vue.ref(null),
        nextTemplateId: vue.ref(0),
        hasMore: vue.ref(false),
        draft: vue.ref(null),
        load: jest.fn(),
        discover: jest.fn(),
        edit: jest.fn(),
        changeStatus: jest.fn(),
        saveDraft: jest.fn()
    };
}

describe.each([['desktop', Desktop], ['mobile', Mobile]])('%s occurrence panel', (_name, component) => {
    test('renders each source state and binds the actual controls', async () => {
        reset();
        const mounted = mountWithHostRenderer(component, {}, names);
        expect(state.load).toHaveBeenCalledTimes(1);
        state.items.value = [
            { id: 0, version: 1, status: 'pending', amountCents: 12345, expectedDate: '2026-10-04', occurrenceDate: '2026-10-01', comment: 'Note', matchedAmountCents: 6000, remainingAmountCents: 6345, overpaymentCents: 0, templateSnapshot: { name: 'rent', sourceCurrency: 'CNY' } },
            { id: 1, version: 1, status: 'to_match', amountCents: 12345, expectedDate: '2026-10-04', occurrenceDate: '2026-10-01', comment: '', matchedAmountCents: 12345, remainingAmountCents: 0, overpaymentCents: 500, templateSnapshot: { name: 'gym', sourceCurrency: null } },
            { id: 2, version: 1, status: 'to_match', amountCents: 10000, expectedDate: '2026-10-04', occurrenceDate: '2026-10-01', comment: '', matchedAmountCents: 2000, remainingAmountCents: 8000, overpaymentCents: 0, templateSnapshot: { name: 'water', sourceCurrency: 'USD' } },
            { id: 3, version: 1, status: 'to_match', amountCents: 0, expectedDate: '2026-10-04', occurrenceDate: '2026-10-01', comment: '', matchedAmountCents: null, remainingAmountCents: null, overpaymentCents: null, templateSnapshot: { name: 'review', sourceCurrency: null } },
            { id: 4, version: 1, status: 'skipped', amountCents: 12345, expectedDate: '2026-10-04', occurrenceDate: '2026-10-01', comment: '', templateSnapshot: { name: 'skip', sourceCurrency: null } }
        ];
        state.discovery.value = { invalidPlanIds: [9], hasDateBacklog: true };
        state.nextTemplateId.value = 100;
        state.hasMore.value = true;
        state.error.value = 'Invalid occurrence amount or date';
        state.draft.value = { id: 0, version: 1, amountText: '123.45', expectedDate: '2026-10-04', comment: '' };
        await vue.nextTick();
        const callbacks = collectHostCallbacks(mounted.root);
        for (const event of callbacks.filter((event: any) => event.name.startsWith('onUpdate'))) event.callback('2026-10-04');
        for (const event of callbacks.filter((event: any) => !event.name.startsWith('onUpdate'))) event.callback({ preventDefault() {}, stopPropagation() {} });
        expect(state.edit).toHaveBeenCalled();
        expect(state.changeStatus).toHaveBeenCalledWith(expect.objectContaining({ status: 'pending' }), 'to_match');
        expect(state.changeStatus).toHaveBeenCalledWith(expect.objectContaining({ status: 'skipped' }), 'pending');
        expect(state.saveDraft).toHaveBeenCalled();
        expect(state.discover).toHaveBeenCalled();
        expect(state.load).toHaveBeenCalledWith(true);
        await vue.nextTick();
        expect(mounted.state.matching).not.toBeNull();
        for (const event of collectHostCallbacks(mounted.root).filter((event: any) => event.name === 'onClick')) event.callback();
        if (_name === 'desktop') {
            expect(invalidateBudgetList).toHaveBeenCalled();
        }
        state.busy.value = true;
        state.items.value = [];
        state.discovery.value = { invalidPlanIds: [], hasDateBacklog: false };
        state.error.value = '';
        state.nextTemplateId.value = 0;
        await vue.nextTick();
        mounted.app.unmount();
    });
});

describe('desktop occurrence panel action-center closure', () => {
    test('supports showScheduleLink, emits pendingCount for active/pending views, and exposes refresh', async () => {
        reset();
        const onPendingCount = jest.fn();
        const mounted = mountWithHostRenderer(Desktop, { showScheduleLink: true, onPendingCount }, names);
        state.status.value = 'active';
        state.items.value = [
            { id: 1, version: 1, status: 'pending', amountCents: 1000, expectedDate: '2026-10-04', occurrenceDate: '2026-10-01', comment: '', templateSnapshot: { name: 'a', sourceCurrency: 'CNY' } },
            { id: 2, version: 1, status: 'to_match', amountCents: 1000, expectedDate: '2026-10-04', occurrenceDate: '2026-10-01', comment: '', templateSnapshot: { name: 'b', sourceCurrency: 'CNY' } }
        ];
        await vue.nextTick();
        expect(onPendingCount).toHaveBeenLastCalledWith(1);

        state.status.value = 'skipped';
        state.items.value = [];
        await vue.nextTick();
        expect(onPendingCount).toHaveBeenCalledTimes(1);

        state.status.value = 'pending';
        state.busy.value = true;
        await vue.nextTick();
        expect(onPendingCount).toHaveBeenCalledTimes(1);

        state.busy.value = false;
        state.error.value = 'failed';
        await vue.nextTick();
        expect(onPendingCount).toHaveBeenCalledTimes(1);

        state.error.value = '';
        await vue.nextTick();
        expect(onPendingCount).toHaveBeenLastCalledWith(0);

        state.load.mockClear();
        const exposed = mounted.app._instance?.exposed as { refresh?: () => unknown } | undefined;
        expect(typeof exposed?.refresh).toBe('function');
        exposed?.refresh?.();
        expect(state.load).toHaveBeenCalledTimes(1);
        mounted.app.unmount();

        const compactMounted = mountWithHostRenderer(Desktop, { compact: true }, names);
        state.status.value = 'active';
        state.items.value = [
            { id: 10, version: 1, status: 'pending', amountCents: 2500, expectedDate: '2026-10-05', occurrenceDate: '2026-10-05', comment: '', matchedAmountCents: 0, remainingAmountCents: 2500, overpaymentCents: 0, templateSnapshot: { name: 'same-date', sourceCurrency: 'CNY' } }
        ];
        await vue.nextTick();
        expect(compactMounted.root.children[0]?.props?.['class']).toContain('occurrence-workspace');
        expect(compactMounted.root.children[0]?.props?.['class']).not.toContain('ba-surface-card');
        expect(compactMounted.root.children[0]?.props?.['class']).toContain('occurrence-workspace--compact');
        compactMounted.app.unmount();
    });
});
