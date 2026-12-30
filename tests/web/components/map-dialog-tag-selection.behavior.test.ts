/* eslint-disable @typescript-eslint/no-require-imports, @typescript-eslint/no-explicit-any */
import { beforeEach, describe, expect, jest, test } from '@jest/globals';

import { collectHostCallbacks, mountWithHostRenderer, type HostNode } from '../helpers/hostRenderer';

const mockMapFactory = jest.fn<() => any>();
const mockScrollToSelectedItem = jest.fn();
const mockScrollSheetToTop = jest.fn();
const mockShowLoading = jest.fn();
const mockHideLoading = jest.fn();
const mockShowToast = jest.fn();
const mockSaveTag = jest.fn<(...args: any[]) => Promise<any>>();
const mockTagStore = {
    allTransactionTags: [] as any[],
    allVisibleTagsCount: 0,
    saveTag: (...args: any[]) => mockSaveTag(...args)
};

jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({
        tt: (key: string, options?: unknown) => options ? `tt:${key}:${JSON.stringify(options)}` : `tt:${key}`,
        tm: (key: string, options?: unknown) => options ? `tm:${key}:${JSON.stringify(options)}` : `tm:${key}`,
        getCurrentLanguageInfo: () => ({ alternativeLanguageTag: 'zh-Hans' })
    })
}));
jest.mock('@/lib/map/index.ts', () => ({ createMapInstance: () => mockMapFactory() }));
jest.mock('@/lib/ui/mobile.ts', () => ({
    useI18nUIComponents: () => ({ showToast: mockShowToast }),
    showLoading: mockShowLoading,
    hideLoading: mockHideLoading,
    scrollToSelectedItem: (...args: any[]) => mockScrollToSelectedItem(...args),
    scrollSheetToTop: (...args: any[]) => mockScrollSheetToTop(...args)
}));
jest.mock('@/models/transaction_tag.ts', () => ({
    TransactionTag: class TransactionTag {
        static createNewTag() { return { id: '', name: '' }; }
    }
}));
jest.mock('@/stores/transactionTag.ts', () => ({ useTransactionTagsStore: () => mockTagStore }));

const MapView = require('@/components/common/MapView.vue').default as any;
const ConfirmDialog = require('@/components/desktop/ConfirmDialog.vue').default as any;
const TransactionTagSelectionSheet = require('@/components/mobile/TransactionTagSelectionSheet.vue').default as any;
const { reactive } = jest.requireActual('vue') as any;
jest.spyOn(console, 'warn').mockImplementation(() => undefined);

function setup(component: any, props: Record<string, unknown>) {
    const emit = jest.fn();
    const exposed: any = {};
    const bindings = component.setup(props, {
        attrs: {},
        slots: {},
        emit,
        expose: (value: Record<string, any>) => Object.assign(exposed, value)
    });
    return { bindings, emit, exposed };
}

beforeEach(() => {
    jest.clearAllMocks();
    mockTagStore.allTransactionTags = [];
    mockTagStore.allVisibleTagsCount = 0;
    mockSaveTag.mockResolvedValue({ id: 'saved-id', name: 'Saved' });
});

describe('MapView production-loaded behavior', () => {
    function mapInstance(overrides: Record<string, unknown> = {}) {
        return {
            dependencyLoaded: true,
            inited: false,
            defaultZoomLevel: 14,
            minZoomLevel: 2,
            initMapInstance: jest.fn(function(this: any, _container: unknown, options: any) {
                this.inited = true;
                this.lastOptions = options;
            }),
            setMapCenterTo: jest.fn(),
            setMapCenterMarker: jest.fn(),
            removeMapCenterMarker: jest.fn(),
            ...overrides
        };
    }

    test('collapses unsupported and dependency-missing maps without mutating caller styles', () => {
        mockMapFactory.mockReturnValueOnce(null);
        const callerStyle = { width: '75%', background: 'red' };
        const unsupported = setup(MapView, reactive({ height: '240px', mapClass: 'map', mapStyle: callerStyle }));
        expect(unsupported.bindings.mapSupported.value).toBe(false);
        expect(unsupported.bindings.mapDependencyLoaded.value).toBe(false);
        expect(unsupported.bindings.finalMapStyle.value).toEqual({ width: '75%', background: 'red', height: '0' });
        expect(callerStyle).toEqual({ width: '75%', background: 'red' });
        expect(() => unsupported.exposed.initMapView()).not.toThrow();
        expect(() => unsupported.exposed.setMarkerPosition({ latitude: 1, longitude: 2 })).not.toThrow();

        const unloadedMap = mapInstance({ dependencyLoaded: false });
        mockMapFactory.mockReturnValueOnce(unloadedMap);
        const unloaded = setup(MapView, reactive({ mapStyle: undefined }));
        expect(unloaded.bindings.finalMapStyle.value).toEqual({ height: '0' });
        unloaded.exposed.initMapView();
        expect(unloadedMap.initMapInstance).not.toHaveBeenCalled();
    });

    test('initializes at a real location, emits clicks and avoids redundant recentering', () => {
        const instance = mapInstance();
        mockMapFactory.mockReturnValue(instance);
        const props = reactive({
            height: '300px',
            mapClass: 'transaction-map',
            mapStyle: { width: '100%' },
            geoLocation: { latitude: 31.2, longitude: 121.5 }
        });
        const mounted = setup(MapView, props);

        mounted.exposed.initMapView();
        expect(instance.initMapInstance).toHaveBeenCalledWith(null, expect.objectContaining({
            language: 'zh-Hans',
            initCenter: { latitude: 31.2, longitude: 121.5 },
            zoomLevel: 14,
            text: { zoomIn: 'tt:Zoom in', zoomOut: 'tt:Zoom out' }
        }));
        expect(instance.setMapCenterTo).toHaveBeenCalledWith({ latitude: 31.2, longitude: 121.5 }, 14);
        expect(instance.setMapCenterMarker).toHaveBeenCalledWith({ latitude: 31.2, longitude: 121.5 });
        (instance as any).lastOptions.onClick({ latitude: 30, longitude: 120 });
        expect(mounted.emit).toHaveBeenCalledWith('click', { latitude: 30, longitude: 120 });

        jest.clearAllMocks();
        mounted.exposed.initMapView();
        expect(instance.setMapCenterTo).not.toHaveBeenCalled();
        expect(instance.setMapCenterMarker).not.toHaveBeenCalled();
        mounted.exposed.setMarkerPosition({ latitude: 32, longitude: 122 });
        mounted.exposed.setMarkerPosition(undefined);
        expect(instance.setMapCenterMarker).toHaveBeenCalledTimes(1);
    });

    test('moves between valid and empty locations and removes the marker at minimum zoom', () => {
        const instance = mapInstance({ inited: true });
        mockMapFactory.mockReturnValue(instance);
        const props = reactive({ geoLocation: { latitude: 1, longitude: 2 } as any });
        const mounted = setup(MapView, props);
        mounted.exposed.initMapView();
        expect(instance.setMapCenterMarker).toHaveBeenCalled();

        props.geoLocation = { latitude: 0, longitude: 0 };
        mounted.exposed.initMapView();
        expect(instance.setMapCenterTo).toHaveBeenLastCalledWith({ latitude: 0, longitude: 0 }, 2);
        expect(instance.removeMapCenterMarker).toHaveBeenCalled();

        props.geoLocation = undefined;
        mounted.exposed.initMapView();
        expect(instance.setMapCenterTo).toHaveBeenCalledTimes(2);
    });

    test('does not recenter when an adapter refuses to initialize', () => {
        const instance = mapInstance({
            initMapInstance: jest.fn(),
            inited: false
        });
        mockMapFactory.mockReturnValue(instance);
        const mounted = setup(MapView, reactive({ geoLocation: undefined }));
        mounted.exposed.initMapView();
        expect(instance.initMapInstance).toHaveBeenCalled();
        expect(instance.setMapCenterTo).not.toHaveBeenCalled();
    });
});

describe('ConfirmDialog presentation and keyboard behavior', () => {
    const { h, nextTick } = jest.requireActual('vue') as any;

    function mountDialog(props: Record<string, unknown> = {}) {
        let dialog: any;
        const visibility = jest.fn();
        const { app, root } = mountWithHostRenderer({
            render: () => h(ConfirmDialog, {
                ...props, ref: (value: unknown) => { dialog = value; }, 'onUpdate:show': visibility
            })
        }, {}, ['VAlert', 'VListItem']);
        // Keep named slots for alerts/list items; other Vuetify tags are host elements.
        function nodes(node: HostNode = root): HostNode[] {
            return [node, ...node.children.flatMap(child => nodes(child))];
        }
        return {
            open: (...args: unknown[]) => dialog.open(...args),
            text: () => nodes().map(node => node.text).join(''),
            warning: () => nodes().find(node => node.props['innerHTML'])?.props['innerHTML'],
            color: () => nodes().find(node => node.type === 'v-toolbar')?.props['color'],
            visibility,
            keydown(key: string) {
                const event = { key, preventDefault: jest.fn() };
                for (const { name, callback } of collectHostCallbacks(root)) {
                    if (name === 'onKeydown') callback(event);
                }
                return event;
            },
            unmount: () => app.unmount()
        };
    }

    test('renders defaults and translates warnings, detail rows and color from message options', async () => {
        const mounted = mountDialog();
        const plain = mounted.open('Delete bill');
        await nextTick();
        expect(mounted.text()).toContain('tt:global.app.title');
        expect(mounted.text()).toContain('tt:Delete bill');
        expect(mounted.color()).toBe('primary');

        const options = { warning: 'Permanent warning', details: ['First', 'Second'], color: 'error', id: 7 };
        const formatted = mounted.open('Delete account', options);
        await plain;
        await nextTick();
        expect(mounted.text()).toContain('tt:Delete account:' + JSON.stringify(options));
        expect(mounted.warning()).toBe('tm:Permanent warning:' + JSON.stringify(options));
        for (const detail of options.details) expect(mounted.text()).toContain('tm:' + detail + ':' + JSON.stringify(options));
        expect(mounted.color()).toBe('error');
        mounted.unmount();
        await formatted;
    });

    test('renders initial props, title/text overloads, formatted options and the empty-color fallback', async () => {
        const mounted = mountDialog({ title: 'Initial', text: 'Initial text', color: 'secondary' });
        expect(mounted.text()).toContain('Initial text');
        expect(mounted.text().startsWith('Initial')).toBe(true);
        expect(mounted.color()).toBe('secondary');
        const plain = mounted.open('Title', 'Body');
        await nextTick();
        expect(mounted.text()).toContain('tt:Title');
        expect(mounted.text()).toContain('tt:Body');
        const options = { name: 'Alice', warning: 'Caution', details: ['Detail'], color: '' };
        const formatted = mounted.open('Title {name}', 'Body {name}', options);
        await plain;
        await nextTick();
        expect(mounted.text()).toContain('tt:Title {name}:' + JSON.stringify(options));
        expect(mounted.text()).toContain('tt:Body {name}:' + JSON.stringify(options));
        expect(mounted.warning()).toBe('tm:Caution:' + JSON.stringify(options));
        expect(mounted.text()).toContain('tm:Detail:' + JSON.stringify(options));
        expect(mounted.color()).toBe('primary');
        mounted.unmount();
        await formatted;
    });

    test.each(['primary', 'error'])('bare keys do not decide a %s prompt', async color => {
        const mounted = mountDialog({ color });
        const pending = mounted.open('Delete?');
        await nextTick();
        for (const key of ['Enter', 'Delete', 'Escape']) {
            expect(mounted.keydown(key).preventDefault).not.toHaveBeenCalled();
        }
        expect(mounted.visibility.mock.calls).toEqual([[true]]);
        mounted.unmount();
        await expect(pending).resolves.toBe(false);
    });
});

describe('TransactionTagSelectionSheet user-visible selection behavior', () => {
    function sheetProps(overrides: Record<string, unknown> = {}) {
        return reactive({ modelValue: ['hidden-selected'], allowAddNewTag: true, enableFilter: true, show: true, ...overrides });
    }

    test('filters case-insensitively, preserves selected hidden tags and reports availability', () => {
        mockTagStore.allTransactionTags = [
            { id: 'food', name: 'Food', hidden: false },
            { id: 'hidden-selected', name: 'Secret', hidden: true },
            { id: 'hidden-other', name: 'Other', hidden: true }
        ];
        mockTagStore.allVisibleTagsCount = 9;
        const mounted = setup(TransactionTagSelectionSheet, sheetProps());
        expect(mounted.bindings.heightClass.value).toBe('tag-selection-huge-sheet');
        expect(mounted.bindings.allTags.value.map((tag: any) => tag.id)).toEqual(['food', 'hidden-selected']);
        expect(mounted.bindings.noAvailableTag.value).toBe(false);

        mounted.bindings.filterContent.value = 'FO';
        expect(mounted.bindings.allTags.value.map((tag: any) => tag.id)).toEqual(['food']);
        mounted.bindings.filterContent.value = 'missing';
        expect(mounted.bindings.allTags.value).toEqual([]);

        mockTagStore.allTransactionTags = [{ id: 'hidden', name: 'Hidden', hidden: true }];
        const hiddenOnly = setup(TransactionTagSelectionSheet, sheetProps());
        expect(hiddenOnly.bindings.noAvailableTag.value).toBe(true);
    });

    test.each([[5, 'tag-selection-large-sheet'], [4, 'tag-selection-default-sheet']])(
        'chooses height for %i visible tags',
        (count, expected) => {
            mockTagStore.allTransactionTags = [{ id: 'tag', name: 'Tag', hidden: false }];
            mockTagStore.allVisibleTagsCount = count;
            expect(setup(TransactionTagSelectionSheet, sheetProps()).bindings.heightClass.value).toBe(expected);
        }
    );

    test('adds and removes checked tags without duplicates, then saves the selection', () => {
        const mounted = setup(TransactionTagSelectionSheet, sheetProps({ modelValue: ['a'] }));
        mounted.bindings.changeTagSelection({ target: { value: 'b', checked: true } });
        mounted.bindings.changeTagSelection({ target: { value: 'b', checked: true } });
        mounted.bindings.changeTagSelection({ target: { value: 'a', checked: false } });
        mounted.bindings.changeTagSelection({ target: { value: 'missing', checked: false } });
        expect(mounted.bindings.selectedItemIds.value).toEqual(['b']);
        expect(mounted.bindings.isChecked('b')).toBe(true);
        expect(mounted.bindings.isChecked('a')).toBe(false);
        mounted.bindings.save();
        expect(mounted.emit).toHaveBeenNthCalledWith(1, 'update:modelValue', ['b']);
        expect(mounted.emit).toHaveBeenNthCalledWith(2, 'update:show', false);
    });

    test('creates and saves a new tag, selects its returned id and supports cancel', async () => {
        const mounted = setup(TransactionTagSelectionSheet, sheetProps({ modelValue: [] }));
        expect(() => mounted.bindings.saveNewTag()).not.toThrow();
        mounted.bindings.addNewTag();
        mounted.bindings.newTag.value.name = 'Travel';
        mounted.bindings.saveNewTag();
        expect(mockShowLoading).toHaveBeenCalled();
        await Promise.resolve();
        await Promise.resolve();
        expect(mockSaveTag).toHaveBeenCalledWith({ tag: expect.objectContaining({ name: 'Travel' }) });
        expect(mockHideLoading).toHaveBeenCalled();
        expect(mounted.bindings.selectedItemIds.value).toEqual(['saved-id']);
        expect(mounted.bindings.newTag.value).toBeNull();

        mounted.bindings.addNewTag();
        mounted.bindings.cancelSaveNewTag();
        expect(mounted.bindings.newTag.value).toBeNull();
    });

    test.each([
        [{ processed: true, message: 'handled' }, false, 'handled error'],
        [{ processed: false, message: 'Save failed' }, true, 'message error'],
        [{ processed: false }, true, 'object fallback']
    ])('handles %s save rejection (%s)', async (error, shouldToast, _name) => {
        mockSaveTag.mockRejectedValueOnce(error);
        const mounted = setup(TransactionTagSelectionSheet, sheetProps({ modelValue: [] }));
        mounted.bindings.addNewTag();
        mounted.bindings.saveNewTag();
        await Promise.resolve();
        await Promise.resolve();
        expect(mockHideLoading).toHaveBeenCalled();
        expect(mockShowToast).toHaveBeenCalledTimes(shouldToast ? 1 : 0);
    });

    test('handles focus/open/closed lifecycle and resets draft selection and filter', () => {
        const props = sheetProps({ modelValue: ['fresh'] });
        const mounted = setup(TransactionTagSelectionSheet, props);
        mounted.bindings.selectedItemIds.value = ['stale'];
        mounted.bindings.filterContent.value = 'query';
        mounted.bindings.addNewTag();
        mounted.bindings.onSearchBarFocus();
        expect(mockScrollSheetToTop).toHaveBeenCalledWith(undefined, window.innerHeight);

        const element = { id: 'sheet' };
        mounted.bindings.onSheetOpen({ $el: element });
        expect(mounted.bindings.selectedItemIds.value).toEqual(['fresh']);
        expect(mounted.bindings.newTag.value).toBeNull();
        expect(mockScrollToSelectedItem).toHaveBeenCalledWith(element, '.page-content', 'li.list-item-selected');

        mounted.bindings.onSheetClosed();
        expect(mounted.bindings.filterContent.value).toBe('');
        expect(mounted.emit).toHaveBeenCalledWith('update:show', false);
    });
});
