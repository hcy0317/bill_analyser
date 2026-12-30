import { afterEach, beforeEach, describe, expect, jest, test } from '@jest/globals';

import type { ImportPreviewRecord, ImportPreviewSourceSummary } from '@/models/import_preview.ts';
import { mountWithHostRenderer, type HostNode } from '../../../../../helpers/hostRenderer.ts';

type WireResponse = { status: number; data: unknown };

const mockGet = jest.fn<(...args: unknown[]) => Promise<WireResponse>>();
const mockPut = jest.fn<(...args: unknown[]) => Promise<WireResponse>>();
const mockPost = jest.fn<(...args: unknown[]) => Promise<WireResponse>>();
const mockDelete = jest.fn<(...args: unknown[]) => Promise<WireResponse>>();

jest.mock('axios', () => ({
    __esModule: true,
    default: {
        get: mockGet,
        put: mockPut,
        post: mockPost,
        delete: mockDelete,
        isAxiosError: jest.requireActual<{ isAxiosError: (error: unknown) => boolean }>('axios').isAxiosError
    }
}));
jest.mock('@/lib/services.ts', () => jest.requireActual('@/lib/services/importPreview.ts'));
jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({
        tt: (key: string) => key,
        getCurrentLanguageTag: () => 'zh-Hans',
        formatAmountToLocalizedNumerals: (amountCents: number) => String(amountCents)
    })
}));

const { h, nextTick, reactive } = jest.requireActual<{
    h(component: unknown, props: Record<string, unknown>): unknown;
    nextTick(): Promise<void>;
    reactive<T extends object>(value: T): T;
}>('vue');
const Dialog = (jest.requireActual('@/views/desktop/transactions/import/import-dialog/ImportPreviewSourceBindingDialog.vue') as {
    default: unknown;
}).default;

const sessionA = 'review / A';
const sessionB = 'review B';
const route = (sessionId = sessionA) => `bills/import/v2/preview/${encodeURIComponent(sessionId)}`;
const sourceA: ImportPreviewSourceSummary = {
    source_id: 31, source_version: 4, source_index: 0, filename: 'sample-a.csv', parser_id: 'synthetic', linked_preview_count: 2
};
const sourceB: ImportPreviewSourceSummary = {
    source_id: 32, source_version: 7, source_index: 1, filename: 'sample-b.csv', parser_id: 'synthetic', linked_preview_count: 1
};
const accountOptions = [{ id: 71, name: 'Sample wallet' }, { id: 72, name: 'Sample bank' }];

function dataEnvelope(data: unknown, success = true): WireResponse {
    return { status: 200, data: { success, data } };
}

function pageResponse(
    rows: ImportPreviewRecord[],
    { source = sourceA, page = 1, pageSize = 10, total = rows.length } = {}
): WireResponse {
    return dataEnvelope({
        preview: rows, page, page_size: pageSize, total,
        query: { filters: { source: { source_id: source.source_id, source_version: source.source_version } } }
    });
}

function row(id: number, version = 3): ImportPreviewRecord {
    return {
        id, row_version: version, preview_type: 'expense', dedup_type: 'remaining', dedup_source_ids: [id + 1000],
        preview_source_account_id: null, preview_destination_account_id: null, preview_destination_amount_cents: 0,
        preview_date: '2026-01-03', preview_amount_cents: 1234, preview_description: 'Synthetic preview row'
    };
}

function boundRow(id: number, version: number, account = 72): ImportPreviewRecord {
    return { ...row(id, version), preview_source_account_id: account, preview_description: 'Authoritative readback' };
}

function deferredResponse() {
    let resolve!: (response: WireResponse) => void;
    const promise = new Promise<WireResponse>(done => { resolve = done; });
    return { promise, resolve };
}

function conflict(code: string, data?: unknown): unknown {
    return { isAxiosError: true, response: { status: 409, data: { success: false, code, data } } };
}

const unmounts: Array<() => void> = [];

function mountDialog(options: { modelValue?: boolean; sessionId?: string | null } = {}) {
    const props = reactive({ modelValue: true, sessionId: sessionA as string | null, accountOptions, ...options });
    const bound = jest.fn();
    const close = jest.fn((open: boolean) => { props.modelValue = open; });
    const Wrapper = {
        setup: () => () => h(Dialog, { ...props, onBound: bound, 'onUpdate:modelValue': close })
    };
    const { app, root } = mountWithHostRenderer(Wrapper, {}, [
        'v-dialog', 'v-card', 'v-toolbar', 'v-toolbar-title', 'v-card-text', 'v-card-actions', 'v-select', 'v-alert',
        'v-btn', 'v-divider', 'v-list', 'v-list-item', 'v-list-item-title', 'v-spacer', 'v-progress-linear'
    ]);
    unmounts.push(() => app.unmount());
    return { root, props, bound, close };
}

function find(root: HostNode, name: string): HostNode | undefined {
    if (root.props['data-testid'] === `source-binding-${name}`) return root;
    for (const child of root.children) {
        const match = find(child, name);
        if (match) return match;
    }
    return undefined;
}

function text(node: HostNode): string {
    return node.text + node.children.map(text).join('');
}

function control(root: HostNode, name: string): HostNode {
    const node = find(root, name);
    if (!node) throw new Error(`Missing source-binding control: ${name}`);
    return node;
}

function enabled(node: HostNode | undefined): boolean {
    return node !== undefined && node.props['disabled'] !== true && node.props['disabled'] !== '';
}

function dispatch(node: HostNode, event: string, value: unknown): void {
    const handler = node.props[event];
    if (typeof handler !== 'function') throw new Error(`Missing source-binding event: ${event}`);
    handler(value);
}

function select(root: HostNode, name: 'source' | 'account', id: number | null): void {
    dispatch(control(root, name), 'onUpdate:modelValue', id);
}

function click(root: HostNode, name: string): void {
    const node = control(root, name);
    expect(enabled(node)).toBe(true);
    dispatch(node, 'onClick', { stopPropagation: jest.fn(), preventDefault: jest.fn() });
}

async function settle(): Promise<void> {
    await new Promise<void>(resolve => setImmediate(resolve));
    await nextTick();
}

async function selectSourceAndAccount(root: HostNode, source = sourceA, account = 72): Promise<void> {
    select(root, 'source', source.source_id);
    await settle();
    select(root, 'account', account);
    await settle();
}

function expectNoWrites(): void {
    expect(mockPut).not.toHaveBeenCalled();
    expect(mockPost).not.toHaveBeenCalled();
    expect(mockDelete).not.toHaveBeenCalled();
}

beforeEach(() => {
    for (const request of [mockGet, mockPut, mockPost, mockDelete]) {
        request.mockReset().mockRejectedValue(new Error('Unexpected request in source binding test'));
    }
});

afterEach(() => {
    for (const unmount of unmounts.splice(0)) unmount();
});

describe('source-scoped import preview binding', () => {
    test('opens read-only, then binds just the explicitly clicked row and publishes only the server row', async () => {
        mockGet.mockResolvedValueOnce(dataEnvelope([sourceA, sourceB]))
            .mockResolvedValueOnce(pageResponse([row(101), row(102, 6)]));
        const pending = deferredResponse();
        mockPut.mockReturnValueOnce(pending.promise);
        const dialog = mountDialog({ modelValue: false });
        await settle();
        expect(mockGet).not.toHaveBeenCalled();
        expectNoWrites();

        dialog.props.modelValue = true;
        await settle();
        expect(mockGet).toHaveBeenCalledTimes(1);
        expect(mockGet).toHaveBeenCalledWith(`${route()}/sources`, expect.objectContaining({ signal: expect.any(AbortSignal) }));
        expect(text(dialog.root)).toContain('按来源绑定账户');
        const sourceProps = control(dialog.root, 'source').props;
        expect('model-value' in sourceProps ? sourceProps['model-value'] : sourceProps['modelValue']).toBeNull();
        expect(sourceProps['items']).toEqual([{ id: 31, name: 'sample-a.csv (#0)' }, { id: 32, name: 'sample-b.csv (#1)' }]);
        expectNoWrites();

        select(dialog.root, 'source', sourceA.source_id);
        await settle();
        expect(mockGet).toHaveBeenCalledTimes(2);
        expect(mockGet).toHaveBeenLastCalledWith(route(), expect.objectContaining({
            params: { page: 1, page_size: expect.any(Number), source_id: 31, source_version: 4 },
            signal: expect.any(AbortSignal)
        }));
        expect(enabled(find(dialog.root, 'bind-102'))).toBe(false);
        select(dialog.root, 'account', 999);
        await settle();
        expect(enabled(find(dialog.root, 'bind-102'))).toBe(false);
        select(dialog.root, 'account', 71);
        select(dialog.root, 'account', 72);
        await settle();
        expect(mockGet).toHaveBeenCalledTimes(2);
        expectNoWrites();

        click(dialog.root, 'bind-102');
        await settle();
        expect(mockPut.mock.calls).toEqual([[`${route()}/update`, {
            id: 102,
            expected_row_version: 6,
            expected_source: { source_id: 31, source_version: 4 },
            sourceAccountId: 72
        }]]);
        expect(dialog.bound).not.toHaveBeenCalled();
        expect(enabled(find(dialog.root, 'bind-101'))).toBe(false);
        expect(enabled(find(dialog.root, 'close'))).toBe(false);

        const authority = boundRow(102, 7);
        pending.resolve(dataEnvelope({ updated: true, previewItem: authority }));
        await settle();
        expect(dialog.bound.mock.calls).toEqual([[{ sessionId: sessionA, id: 102, expectedRowVersion: 6, row: authority }]]);
        expect(enabled(find(dialog.root, 'bind-102'))).toBe(false);
        expect(enabled(find(dialog.root, 'bind-101'))).toBe(true);
        expect(mockPost).not.toHaveBeenCalled();
        expect(mockDelete).not.toHaveBeenCalled();
        expect(mockGet).toHaveBeenCalledTimes(2);
        click(dialog.root, 'close');
        await settle();
        expect(dialog.close).toHaveBeenCalledWith(false);
    });

    test('a row-version conflict does not apply its snapshot, reload, or retry until the user refreshes that row', async () => {
        const fresh = row(101, 8);
        mockGet.mockResolvedValueOnce(dataEnvelope([sourceA]))
            .mockResolvedValueOnce(pageResponse([row(101)]))
            .mockResolvedValueOnce(pageResponse([fresh]));
        mockPut.mockRejectedValueOnce(conflict('PREVIEW_ROW_VERSION_CONFLICT', {
            expected_row_version: 3, actual_row_version: 7,
            previewItem: { ...row(101, 7), preview_description: 'unaccepted conflict snapshot' }
        })).mockResolvedValueOnce(dataEnvelope({ updated: true, previewItem: boundRow(101, 9) }));
        const dialog = mountDialog();
        await settle();
        await selectSourceAndAccount(dialog.root);
        click(dialog.root, 'bind-101');
        await settle();

        expect(dialog.bound).not.toHaveBeenCalled();
        expect(text(dialog.root)).not.toContain('unaccepted conflict snapshot');
        expect(find(dialog.root, 'row-error-101')).toBeDefined();
        expect(mockGet).toHaveBeenCalledTimes(2);
        expect(mockPut).toHaveBeenCalledTimes(1);
        expect(enabled(find(dialog.root, 'bind-101'))).toBe(false);
        click(dialog.root, 'refresh-101');
        await settle();
        expect(mockGet).toHaveBeenCalledTimes(3);
        expect(mockGet).toHaveBeenLastCalledWith(route(), expect.objectContaining({
            params: expect.objectContaining({ source_id: 31, source_version: 4 })
        }));
        expect(mockPut).toHaveBeenCalledTimes(1);
        expect(dialog.bound).not.toHaveBeenCalled();

        click(dialog.root, 'bind-101');
        await settle();
        expect(mockPut).toHaveBeenLastCalledWith(`${route()}/update`, {
            id: 101, expected_row_version: 8, expected_source: { source_id: 31, source_version: 4 }, sourceAccountId: 72
        });
        expect(dialog.bound).toHaveBeenCalledTimes(1);
    });

    test('a source conflict requires an explicit directory refresh, a source re-selection, and a new row click', async () => {
        const restaged = { ...sourceA, source_version: 5 };
        mockGet.mockResolvedValueOnce(dataEnvelope([sourceA]))
            .mockResolvedValueOnce(pageResponse([row(101), row(102)]))
            .mockResolvedValueOnce(dataEnvelope([restaged]))
            .mockResolvedValueOnce(pageResponse([row(103, 2)], { source: restaged }));
        mockPut.mockRejectedValueOnce(conflict('IMPORT_PREVIEW_SOURCE_CONFLICT'))
            .mockResolvedValueOnce(dataEnvelope({ updated: true, previewItem: boundRow(103, 3) }));
        const dialog = mountDialog();
        await settle();
        await selectSourceAndAccount(dialog.root);
        click(dialog.root, 'bind-101');
        await settle();

        expect(mockGet).toHaveBeenCalledTimes(2);
        expect(mockPut).toHaveBeenCalledTimes(1);
        expect(dialog.bound).not.toHaveBeenCalled();
        expect(enabled(find(dialog.root, 'bind-101'))).toBe(false);
        expect(enabled(find(dialog.root, 'bind-102'))).toBe(false);
        click(dialog.root, 'refresh-101');
        await settle();
        expect(mockGet).toHaveBeenCalledTimes(3);
        expect(mockGet.mock.lastCall?.[0]).toBe(`${route()}/sources`);
        expect(enabled(find(dialog.root, 'bind-101'))).toBe(false);
        select(dialog.root, 'source', restaged.source_id);
        await settle();
        expect(mockGet).toHaveBeenLastCalledWith(route(), expect.objectContaining({
            params: expect.objectContaining({ source_id: 31, source_version: 5 })
        }));
        expect(mockPut).toHaveBeenCalledTimes(1);
        expect(dialog.bound).not.toHaveBeenCalled();
        expect(enabled(find(dialog.root, 'bind-103'))).toBe(false);
        select(dialog.root, 'account', 72);
        await settle();
        expect(mockPut).toHaveBeenCalledTimes(1);
        click(dialog.root, 'bind-103');
        await settle();
        expect(mockPut).toHaveBeenLastCalledWith(`${route()}/update`, {
            id: 103, expected_row_version: 2, expected_source: { source_id: 31, source_version: 5 }, sourceAccountId: 72
        });
        expect(dialog.bound).toHaveBeenCalledTimes(1);
    });

    test('paging keeps the source pinned, and changing source clears the chosen account', async () => {
        const pagedSource = { ...sourceA, linked_preview_count: 41 };
        const first = pageResponse([row(101)], { source: pagedSource, total: 41 });
        mockGet.mockResolvedValueOnce(dataEnvelope([pagedSource, sourceB]))
            .mockResolvedValueOnce(first)
            .mockResolvedValueOnce(pageResponse([row(102)], { source: pagedSource, page: 2, total: 41 }))
            .mockResolvedValueOnce(first)
            .mockResolvedValueOnce(pageResponse([row(103)], { source: sourceB }));
        const dialog = mountDialog();
        await settle();
        await selectSourceAndAccount(dialog.root);
        expect(enabled(find(dialog.root, 'prev'))).toBe(false);
        click(dialog.root, 'next');
        await settle();
        expect(mockGet).toHaveBeenLastCalledWith(route(), expect.objectContaining({
            params: expect.objectContaining({ page: 2, source_id: 31, source_version: 4 })
        }));
        expect(enabled(find(dialog.root, 'bind-102'))).toBe(true);
        click(dialog.root, 'prev');
        await settle();
        expect(mockGet).toHaveBeenLastCalledWith(route(), expect.objectContaining({
            params: expect.objectContaining({ page: 1, source_id: 31, source_version: 4 })
        }));
        expect(enabled(find(dialog.root, 'bind-101'))).toBe(true);
        select(dialog.root, 'source', sourceB.source_id);
        await settle();
        expect(mockGet).toHaveBeenLastCalledWith(route(), expect.objectContaining({
            params: expect.objectContaining({ page: 1, source_id: 32, source_version: 7 })
        }));
        expect(enabled(find(dialog.root, 'bind-103'))).toBe(false);
        expectNoWrites();
        expect(dialog.bound).not.toHaveBeenCalled();
    });

    test('closing and reopening the same session discards a late directory response', async () => {
        const previousDirectory = deferredResponse();
        mockGet.mockReturnValueOnce(previousDirectory.promise)
            .mockResolvedValueOnce(dataEnvelope([sourceB]))
            .mockResolvedValueOnce(pageResponse([row(101)], { source: sourceB }));
        const dialog = mountDialog();
        await settle();
        const firstSignal = (mockGet.mock.lastCall?.[1] as { signal: AbortSignal }).signal;
        click(dialog.root, 'close');
        await settle();
        expect(firstSignal.aborted).toBe(true);
        dialog.props.modelValue = true;
        await settle();
        previousDirectory.resolve(dataEnvelope([sourceA]));
        await settle();
        await selectSourceAndAccount(dialog.root, sourceB);
        expect(mockGet).toHaveBeenCalledTimes(3);
        expect(mockGet).toHaveBeenLastCalledWith(route(), expect.objectContaining({
            params: expect.objectContaining({ source_id: 32, source_version: 7 })
        }));
        expect(enabled(find(dialog.root, 'bind-101'))).toBe(true);
        expectNoWrites();
    });

    test('late source-page evidence cannot be rebound into a different session with the same row ID', async () => {
        const oldPage = deferredResponse();
        mockGet.mockResolvedValueOnce(dataEnvelope([sourceA])).mockReturnValueOnce(oldPage.promise)
            .mockResolvedValueOnce(dataEnvelope([sourceB]))
            .mockResolvedValueOnce(pageResponse([row(101, 12)], { source: sourceB }));
        const dialog = mountDialog();
        await settle();
        select(dialog.root, 'source', sourceA.source_id);
        await settle();
        const oldConfig = mockGet.mock.lastCall?.[1] as { signal: AbortSignal };
        dialog.props.sessionId = sessionB;
        await settle();
        expect(oldConfig.signal.aborted).toBe(true);
        await selectSourceAndAccount(dialog.root, sourceB);

        oldPage.resolve(pageResponse([row(101, 3)]));
        await settle();
        expectNoWrites();
        expect(dialog.bound).not.toHaveBeenCalled();
        mockPut.mockResolvedValueOnce(dataEnvelope({ updated: true, previewItem: boundRow(101, 13) }));
        click(dialog.root, 'bind-101');
        await settle();
        expect(mockPut.mock.calls).toEqual([[`${route(sessionB)}/update`, {
            id: 101, expected_row_version: 12, expected_source: { source_id: 32, source_version: 7 }, sourceAccountId: 72
        }]]);
        expect(dialog.bound).toHaveBeenCalledWith({ sessionId: sessionB, id: 101, expectedRowVersion: 12, row: boundRow(101, 13) });
    });

    test('holds one in-flight write across a session switch and does not publish a late receipt', async () => {
        const oldWrite = deferredResponse();
        const authority = boundRow(101, 13);
        mockGet.mockResolvedValueOnce(dataEnvelope([sourceA]))
            .mockResolvedValueOnce(pageResponse([row(101)]))
            .mockResolvedValueOnce(dataEnvelope([sourceB]))
            .mockResolvedValueOnce(pageResponse([row(101, 12)], { source: sourceB }));
        mockPut.mockReturnValueOnce(oldWrite.promise)
            .mockResolvedValueOnce(dataEnvelope({ updated: true, previewItem: authority }));
        const dialog = mountDialog();
        await settle();
        await selectSourceAndAccount(dialog.root);
        click(dialog.root, 'bind-101');
        await settle();
        dialog.props.sessionId = sessionB;
        await settle();
        expect(mockGet.mock.lastCall?.[0]).toBe(`${route(sessionB)}/sources`);
        expect(enabled(find(dialog.root, 'close'))).toBe(false);
        expect(enabled(find(dialog.root, 'bind-101'))).toBe(false);
        expect(mockPut).toHaveBeenCalledTimes(1);

        oldWrite.resolve(dataEnvelope({ updated: true, previewItem: boundRow(101, 4) }));
        await settle();
        expect(dialog.bound).not.toHaveBeenCalled();
        expect(mockGet).toHaveBeenCalledTimes(3);
        expect(mockPut).toHaveBeenCalledTimes(1);
        await selectSourceAndAccount(dialog.root, sourceB);
        expect(mockPut).toHaveBeenCalledTimes(1);
        click(dialog.root, 'bind-101');
        await settle();
        expect(mockPut).toHaveBeenLastCalledWith(`${route(sessionB)}/update`, {
            id: 101, expected_row_version: 12, expected_source: { source_id: 32, source_version: 7 }, sourceAccountId: 72
        });
        expect(dialog.bound.mock.calls).toEqual([[{ sessionId: sessionB, id: 101, expectedRowVersion: 12, row: authority }]]);
    });

    test.each<[string, WireResponse]>([
        ['missing directory data', { status: 200, data: { success: true, result: [sourceA] } }],
        ['unsuccessful directory', dataEnvelope([sourceA], false)],
        ['missing source version', dataEnvelope([{ ...sourceA, source_version: undefined }])],
        ['unsafe source version', dataEnvelope([{ ...sourceA, source_version: Number.MAX_SAFE_INTEGER + 1 }])]
    ])('keeps %s from authorizing a page or write', async (_label, response) => {
        mockGet.mockResolvedValueOnce(response);
        const dialog = mountDialog();
        await settle();
        const sourceSelect = find(dialog.root, 'source');
        if (sourceSelect) dispatch(sourceSelect, 'onUpdate:modelValue', sourceA.source_id);
        await settle();
        expect(mockGet).toHaveBeenCalledTimes(1);
        expect(enabled(find(dialog.root, 'bind-101'))).toBe(false);
        expectNoWrites();
        expect(dialog.bound).not.toHaveBeenCalled();
    });

    test.each<[string, WireResponse]>([
        ['a page number different from the request', pageResponse([row(101)], { page: 2 })],
        ['a non-record page member', dataEnvelope({ preview: [null], total: 1, page: 1, page_size: 10 })]
    ])('rejects %s until an explicit page refresh', async (_label, invalidPage) => {
        mockGet.mockResolvedValueOnce(dataEnvelope([sourceA]))
            .mockResolvedValueOnce(invalidPage)
            .mockResolvedValueOnce(pageResponse([row(101, 4)]));
        const dialog = mountDialog();
        await settle();
        await selectSourceAndAccount(dialog.root);
        expect(mockGet).toHaveBeenCalledTimes(2);
        expect(enabled(find(dialog.root, 'bind-101'))).toBe(false);
        expectNoWrites();

        click(dialog.root, 'page-refresh');
        await settle();
        expect(mockGet).toHaveBeenCalledTimes(3);
        expect(enabled(find(dialog.root, 'bind-101'))).toBe(true);
        expectNoWrites();
        expect(dialog.bound).not.toHaveBeenCalled();
    });

    test('does not offer a binding for rows with missing, invalid or ineligible authority', async () => {
        mockGet.mockResolvedValueOnce(dataEnvelope([sourceA]))
            .mockResolvedValueOnce(dataEnvelope({ preview: [
                { ...row(101), row_version: undefined },
                { ...row(102), row_version: Number.MAX_SAFE_INTEGER + 1 },
                { ...row(103), preview_type: { unrecognized: true } },
                { ...row(104), dedup_source_ids: undefined },
                { ...row(105), dedup_source_ids: [1005, 1006] },
                { ...row(106), preview_type: 'transfer', preview_amount_cents: undefined },
                { ...row(107), preview_source_account_id: 71 },
                { ...row(108), preview_destination_account_id: 72 },
                { ...row(109), dedup_type: 'platform_bank' },
                { ...row(110), preview_destination_amount_cents: 1234 }
            ], total: 10, page: 1, page_size: 10 }));
        const dialog = mountDialog();
        await settle();
        await selectSourceAndAccount(dialog.root);
        expect(mockGet).toHaveBeenCalledTimes(2);
        for (const id of [101, 102, 103, 104, 105, 106, 107, 108, 109, 110]) {
            const bind = control(dialog.root, `bind-${id}`);
            expect(enabled(bind)).toBe(false);
            // The guard also rejects an already queued event from a disabled row.
            dispatch(bind, 'onClick', {});
        }
        expectNoWrites();
        expect(dialog.bound).not.toHaveBeenCalled();
    });

    test.each<[string, unknown]>([
        ['missing updated flag', { previewItem: boundRow(101, 4) }],
        ['missing row', { updated: true }],
        ['wrong row', { updated: true, previewItem: boundRow(102, 4) }],
        ['non-advancing row version', { updated: true, previewItem: boundRow(101, 3) }],
        ['unsafe row version', { updated: true, previewItem: boundRow(101, Number.MAX_SAFE_INTEGER + 1) }],
        ['wrong account', { updated: true, previewItem: boundRow(101, 4, 71) }]
    ])('never reports %s as a successful write', async (_label, result) => {
        mockGet.mockResolvedValueOnce(dataEnvelope([sourceA])).mockResolvedValueOnce(pageResponse([row(101)]));
        mockPut.mockResolvedValueOnce(dataEnvelope(result));
        const dialog = mountDialog();
        await settle();
        await selectSourceAndAccount(dialog.root);
        click(dialog.root, 'bind-101');
        await settle();
        expect(mockPut).toHaveBeenCalledTimes(1);
        expect(mockGet).toHaveBeenCalledTimes(2);
        expect(dialog.bound).not.toHaveBeenCalled();
        expect(enabled(find(dialog.root, 'bind-101'))).toBe(false);
    });
});
