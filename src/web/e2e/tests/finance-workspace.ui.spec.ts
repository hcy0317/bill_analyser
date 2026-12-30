import { test, expect } from '@playwright/test';

for (const width of [1440, 900]) {
    for (const domain of ['learning', 'learning-rules', 'llm-config', 'llm', 'forecast', 'history']) {
        test(`${domain} ${width} calm layout with preserved controls`, async ({ page }, info) => {
            await page.setViewportSize({ width, height: 1000 });
            await page.emulateMedia({ colorScheme: width === 900 ? 'dark' : 'light' });
            await page.addInitScript(() => {
                localStorage.setItem('ebk_user_token', 'ui-only-fixture');
                localStorage.setItem('ebk_last_login_time', String(Date.now()));
                localStorage.setItem('ebk_user_info', JSON.stringify({ uid: '1', username: 'ui-fixture', language: 'zh_Hans', defaultCurrency: 'CNY' }));
            });
            const writes: string[] = [], errors: string[] = [];
            page.on('pageerror', error => errors.push(error.message));
            await page.route('**/api/**', async route => {
                const path = new URL(route.request().url()).pathname;
                if (route.request().method() !== 'GET') writes.push(path);
                let data: unknown = [];
                if (path.endsWith('/learning/suggestions')) data = { items: [{ id: 1, match_type: 'counterparty', match_value: '日常通勤与交通服务有限公司', match_features_json: '{}', sample_count: 8, status: 'pending', summary: '交通出行 / 公共交通', suggested_type: 'expense' }], total: 1 };
                else if (path.endsWith('/learning/rules')) data = { items: [{ id: 2, match_type: 'counterparty', match_value: '日常通勤与交通服务有限公司', match_features_json: '{}', learned_type: 'expense', enabled: true, applied_count: 12 }], total: 1 };
                else if (path.endsWith('/llm/configs')) data = [{ id: 1, name: '账单分类 · 日常使用', provider: 'openai_compatible', model: 'configured-model', base_url: 'https://example.test/v1', is_active: true, advanced_settings: {}, credential_config: {} }];
                else if (path.endsWith('/llm/config')) data = { enabled: false };
                else if (path.endsWith('/llm/candidates')) data = { candidates: [] };
                else if (path.includes('/user/profile')) data = { uid: '1', username: 'ui-fixture', language: 'zh_Hans', defaultCurrency: 'CNY' };
                else if (path.includes('categories')) data = { 3: [{ id: '1', name: '生活', type: 3, color: 'C67E48', subCategories: [{ id: '2', name: '餐饮', parentId: '1', type: 3, color: 'C67E48' }] }] };
                else if (path.endsWith('/budgets/history')) data = { items: [8, 9].map(month => ({ id: month, budget_id: 1, name: '生活预算', category: '生活', sub_category: '餐饮', category_id: '2', currency: 'CNY', period_type: 'monthly', period_start: `2026-0${month}-01`, period_end: `2026-0${month}-28`, budget_amount_cents: 100000, spent_amount_cents: month * 10000 })), summary: { count: 2 } };
                else if (path.endsWith('/budgets/forecast')) data = { items: [{ category: '生活', category_info: { id: 1 }, forecast_amount_cents: 82000, current_spent_cents: 65000, average_amount_cents: 70000, budget_amount_cents: 100000 }], summary: {} };
                else if (path.includes('exchange')) data = { baseCurrency: 'CNY', exchangeRates: [] };
                await route.fulfill({ json: { success: true, data, result: data } });
            });
            const budget = ['forecast', 'history'].includes(domain);
            await page.goto(budget ? '/desktop.html#/budget/list' : `/desktop.html#/pairing/list?domain=${domain.startsWith('learning') ? 'learning' : 'llm'}&tab=${domain === 'learning-rules' ? 'rules' : domain === 'llm-config' ? 'config' : 'overview'}`);
            const root = page.getByTestId(budget ? 'desktop.budgets.page' : 'desktop.rules.page');
            await expect(root).toBeVisible();
            if (budget) {
                if (width === 900 && !await root.locator('.v-navigation-drawer--active').isVisible()) await root.getByRole('button', { name: '菜单', exact: true }).click();
                await root.getByRole('button', { name: domain === 'forecast' ? '周期预计' : '往期预算', exact: true }).click();
                const scrim = root.locator('.v-navigation-drawer__scrim');
                if (width === 900 && await scrim.isVisible()) await scrim.click({ position: { x: 400, y: 100 } });
            } else if (domain === 'llm-config') {
                await expect(root.getByText('账单分类 · 日常使用')).toBeVisible();
            } else if (domain.startsWith('learning')) {
                await expect(root.getByText('日常通勤与交通服务有限公司')).toBeVisible();
            }
            await expect(root.locator('.finance-page-header')).toBeVisible();
            await expect(root.locator('.v-progress-linear--indeterminate:visible')).toHaveCount(0);
            await page.evaluate(() => document.fonts.ready);
            if (domain === 'history') {
                await expect(root.locator('.budget-history-chart')).toBeVisible();
                // Preserve the existing 720ms chart animation; capture its settled frame.
                await page.waitForTimeout(800);
            }
            await page.keyboard.press('Tab');
            expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
            expect(writes).toEqual(domain === 'history' ? ['/api/budgets/history/snapshot'] : []);
            expect(errors).toEqual([]);
            await page.screenshot({ path: info.outputPath(`${domain}-${width}.png`), fullPage: true });
            if (domain === 'llm-config') {
                await root.getByRole('button', { name: '添加模型连接', exact: true }).click();
                const dialog = page.getByRole('dialog');
                await expect(dialog).toBeVisible();
                expect(await dialog.locator('.v-alert').count()).toBe(0);
                await dialog.screenshot({ path: info.outputPath('llm-dialog.png') });
                await dialog.getByRole('button', { name: '取消', exact: true }).click();
                expect(writes).toEqual([]);
            }
        });
    }
}
