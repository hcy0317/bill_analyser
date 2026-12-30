import { test, expect } from '@playwright/test';
import { closureVisualVariants, prepareClosureVisual, checkClosureKeyboard } from '../helpers/closure-visual-matrix';

for (const variant of closureVisualVariants) {
    const { mobile } = variant;
    test(`${variant.name} template drafts and explicit plan activation`, async ({ page }, testInfo) => {
        await prepareClosureVisual(page, variant);
        await page.addInitScript(() => {
            localStorage.setItem('ebk_user_token', 'template-plan-synthetic-only');
            localStorage.setItem('ebk_last_login_time', String(Date.now()));
            localStorage.setItem('ebk_user_info', JSON.stringify({ uid: '1', username: 'fixture', language: 'zh_Hans', defaultCurrency: 'CNY' }));
        });
        const account = { id: '1', name: '现金', type: 1, category: 1, currency: 'CNY', balanceCents: 100000, visible: true, hidden: false, icon: '1', color: 'c67e48', displayOrder: 1 };
        const leaf = { id: '4', name: '咖啡', parentId: '3', type: 3, visible: true, hidden: false, icon: '1', color: 'c67e48', subCategories: [] };
        const categories = { 3: [{ ...leaf, id: '3', name: '餐饮', parentId: '0', subCategories: [leaf] }] };
        const normal = { id: '1', templateType: 1, name: '咖啡模板', type: 3, categoryId: '4', sourceAccountId: '1', destinationAccountId: '0', sourceAmountCents: 12345, destinationAmountCents: 0, hideAmount: false, tagIds: [], comment: '复制草稿测试', displayOrder: 1, hidden: false, enabled: true, utcOffset: 480 };
        const plan = { ...normal, id: '2', templateType: 2, name: '租金计划', scheduledFrequencyType: 2, scheduledFrequency: '5', scheduledStartDate: '2026-10-05', scheduledNextDate: '2026-11-05' };
        const writes: { path: string; method: string; body: Record<string, unknown> }[] = [];
        await page.route('**/api/**', async route => {
            const request = route.request(), url = new URL(request.url());
            let result: unknown = [];
            if (request.method() !== 'GET') writes.push({ path: url.pathname, method: request.method(), body: request.postDataJSON() });
            if (url.pathname === '/api/templates/2' && request.method() === 'PUT') {
                const payload = request.postDataJSON();
                expect(Object.keys(payload).sort()).toEqual(['enabled', 'templateType']);
                plan.enabled = payload.enabled; result = plan;
            } else if (url.pathname === '/api/templates' && request.method() === 'POST') {
                result = { ...normal, ...request.postDataJSON(), id: '3' };
            } else if (url.pathname === '/api/templates') {
                result = url.searchParams.get('templateType') === '2' ? [plan] : [normal];
            } else if (url.pathname === '/api/templates/1') result = normal;
            else if (url.pathname.includes('/accounts')) result = [account];
            else if (url.pathname.includes('/categories')) result = categories;
            else if (url.pathname.includes('/user/profile')) result = { uid: '1', username: 'fixture', language: 'zh_Hans', defaultCurrency: 'CNY' };
            else if (url.pathname.includes('exchange')) result = { baseCurrency: 'CNY', exchangeRates: [] };
            await route.fulfill({ json: { success: true, data: result, result } });
        });
        const errors: string[] = [];
        page.on('pageerror', error => { errors.push(error.message); console.error(error.message); });
        const path = (route: string) => `${mobile ? '/mobile.html#!' : '/desktop.html#'}${route}`;
        await page.goto(path('/schedule/list'));
        const schedules = page.getByTestId(`${mobile ? 'mobile' : 'desktop'}.schedules.page`);
        await expect(schedules.getByText('租金计划')).toBeVisible();
        if (!mobile) {
            const panel = await schedules.getByTestId('schedule-occurrences').boundingBox();
            expect(panel!.height).toBeLessThan(350);
        }
        await checkClosureKeyboard(page);
        await schedules.getByText('暂停计划', { exact: true }).click();
        await expect(schedules.getByText('恢复计划', { exact: true })).toBeVisible();
        await expect(schedules.getByText(/2026-11-05/)).toBeVisible();
        expect(plan.hidden).toBe(false);
        await schedules.screenshot({ path: testInfo.outputPath('paused-plan.png') });
        await schedules.getByText('恢复计划', { exact: true }).click();
        await expect(schedules.getByText('暂停计划', { exact: true })).toBeVisible();

        await page.goto(path('/template/list'));
        if (mobile) await page.reload(); // Independent top-level fixture; Framework7 owns in-app hash navigation.
        const templates = page.getByTestId(`${mobile ? 'mobile' : 'desktop'}.templates.page`);
        await expect(templates.getByText('咖啡模板')).toBeVisible();
        await templates.screenshot({ path: testInfo.outputPath('template-actions.png') });
        await templates.getByText('使用模板', { exact: true }).click();
        if (mobile) {
            await expect(page.getByTestId('mobile.transactions.edit.page')).toBeVisible();
            await expect(page).toHaveURL(/templateId=1/);
            await page.goto(path('/template/list'));
            await page.reload();
        } else {
            await expect(page.getByRole('dialog')).toBeVisible();
            await page.getByRole('dialog').getByRole('button', { name: '取消', exact: true }).click();
        }
        expect(writes).toHaveLength(2);
        await templates.getByText('复制', { exact: true }).click();
        if (mobile) await page.getByTestId('mobile.transactions.edit.action.save').click();
        else await page.getByRole('dialog').getByRole('button', { name: /^(添加|保存)$/ }).click();
        await expect.poll(() => writes.filter(write => write.method === 'POST' && write.path === '/api/templates').length).toBe(1);
        const copy = writes.find(write => write.method === 'POST')!.body;
        expect(copy['sourceAmountCents']).toBe(12345);
        expect(copy['name']).toBe('咖啡模板');
        expect(copy).not.toHaveProperty('id');
        expect(writes.map(write => `${write.method} ${write.path}`)).toEqual(['PUT /api/templates/2', 'PUT /api/templates/2', 'POST /api/templates']);
        expect(writes.some(write => write.path.includes('/bills'))).toBe(false);
        expect(normal.id).toBe('1');
        expect(errors).toEqual([]);
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    });
}
