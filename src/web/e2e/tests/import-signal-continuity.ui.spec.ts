import { test, expect, type Page } from '@playwright/test';

function snapshot(signals: string[]) {
    return { projection_version: 1, signals, issues: [], effective: { category_id: null, source_account_id: 21, destination_account_id: null },
        decisions: Object.fromEntries(['transfer', 'history', 'learning', 'llm'].map(family => [family, { status: signals.includes(family) ? 'pending' : 'absent', has_evidence: signals.includes(family) }])) };
}
async function fixture(page: Page, selectedIds = [1, 201]) {
    await page.addInitScript(() => {
        localStorage.setItem('ebk_user_token', 't05-browser-fixture-only');
        localStorage.setItem('ebk_last_login_time', String(Date.now()));
        localStorage.setItem('ebk_user_info', JSON.stringify({ uid: '1', username: 'fixture', language: 'zh_Hans', defaultCurrency: 'CNY' }));
    });
    const preview = Array.from({ length: 201 }, (_, index) => ({
        id: index + 1, row_version: 2, preview_selected: selectedIds.includes(index + 1), category_id: null as number | null,
        preview_amount_cents: 12345, preview_type: '支出', preview_source_account_id: 21, preview_date: '2026-10-03 12:00:00',
        preview_counterparty: `账单 ${index + 1}`, preview_description: '原始说明', preview_parser_id: 'test',
        preview_state: snapshot(index === 0 || index === 200 ? ['llm'] : ['parser']),
        matching: { llm: { review_status: 'pending', reason: '待审核候选', suggested_category_id: 11 } }
    }));
    const writes: Array<Record<string, unknown>> = [];
    const plannedSelections: number[][] = [];
    const confirms: Array<Record<string, unknown>> = [];
    const pages: number[] = [];
    await page.route('**/api/**', async route => {
        const url = new URL(route.request().url());
        let result: unknown = [];
        if (url.pathname.endsWith('/update')) {
            const body = route.request().postDataJSON() as Record<string, unknown>; writes.push(body);
            const row = preview[0]!;
            if (writes.length === 1) {
                row.row_version = 3;
                await route.fulfill({ status: 409, json: { code: 'PREVIEW_ROW_VERSION_CONFLICT', data: { expected_row_version: 2, actual_row_version: 3, previewItem: row } } });
                return;
            }
            expect(body['expected_row_version']).toBe(3);
            expect(body['sourceAccountId']).toBeUndefined();
            expect(body['amountCents']).toBeUndefined();
            row.row_version = 4; row.category_id = Number(body['categoryId']); row.preview_state = snapshot(['parser']);
            // Stale display evidence must not resurrect a cleared signal after refresh/reentry.
            result = { updated: true, previewItem: row };
        } else if (url.pathname.includes('/import/v2/preview/')) {
            const current = Number(url.searchParams.get('page') || 1); const size = Number(url.searchParams.get('page_size') || 200);
            expect(size).toBeLessThanOrEqual(200); pages.push(current);
            const signal = url.searchParams.get('signal'); const filtered = preview.filter(row => !signal || row.preview_state.signals.includes(signal));
            result = { preview: filtered.slice((current - 1) * size, current * size), total: filtered.length, page: current, page_size: size,
                metadata: { counts: { selected_total: selectedIds.length, signals: Object.fromEntries(['parser', 'platform_duplicate', 'transfer', 'history', 'learning', 'llm'].map(family => [family, preview.filter(row => row.preview_state.signals.includes(family)).length])) } } };
        } else if (url.pathname.endsWith('/import/v2/confirm-plan')) {
            const body = route.request().postDataJSON() as {
                preview_updates: Array<{ id: number; expected_row_version: number; selected: boolean }>;
            };
            expect(body).toMatchObject({ session_id: 't05', preserve_unpatched_selection: true });
            expect(body).not.toHaveProperty('selected_ids');
            const selection = new Set(selectedIds);
            for (const update of body.preview_updates) {
                const row = preview.find(item => item.id === update.id);
                expect(row).toBeDefined();
                expect(update.expected_row_version).toBe(row?.row_version);
                if (update.selected) selection.add(update.id);
                else selection.delete(update.id);
            }
            plannedSelections.push([...selection]);
            result = { plan_token: 'b'.repeat(64), session_version: 9, selected_count: selection.size, history_operations: [] };
        } else if (url.pathname.includes('/import/v2/session/')) result = { session_id: 't05', session_version: 9 };
        else if (url.pathname.includes('/import') && url.pathname.endsWith('/confirm')) {
            confirms.push(route.request().postDataJSON());
            result = { imported_count: plannedSelections.at(-1)?.length, skipped_count: 0, errors: [] };
        } else if (url.pathname.includes('/accounts')) result = [{ id: '21', name: '钱包', type: 1, category: 1, visible: true, currency: 'CNY', balanceCents: 0, icon: 'cash', color: '808080' }];
        else if (url.pathname.includes('/categories')) result = { 3: [11, 12].map(id => ({ id: String(id), name: id === 11 ? '餐饮' : '购物', parentId: '0', type: 3, visible: true, icon: 'food', color: '808080', subCategories: [] })) };
        else if (url.pathname.includes('/user/profile')) result = { uid: '1', username: 'fixture', language: 'zh_Hans', defaultCurrency: 'CNY' };
        // No route is ever continued to the real backend, including unknown API requests.
        await route.fulfill({ json: { success: true, data: result, result } });
    });
    return { writes, confirms, pages, plannedSelections };
}

for (const width of [360, 430]) {
    test(`mobile ${width}: edit conflict, preserved draft, cleared signal and explicit confirm scope`, async ({ page }, testInfo) => {
        await page.setViewportSize({ width, height: 850 }); await page.emulateMedia({ colorScheme: width === 430 ? 'dark' : 'light' });
        const state = await fixture(page, []);
        await page.goto('/mobile.html#!/transaction/import/preview?sessionId=t05');
        const root = page.getByTestId('mobile.import.preview.page');
        await expect(root.locator('input[type=checkbox]')).toHaveCount(200);
        await expect(root.locator('.signal-chip').filter({ hasText: 'LLM 推荐' })).toHaveCount(1);
        await root.locator('.row-action-link').first().click();
        const sheet = page.locator('.import-preview-detail-sheet.modal-in');
        await sheet.getByText('编辑', { exact: true }).click();
        const category = sheet.getByTestId('mobile.import.preview.editor.category').locator('select');
        await expect(category).toBeEnabled(); await category.selectOption('12');
        await sheet.getByText('保存', { exact: true }).click();
        await expect(sheet).toContainText('请核对保留的草稿'); await expect(category).toHaveValue('12');
        expect(state.writes).toHaveLength(1);
        await sheet.getByText('保存', { exact: true }).click();
        await expect.poll(() => state.writes.length).toBe(2);
        await expect(sheet.getByText('待审核候选', { exact: true })).toHaveCount(0);
        await sheet.getByText('关闭', { exact: true }).click();
        await expect(page.locator('.import-preview-detail-sheet')).toBeHidden();
        await expect(root.locator('.signal-chip').filter({ hasText: 'LLM 推荐' })).toHaveCount(0);
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
        await page.screenshot({ path: testInfo.outputPath(`mobile-${width}.png`) });
        // Explicitly select the saved row so confirmation must carry its refreshed version.
        await root.locator('label.item-checkbox').first().click();
        await expect(root.locator('input[type=checkbox]:checked')).toHaveCount(1);
        await root.getByTestId('mobile.import.preview.action.confirm').click();
        await page.locator('.dialog-button').last().click();
        await expect.poll(() => state.confirms.length).toBe(1);
        expect(state.plannedSelections).toEqual([[1]]);
        expect(state.confirms[0]).toEqual({ session_id: 't05', confirm_plan_token: 'b'.repeat(64), expected_session_version: 9, preserve_unpatched_selection: true, preview_updates: [{ id: 1, expected_row_version: 4, selected: true }] });
    });
}

test('mobile pagination does not lose a previous page selection', async ({ page }) => {
    const state = await fixture(page); await page.setViewportSize({ width: 390, height: 850 });
    await page.goto('/mobile.html#!/transaction/import/preview?sessionId=t05');
    const root = page.getByTestId('mobile.import.preview.page');
    await expect(root.locator('input[type=checkbox]')).toHaveCount(200);
    await root.getByText('下一步', { exact: true }).click();
    await expect(root.locator('input[type=checkbox]')).toHaveCount(1);
    await expect(root).toContainText('账单 201');
    await root.locator('label.item-checkbox').click();
    await root.getByText('上一步', { exact: true }).click();
    await expect(root.locator('input[type=checkbox]:checked')).toHaveCount(1);
    expect(state.pages).toEqual([1, 2, 1]);
    await root.getByTestId('mobile.import.preview.action.confirm').click();
    await page.locator('.dialog-button').last().click();
    await expect.poll(() => state.confirms.length).toBe(1);
    expect(state.plannedSelections).toEqual([[1]]);
    expect(state.confirms[0]).toEqual({
        session_id: 't05', confirm_plan_token: 'b'.repeat(64), expected_session_version: 9,
        preserve_unpatched_selection: true, preview_updates: [{ id: 201, expected_row_version: 2, selected: false }]
    });
});

test('mobile confirmation keeps the server selection on an unvisited page', async ({ page }) => {
    const state = await fixture(page, [201]);
    await page.goto('/mobile.html#!/transaction/import/preview?sessionId=t05');
    const root = page.getByTestId('mobile.import.preview.page');
    await expect(root.locator('input[type=checkbox]')).toHaveCount(200);
    await expect(root.locator('input[type=checkbox]:checked')).toHaveCount(0);
    await root.getByTestId('mobile.import.preview.action.confirm').click();
    await page.locator('.dialog-button').last().click();
    await expect.poll(() => state.confirms.length).toBe(1);
    expect(state.pages).toEqual([1]);
    expect(state.plannedSelections).toEqual([[201]]);
    expect(state.confirms[0]).toEqual({
        session_id: 't05', confirm_plan_token: 'b'.repeat(64), expected_session_version: 9,
        preserve_unpatched_selection: true, preview_updates: []
    });
});

test('saving unchanged fields closes the editor without locking preview actions', async ({ page }) => {
    const state = await fixture(page);
    await page.goto('/mobile.html#!/transaction/import/preview?sessionId=t05');
    const root = page.getByTestId('mobile.import.preview.page');
    await root.locator('.row-action-link').first().click();
    const sheet = page.locator('.import-preview-detail-sheet.modal-in');
    await sheet.getByText('编辑', { exact: true }).click();
    const save = sheet.getByText('保存', { exact: true });
    await expect(save).not.toHaveClass(/disabled/); await save.click();
    await expect(sheet.getByText('编辑', { exact: true })).not.toHaveClass(/disabled/);
    await sheet.getByText('关闭', { exact: true }).click();
    await expect(root.getByTestId('mobile.import.preview.action.confirm')).not.toHaveClass(/disabled/);
    expect(state.writes).toEqual([]);
});
