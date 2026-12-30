import { afterEach, beforeEach, describe, expect, jest, test } from '@jest/globals';

import { mountWithHostRenderer, type HostNode } from '../../../../helpers/hostRenderer.ts';

type WireResponse = { status: number; data: unknown };
type AccountOption = { id: number; name: string };
const mockGet = jest.fn<(...args: unknown[]) => Promise<WireResponse>>();
const mockPut = jest.fn<(...args: unknown[]) => Promise<WireResponse>>();
const mockPost = jest.fn<(...args: unknown[]) => Promise<WireResponse>>();
const mockPatch = jest.fn<(...args: unknown[]) => Promise<WireResponse>>();
const mockDelete = jest.fn<(...args: unknown[]) => Promise<WireResponse>>();

// Keep the production facade and its envelope adapter. Fake only the Axios boundary.
jest.mock('axios', () => ({
    __esModule: true,
    default: {
        defaults: { baseURL: '', timeout: 0, headers: { common: {} } },
        interceptors: { request: { use: jest.fn() }, response: { use: jest.fn() } },
        get: mockGet,
        put: mockPut,
        post: mockPost,
        patch: mockPatch,
        delete: mockDelete,
        isAxiosError: jest.requireActual<{ isAxiosError: (error: unknown) => boolean }>('axios').isAxiosError
    }
}));
jest.mock('@/locales/helpers.ts', () => ({ useI18n: () => ({ tt: (key: string) => key }) }));

const { h, nextTick, reactive } = jest.requireActual<{
    h(component: unknown, props: Record<string, unknown>): unknown;
    nextTick(): Promise<void>;
    reactive<T extends object>(value: T): T;
}>('vue');
Object.assign(window, { location: { pathname: '/' } });
const { default: Dialog } = jest.requireActual<{ default: unknown }>(
    '@/views/desktop/pairingcenter/components/ParserAccountDefaultsDialog.vue'
);

const route = 'bills/import/v2/parser-account-defaults';
const wechat = { parser_id: 'wechat', name: '微信支付', source_account_id: 71 };
const alipay = { parser_id: 'alipay', name: '支付宝', source_account_id: null };
const accounts = [{ id: 71, name: 'Example wallet' }, { id: 72, name: 'Example bank' }];
const savedText = 'Parser default account saved.';
const unconfirmedText = 'The save result could not be confirmed. Refresh before making more changes.';

function envelope(data: unknown, success = true): WireResponse {
    return { status: 200, data: { success, data } };
}

function deferred<T = WireResponse>() {
    let resolve!: (response: T) => void;
    let reject!: (error: unknown) => void;
    const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail; });
    return { promise, resolve, reject };
}

const unmounts: Array<() => void> = [];

function mountDialog({ open = true, accountOptions = accounts }: {
    open?: boolean;
    accountOptions?: AccountOption[];
} = {}) {
    const props = reactive({ modelValue: open, accountOptions });
    const closed = jest.fn((value: boolean) => { props.modelValue = value; });
    const refreshAccounts = jest.fn<(force: boolean) => Promise<void>>().mockResolvedValue(undefined);
    const Wrapper = { setup: () => () => h(Dialog, { ...props, refreshAccounts, 'onUpdate:modelValue': closed }) };
    const { app, root } = mountWithHostRenderer(Wrapper, {}, [
        'v-dialog', 'v-card', 'v-toolbar', 'v-toolbar-title', 'v-card-text', 'v-card-actions',
        'v-btn', 'v-chip', 'v-select', 'v-spacer', 'v-alert', 'v-table'
    ]);
    unmounts.push(() => app.unmount());
    return { root, props, closed, refreshAccounts };
}

function find(root: HostNode, id: string): HostNode | undefined {
    if (root.props['data-testid'] === 'parser-defaults-' + id) return root;
    for (const child of root.children) {
        const node = find(child, id);
        if (node) return node;
    }
    return undefined;
}

function control(root: HostNode, id: string): HostNode {
    const node = find(root, id);
    if (!node) throw new Error('Missing parser defaults control: ' + id);
    return node;
}

function text(node: HostNode): string {
    return node.text + node.children.map(text).join('');
}

function enabled(node: HostNode): boolean {
    return node.props['disabled'] !== true && node.props['disabled'] !== '';
}

function model(node: HostNode): unknown {
    return 'modelValue' in node.props ? node.props['modelValue'] : node.props['model-value'];
}

function options(node: HostNode): Array<[unknown, unknown]> {
    const items = node.props['items'] as Record<string, unknown>[];
    const title = String(node.props['itemTitle'] ?? node.props['item-title'] ?? 'title');
    const value = String(node.props['itemValue'] ?? node.props['item-value'] ?? 'value');
    return items.map(item => [item[value], item[title]]);
}

function dispatch(node: HostNode, event: string, value: unknown): void {
    const handler = node.props[event];
    if (typeof handler !== 'function') throw new Error('Missing parser defaults event: ' + event);
    handler(value);
}

function activate(node: HostNode): void {
    dispatch(node, 'onClick', { stopPropagation() {}, preventDefault() {} });
}

function click(root: HostNode, id: string): void {
    const node = control(root, id);
    expect(enabled(node)).toBe(true);
    activate(node);
}

async function settle(): Promise<void> {
    await new Promise<void>(resolve => setImmediate(resolve));
    await nextTick();
}

async function select(root: HostNode, id: string, value: string | number): Promise<void> {
    const node = control(root, id);
    expect(enabled(node)).toBe(true);
    expect(options(node).map(([itemValue]) => itemValue)).toContain(value);
    dispatch(node, 'onUpdate:modelValue', value);
    await settle();
}

function dismissAsEscape(root: HostNode): void {
    // Vuetify translates Esc into this public v-dialog event; we use the real SFC's close handler.
    dispatch(control(root, 'overlay'), 'onUpdate:modelValue', false);
}

function expectNoWrites(): void {
    expect(mockPut).not.toHaveBeenCalled();
    expect(mockPost).not.toHaveBeenCalled();
    expect(mockPatch).not.toHaveBeenCalled();
    expect(mockDelete).not.toHaveBeenCalled();
}

beforeEach(() => {
    for (const request of [mockGet, mockPut, mockPost, mockPatch, mockDelete]) {
        request.mockReset().mockRejectedValue(new Error('Unexpected parser defaults request'));
    }
});

afterEach(() => {
    for (const unmount of unmounts.splice(0)) unmount();
});

describe('parser account defaults dialog', () => {
    test('saves multiple changed rows with individual confirmed and unconfirmed outcomes', async () => {
        const stale = { parser_id: 'bank', name: 'Bank', source_account_id: 99 };
        mockGet.mockResolvedValueOnce(envelope([wechat, alipay, stale]));
        mockPut.mockResolvedValueOnce(envelope({ ...wechat, source_account_id: null }))
            .mockRejectedValueOnce(new Error('Response lost'));
        const { root } = mountDialog();
        await settle();
        expect(text(control(root, 'summary'))).toContain('1/3');
        expect(text(control(root, 'summary'))).toContain('No default account: 1');
        expect(text(control(root, 'summary'))).toContain('Default account unavailable: 1');
        expect(text(control(root, 'mapping-bank'))).toContain('Default account unavailable (#99)');
        await select(root, 'account-wechat', 0);
        await select(root, 'account-alipay', 72);
        expectNoWrites();
        click(root, 'save');
        await settle();
        expect(mockPut.mock.calls).toEqual([
            [route, { parser_id: 'wechat', source_account_id: null }],
            [route, { parser_id: 'alipay', source_account_id: 72 }]
        ]);
        expect(text(control(root, 'result-wechat'))).toBe('Saved');
        expect(text(control(root, 'result-alipay'))).toContain(unconfirmedText);
        expect(text(control(root, 'current-wechat'))).toContain('No default account');
        expect(enabled(control(root, 'save'))).toBe(false);
        activate(control(root, 'save'));
        await settle();
        expect(mockPut).toHaveBeenCalledTimes(2);
    });

    test('opens with only a GET, projects the registry and current default, and cannot save without a change', async () => {
        const loading = deferred();
        mockGet.mockReturnValueOnce(loading.promise);
        const dialog = mountDialog({ open: false });
        await settle();
        expect(mockGet).not.toHaveBeenCalled();
        expect(dialog.refreshAccounts).not.toHaveBeenCalled();
        expectNoWrites();

        dialog.props.modelValue = true;
        await settle();
        expect(mockGet.mock.calls).toEqual([[route, { signal: expect.any(AbortSignal) }]]);
        expect(dialog.refreshAccounts.mock.calls).toEqual([[false]]);
        expect(text(control(dialog.root, 'status'))).toContain('Loading parser defaults…');
        expect(enabled(control(dialog.root, 'save'))).toBe(false);
        expectNoWrites();

        loading.resolve(envelope([wechat, alipay]));
        await settle();
        expect(find(dialog.root, 'mapping-wechat')).toBeDefined();
        expect(find(dialog.root, 'mapping-alipay')).toBeDefined();
        expect(enabled(control(dialog.root, 'save'))).toBe(false);
        expect(text(control(dialog.root, 'current-wechat'))).toContain('Example wallet');
        expect(options(control(dialog.root, 'account-wechat'))).toEqual(expect.arrayContaining([
            [71, 'Example wallet'], [72, 'Example bank']
        ]));
        expect(model(control(dialog.root, 'account-wechat'))).toBe(71);
        expect(enabled(control(dialog.root, 'save'))).toBe(false);
        await select(dialog.root, 'account-wechat', 71);
        expect(enabled(control(dialog.root, 'save'))).toBe(false);
        activate(control(dialog.root, 'save'));
        await settle();
        expect(mockGet).toHaveBeenCalledTimes(1);
        expectNoWrites();
    });

    test('keeps independent drafts and removes unchanged choices', async () => {
        mockGet.mockResolvedValueOnce(envelope([wechat, alipay]));
        const { root } = mountDialog();
        await settle();
        await select(root, 'account-wechat', 72);
        await select(root, 'account-alipay', 71);
        expect(model(control(root, 'account-wechat'))).toBe(72);
        expect(model(control(root, 'account-alipay'))).toBe(71);
        await select(root, 'account-wechat', 71);
        expect(model(control(root, 'account-wechat'))).toBe(71);
        expect(model(control(root, 'account-alipay'))).toBe(71);
        expectNoWrites();
    });

    test('an account disappearing from the active choices invalidates the draft without clearing the current default', async () => {
        mockGet.mockResolvedValueOnce(envelope([wechat]));
        const dialog = mountDialog();
        await settle();
        await select(dialog.root, 'account-wechat', 72);
        expect(enabled(control(dialog.root, 'save'))).toBe(true);

        dialog.props.accountOptions = [accounts[0]!];
        await settle();
        expect(options(control(dialog.root, 'account-wechat'))).not.toContainEqual([72, 'Example bank']);
        expect(model(control(dialog.root, 'account-wechat'))).toBe(71);
        expect(text(control(dialog.root, 'current-wechat'))).toContain('Example wallet');
        expect(enabled(control(dialog.root, 'save'))).toBe(false);
        activate(control(dialog.root, 'save'));
        await settle();
        expectNoWrites();
    });

    test('round-trips a new default through Save, Refresh, explicit clear and reopen', async () => {
        const assigned = { ...alipay, source_account_id: 72 };
        mockGet.mockResolvedValueOnce(envelope([alipay]))
            .mockResolvedValueOnce(envelope([assigned]))
            .mockResolvedValueOnce(envelope([alipay]));
        mockPut.mockResolvedValueOnce(envelope(assigned)).mockResolvedValueOnce(envelope(alipay));
        const { root, props } = mountDialog();
        await settle();
        expect(model(control(root, 'account-alipay'))).toBeNull();
        await select(root, 'account-alipay', 72);
        expectNoWrites();
        click(root, 'save');
        await settle();
        expect(model(control(root, 'account-alipay'))).toBe(72);
        expect(enabled(control(root, 'save'))).toBe(false);
        click(root, 'refresh');
        await settle();
        expect(model(control(root, 'account-alipay'))).toBe(72);
        expect(text(control(root, 'current-alipay'))).toContain('Example bank');
        await select(root, 'account-alipay', 0);
        expect(model(control(root, 'account-alipay'))).toBe(0);
        click(root, 'save');
        await settle();
        expect(model(control(root, 'account-alipay'))).toBeNull();
        click(root, 'cancel');
        await settle();
        props.modelValue = true;
        await settle();
        expect(model(control(root, 'account-alipay'))).toBeNull();
        expect(text(control(root, 'current-alipay'))).toContain('No default account');
        expect(enabled(control(root, 'save'))).toBe(false);
        expect(mockGet).toHaveBeenCalledTimes(3);
        expect(mockPut.mock.calls).toEqual([
            [route, { parser_id: 'alipay', source_account_id: 72 }],
            [route, { parser_id: 'alipay', source_account_id: null }]
        ]);
    });

    test('only explicit Save sends the exact JSON, and only a matching reply updates the current account', async () => {
        const pending = deferred();
        mockGet.mockResolvedValueOnce(envelope([wechat, alipay]));
        mockPut.mockReturnValueOnce(pending.promise);
        const dialog = mountDialog();
        await settle();
        await select(dialog.root, 'account-wechat', 72);
        expectNoWrites();

        click(dialog.root, 'save');
        // A second activation already queued before the disabled state must not duplicate the write.
        activate(control(dialog.root, 'save'));
        await settle();
        expect(mockPut.mock.calls).toEqual([[route, { parser_id: 'wechat', source_account_id: 72 }]]);
        expect(enabled(control(dialog.root, 'save'))).toBe(false);
        expect(text(control(dialog.root, 'current-wechat'))).toContain('Example wallet');
        expect(text(dialog.root)).not.toContain(savedText);
        dismissAsEscape(dialog.root);
        await settle();
        expect(dialog.closed).not.toHaveBeenCalled();

        pending.resolve(envelope({ ...wechat, source_account_id: 72 }));
        await settle();
        expect(text(control(dialog.root, 'current-wechat'))).toContain('Example bank');
        expect(text(control(dialog.root, 'status'))).toContain(savedText);
        expect(enabled(control(dialog.root, 'save'))).toBe(false);
        expect(mockGet).toHaveBeenCalledTimes(1);
        expect(mockPut).toHaveBeenCalledTimes(1);
        expect(mockPost).not.toHaveBeenCalled();
        expect(mockPatch).not.toHaveBeenCalled();
        expect(mockDelete).not.toHaveBeenCalled();
    });

    test('an unavailable current account is not mistaken for no default and can be explicitly cleared with no active choices', async () => {
        const missingAccount = { ...wechat, source_account_id: 999 };
        mockGet.mockResolvedValueOnce(envelope([missingAccount]));
        mockPut.mockResolvedValueOnce(envelope({ ...wechat, source_account_id: null }));
        const { root } = mountDialog({ accountOptions: [] });
        await settle();
        const current = text(control(root, 'current-wechat'));
        expect(model(control(root, 'account-wechat'))).toBeNull();
        expect(current).toContain('Default account unavailable');
        expect(current).toContain('999');
        expect(current).not.toContain('No default account');
        expect(enabled(control(root, 'save'))).toBe(false);
        expectNoWrites();

        expect(options(control(root, 'account-wechat'))).toEqual([[0, 'Clear default account']]);
        await select(root, 'account-wechat', 0);
        expectNoWrites();
        click(root, 'save');
        await settle();
        expect(mockPut.mock.calls).toEqual([[route, { parser_id: 'wechat', source_account_id: null }]]);
        expect(text(control(root, 'current-wechat'))).toContain('No default account');
        expect(text(control(root, 'status'))).toContain(savedText);
        expect(enabled(control(root, 'save'))).toBe(false);
    });

    test.each<[string, () => Promise<WireResponse>]>([
        ['an HTTP rejection', () => Promise.reject({
            isAxiosError: true,
            response: { status: 400, data: { success: false, error: 'source_account_id must identify an active account owned by the current user' } }
        })],
        ['a 2xx failure envelope', () => Promise.resolve(envelope({ ...wechat, source_account_id: 72 }, false))],
        ['a 2xx response with no data', () => Promise.resolve({ status: 200, data: { success: true } })],
        ['a receipt for another parser', () => Promise.resolve(envelope({ ...alipay, source_account_id: 72 }))],
        ['a receipt for another account', () => Promise.resolve(envelope(wechat))]
    ])('does not claim success or write again after %s', async (_scenario, respond) => {
        mockGet.mockResolvedValueOnce(envelope([wechat, alipay]));
        mockPut.mockImplementationOnce(respond);
        const { root } = mountDialog();
        await settle();
        await select(root, 'account-wechat', 72);
        click(root, 'save');
        await settle();

        expect(text(control(root, 'current-wechat'))).toContain('Example wallet');
        const status = control(root, 'status');
        expect(model(control(root, 'account-wechat'))).toBe(72);
        expect(status.props['role']).toBe('alert');
        expect(text(status)).toContain(unconfirmedText);
        expect(text(root)).not.toContain(savedText);
        expect(enabled(control(root, 'save'))).toBe(false);
        activate(control(root, 'save'));
        await settle();
        expect(mockPut).toHaveBeenCalledTimes(1);
        expect(mockGet).toHaveBeenCalledTimes(1);
    });

    test('explicit Refresh after an unconfirmed write replaces the readback and discards the draft without retrying', async () => {
        mockGet.mockResolvedValueOnce(envelope([wechat, alipay]))
            .mockResolvedValueOnce(envelope([{ ...wechat, source_account_id: 72 }]));
        mockPut.mockRejectedValueOnce(new Error('Response lost'));
        const { root } = mountDialog();
        await settle();
        await select(root, 'account-wechat', 72);
        click(root, 'save');
        await settle();
        expect(text(control(root, 'status'))).toContain(unconfirmedText);
        click(root, 'refresh');
        await settle();
        expect(mockGet.mock.calls).toEqual([
            [route, { signal: expect.any(AbortSignal) }], [route, { signal: expect.any(AbortSignal) }]
        ]);
        expect(text(control(root, 'current-wechat'))).toContain('Example bank');
        expect(text(root)).not.toContain(unconfirmedText);
        expect(text(root)).not.toContain(savedText);
        expect(model(control(root, 'account-wechat'))).toBe(72);
        expect(enabled(control(root, 'save'))).toBe(false);
        expect(mockPut).toHaveBeenCalledTimes(1);
    });

    test('Refresh waits for the current account directory before projecting a newly available default', async () => {
        mockGet.mockResolvedValue(envelope([wechat]));
        const pendingAccounts = deferred<void>();
        const dialog = mountDialog({ accountOptions: [] });
        await settle();
        expect(text(control(dialog.root, 'current-wechat'))).toContain('Default account unavailable');
        dialog.refreshAccounts.mockImplementationOnce(async () => {
            await pendingAccounts.promise;
            dialog.props.accountOptions = accounts;
        });

        click(dialog.root, 'refresh');
        await settle();
        expect(dialog.refreshAccounts.mock.calls).toEqual([[false], [true]]);
        expect(mockGet).toHaveBeenCalledTimes(2);
        expect(text(control(dialog.root, 'status'))).toContain('Loading parser defaults…');
        expect(find(dialog.root, 'current-wechat')).toBeUndefined();
        expect(enabled(control(dialog.root, 'save'))).toBe(false);
        expectNoWrites();

        pendingAccounts.resolve(undefined);
        await settle();
        expect(text(control(dialog.root, 'current-wechat'))).toContain('Example wallet');
        expect(options(control(dialog.root, 'account-wechat'))).toContainEqual([72, 'Example bank']);
        expect(enabled(control(dialog.root, 'save'))).toBe(false);
        expectNoWrites();
    });

    test.each(['Cancel', 'Esc'])('%s closes with a pending draft and never writes', async action => {
        mockGet.mockResolvedValueOnce(envelope([wechat]));
        const dialog = mountDialog();
        await settle();
        await select(dialog.root, 'account-wechat', 72);
        expect(enabled(control(dialog.root, 'save'))).toBe(true);
        if (action === 'Cancel') click(dialog.root, 'cancel');
        else dismissAsEscape(dialog.root);
        await settle();
        expect(dialog.closed.mock.calls).toEqual([[false]]);
        expect(dialog.props.modelValue).toBe(false);
        expect(mockGet).toHaveBeenCalledTimes(1);
        expectNoWrites();
    });

    test.each(['success', 'failure'])('ignores the previous open’s late GET %s after a newer open', async outcome => {
        const old = deferred();
        mockGet.mockReturnValueOnce(old.promise)
            .mockResolvedValueOnce(envelope([{ ...wechat, source_account_id: 72 }]));
        const dialog = mountDialog();
        await settle();
        const oldSignal = (mockGet.mock.calls[0]?.[1] as { signal: AbortSignal }).signal;
        click(dialog.root, 'cancel');
        await settle();
        expect(oldSignal.aborted).toBe(true);
        dialog.props.modelValue = true;
        await settle();
        await select(dialog.root, 'account-wechat', 71);
        expect(text(control(dialog.root, 'current-wechat'))).toContain('Example bank');

        if (outcome === 'success') old.resolve(envelope([alipay]));
        else old.reject(new Error('Older read failed'));
        await settle();
        expect(find(dialog.root, 'mapping-alipay')).toBeUndefined();
        expect(text(control(dialog.root, 'current-wechat'))).toContain('Example bank');
        expect(model(control(dialog.root, 'account-wechat'))).toBe(71);
        expect(enabled(control(dialog.root, 'save'))).toBe(true);
        expect(mockGet).toHaveBeenCalledTimes(2);
        expectNoWrites();
    });

    test.each<[string, () => Promise<WireResponse>, string]>([
        ['read rejection', () => Promise.reject(new Error('Read failed')), 'Could not load parser defaults.'],
        ['missing registry data', () => Promise.resolve({ status: 200, data: { success: true } }), 'Could not load parser defaults.'],
        ['empty registry', () => Promise.resolve(envelope([])), 'No parsers available']
    ])('shows %s without offering a write', async (_scenario, respond, message) => {
        mockGet.mockImplementationOnce(respond);
        const { root } = mountDialog();
        await settle();
        expect(text(control(root, 'status'))).toContain(message);
        expect(enabled(control(root, 'save'))).toBe(false);
        expect(mockGet).toHaveBeenCalledTimes(1);
        expectNoWrites();
    });

    test('clearly communicates that parser defaults apply only during initial import and not reclassify', async () => {
        mockGet.mockResolvedValueOnce(envelope([wechat, alipay]));
        const { root } = mountDialog();
        await settle();
        const noticeText = text(control(root, 'scope-notice'));
        expect(noticeText).toContain('Parser account defaults apply only during initial import and do not affect reclassify.');
        expectNoWrites();
    });
});
