import { test, expect } from '@playwright/test';
import { closureVisualVariants, prepareClosureVisual } from '../helpers/closure-visual-matrix';
const rule = { name: 'wechat-rule', expression: 'OR={微信支付,财付通}', priority: 100 };
const item = { name: '现金', icon: '1', color: '000000', rules: [] };
const catalog = { version: 'standard_daily_v1', baseAccounts: [item, { ...item, name: '银行卡' }], accounts: [item, { ...item, name: '微信', rules: [rule] }], categories: [{ ...item, name: '餐饮食品', type: 3, subCategories: [{ ...item, name: '外卖', rules: [{ ...rule, expression: 'OR={外卖,美团}' }] }] }] };
for (const variant of closureVisualVariants) {
    test(`${variant.name} previews accounts and categories before one registration`, async ({ page }, info) => {
        await prepareClosureVisual(page, variant);
        const writes: Record<string, unknown>[] = [];
        await page.route('**/api/**', async route => {
            const req = route.request(), path = new URL(req.url()).pathname;
            if (path === '/api/auth/register') {
                writes.push(req.postDataJSON());
                await route.fulfill({ json: { success: true, result: { presetCategoriesSaved: true, needVerifyEmail: true } } }); return;
            }
            expect(req.method()).toBe('GET');
            await route.fulfill({ json: { success: true, result: path === '/api/auth/registration-defaults' ? catalog : [] } });
        });
        await page.goto(variant.mobile ? '/mobile.html#!/signup' : '/desktop.html#/signup');
        await page.locator('input[autocomplete=username]').fill('preview-user');
        await page.locator('input[autocomplete=nickname]').fill('预设测试');
        await page.locator('input[autocomplete=email]').fill('preview@example.test');
        await page.locator('input[autocomplete=new-password]').nth(0).fill('Preview-Password-123!');
        await page.locator('input[autocomplete=new-password]').nth(1).fill('Preview-Password-123!');
        await page.getByText('下一步', { exact: true }).click();
        const accounts = page.getByRole('region', { name: '预设账户', exact: true });
        await expect(accounts.getByText('银行卡', { exact: true })).toBeVisible();
        if (variant.mobile) await page.locator('.toggle').click();
        else await page.getByRole('checkbox', { name: '添加预设账户及识别规则' }).check();
        await accounts.locator('summary', { hasText: '微信' }).click();
        await expect(accounts.getByText(rule.expression, { exact: true })).toBeVisible();
        expect(writes).toEqual([]);
        await accounts.locator('summary', { hasText: '微信' }).focus();
        await page.keyboard.press('Enter');
        await expect(accounts.getByText(rule.expression, { exact: true })).not.toBeVisible();
        await page.keyboard.press('Enter');
        await expect(accounts.getByText(rule.expression, { exact: true })).toBeVisible();
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
        await page.screenshot({ path: info.outputPath('accounts.png') });
        await page.getByText('下一步', { exact: true }).click();
        if (variant.mobile) await page.locator('.toggle').click();
        else await page.getByRole('checkbox', { name: '添加预设分类及分类规则' }).check();
        const categories = page.getByRole('region', { name: '预设分类', exact: true });
        await categories.locator('summary', { hasText: '餐饮食品' }).click();
        await expect(categories.getByText('外卖', { exact: true })).toBeVisible();
        await expect(categories.getByText('OR={外卖,美团}', { exact: true })).toBeVisible();
        expect(writes).toEqual([]);
        await page.screenshot({ path: info.outputPath('categories.png') });
        await page.getByText('提交', { exact: true }).click();
        await expect.poll(() => writes.length).toBe(1);
        expect(writes[0]?.['defaultPackage']).toBe('standard_daily_v1');
        expect(writes[0]?.['categories']).toEqual([]);
    });
}
