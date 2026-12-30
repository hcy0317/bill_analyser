import { test, expect } from '@playwright/test';

for (const mobile of [false, true]) {
    test(`${mobile ? 'mobile dark' : 'desktop light'} bounded pending and lazy history`, async ({ page }, testInfo) => {
        await page.setViewportSize({ width: mobile ? 390 : 1440, height: 950 });
        await page.emulateMedia({ colorScheme: mobile ? 'dark' : 'light' });
        await page.addInitScript(() => {
            localStorage.setItem('ebk_user_token', 'action-center-synthetic-only');
            localStorage.setItem('ebk_last_login_time', String(Date.now()));
            localStorage.setItem('ebk_user_info', JSON.stringify({ uid: '1', username: 'fixture', language: 'zh_Hans', defaultCurrency: 'CNY' }));
        });
        const calls: { status: string; offset: number; limit: number }[] = [];
        let failHistory = true;
        const item = (id: number, status: string) => ({ id, status, name: `分页建议${id}`, counterparty: '测试商户', amountCents: 12345, confidenceScore: 0.9 });
        await page.route('**/api/**', async route => {
            const url = new URL(route.request().url());
            let result: unknown = [];
            if (url.pathname.endsWith('/recurring/suggestions')) {
                const status = url.searchParams.get('status')!;
                const offset = Number(url.searchParams.get('offset'));
                const limit = Number(url.searchParams.get('limit'));
                calls.push({ status, offset, limit });
                if (status !== 'pending' && failHistory) {
                    await route.fulfill({ status: 503, json: { success: false, message: 'history unavailable' } });
                    return;
                }
                result = status === 'pending'
                    ? { items: offset === 0 ? [item(1, status)] : [item(2, status)], total: 2 }
                    : { items: status === 'accepted' ? [item(3, status)] : [], total: status === 'accepted' ? 1 : 0 };
            } else if (url.pathname.endsWith('/insights/anomalies')) {
                result = { items: [], totalCount: 0, analyzedBills: 100, analyzedMonths: 6 };
            } else if (url.pathname.includes('/user/profile')) {
                result = { uid: '1', username: 'fixture', language: 'zh_Hans', defaultCurrency: 'CNY' };
            }
            await route.fulfill({ json: { success: true, data: result, result } });
        });
        const errors: string[] = [];
        page.on('pageerror', error => errors.push(error.message));
        await page.goto(mobile ? '/mobile.html#!/action-center' : '/desktop.html#/action-center');
        const root = page.getByTestId(`${mobile ? 'mobile' : 'desktop'}.action-center.page`);
        await expect(root.getByText('分页建议1', { exact: true }).last()).toBeVisible();
        await expect(root.getByText(/123\.45/).first()).toBeVisible();
        expect(calls).toEqual([{ status: 'pending', offset: 0, limit: 50 }]);
        await root.getByText('加载更多', { exact: true }).click();
        await expect(root.getByText('分页建议2', { exact: true })).toBeVisible();
        expect(calls[1]).toEqual({ status: 'pending', offset: 1, limit: 50 });
        await root.getByText(/审核历史/).first().click();
        await expect(root.getByText('重试', { exact: true })).toBeVisible();
        expect(calls.filter(call => call.status !== 'pending')).toHaveLength(2);
        failHistory = false;
        await root.getByText('重试', { exact: true }).click();
        await expect(root.getByText('分页建议3', { exact: true })).toBeVisible();
        expect(calls.every(call => call.limit === 50)).toBe(true);
        await root.screenshot({ path: testInfo.outputPath('history.png') });
        if (!mobile) await expect(page).toHaveURL(/recurring=history/);
        if (mobile) await root.getByRole('link', { name: /^待处理/ }).click();
        else await root.getByRole('tab', { name: /^待处理/ }).click();
        await expect(root.getByText('分页建议2', { exact: true })).toBeVisible();
        expect(errors).toEqual([]);
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    });
}
