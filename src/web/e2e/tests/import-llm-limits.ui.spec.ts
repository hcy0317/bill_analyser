import { test, expect } from '@playwright/test';

for (const width of [360, 430]) {
    test(`mobile ${width}: limit rejection then explicit smaller batch`, async ({ page }) => {
        await page.setViewportSize({ width, height: 850 });
        await page.emulateMedia({ colorScheme: width === 430 ? 'dark' : 'light' });
        await page.addInitScript(() => {
            localStorage.setItem('ebk_user_token', 'llm-scope-browser-fixture');
            localStorage.setItem('ebk_last_login_time', String(Date.now()));
            localStorage.setItem('ebk_user_info', JSON.stringify({ uid: '1', username: 'fixture', language: 'zh_Hans', defaultCurrency: 'CNY' }));
        });
        const calls: number[][] = [];
        const preview = Array.from({ length: 21 }, (_, index) => ({
            id: index + 1, row_version: 1, preview_selected: true, preview_amount_cents: 100,
            preview_date: '2026-10-03 10:00:00', preview_type: '支出', preview_counterparty: `账单 ${index + 1}`,
            preview_description: '限额测试', matching: {}
        }));
        await page.route('**/api/**', async route => {
            const url = new URL(route.request().url());
            if (url.pathname.endsWith('/llm/preview-recommend')) {
                const payload = route.request().postDataJSON();
                expect(payload.action_scope.kind).toBe('explicit_selected');
                const ids = payload.action_scope.preview_ids as number[];
                calls.push(ids);
                const data = { selected_count: ids.length, eligible_count: ids.length, processed_count: 0, remaining_count: ids.length, limit: 20, suggestions: [] };
                await route.fulfill({ status: ids.length > 20 ? 422 : 200, json: { success: ids.length <= 20, code: ids.length > 20 ? 'LLM_SCOPE_LIMIT_EXCEEDED' : undefined, data } });
                return;
            }
            const result = url.pathname.includes('/import/v2/preview/') ? { preview, total: 21 }
                : url.pathname.includes('/user/profile') ? { uid: '1', username: 'fixture', language: 'zh_Hans', defaultCurrency: 'CNY' } : [];
            await route.fulfill({ json: { success: true, data: result, result } });
        });
        await page.goto('/mobile.html#!/transaction/import/preview?sessionId=scope-fixture');
        const root = page.getByTestId('mobile.import.preview.page');
        await expect(root).toBeVisible();
        const action = root.getByTestId('mobile.import.preview.action.llm');
        await action.click();
        await expect(page.locator('.toast')).toContainText('每次最多选择 20 条');
        expect(calls).toHaveLength(1);
        await expect(root.locator('input[type="checkbox"]:checked')).toHaveCount(21);
        await root.locator('label.item-checkbox').last().click();
        await action.click();
        await expect(page.locator('.toast').last()).toContainText('已选 20 条');
        expect(calls).toHaveLength(2);
        expect(calls[1]).toEqual(Array.from({ length: 20 }, (_, index) => index + 1));
        await expect(root.locator('input[type="checkbox"]:checked')).toHaveCount(20);
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    });
}
