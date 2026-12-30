import { test, expect, type Page } from '@playwright/test';
import { closureVisualVariants, prepareClosureVisual, checkClosureKeyboard } from '../helpers/closure-visual-matrix';

const scope = { id: 1, name: '长期投资账户组合', accountIds: [2], currency: 'CNY', startTime: 1735689600, version: 1, closedAt: null };
const accounts = [1, 2].map(id => ({ id: String(id), name: id === 1 ? '银行账户' : '投资账户', type: 1, category: 1, currency: 'CNY', balanceCents: 0, visible: true, hidden: false, icon: 'cash', color: '808080', displayOrder: id }));

async function isolateApi(page: Page, failReport = false) {
    const snapshots: Array<{ asOfTime: number; totalAssetsMinorUnits: number; currency: string; version: number }> = [];
    const writes: unknown[] = [];
    await page.addInitScript(() => {
        localStorage.setItem('ebk_user_token', 'investment-browser-fixture-only');
        localStorage.setItem('ebk_last_login_time', String(Date.now()));
        localStorage.setItem('ebk_user_info', JSON.stringify({ uid: '1', username: 'investment-fixture', nickname: '测试用户', language: 'zh_Hans', defaultCurrency: 'CNY', firstDayOfWeek: 1 }));
    });
    await page.route('**/api/**', async route => {
        const url = new URL(route.request().url());
        let result: unknown = [];
        if (url.pathname.endsWith('/investment-scopes')) result = [scope];
        else if (url.pathname.endsWith('/report')) {
            if (failReport) {
                await route.fulfill({ status: 503, json: { success: false, message: '投资报告暂时无法读取，请保留原始流水并稍后刷新核对。'.repeat(3) } });
                return;
            }
            const startTime = Number(url.searchParams.get('startTime'));
            const endTime = Number(url.searchParams.get('endTime'));
            const opening = snapshots.find(item => item.asOfTime === startTime);
            const closing = snapshots.find(item => item.asOfTime === endTime);
            result = { scope, startTime, endTime, billCount: 2, movementCount: 2, basisToken: 'fixture-inputs', snapshots, fees: [], closureHistory: [], profitBasis: 'period',
                movements: [{ billId: 101, occurredAt: startTime + 1, sourceAccountId: 1, destinationAccountId: 2, sourceCurrency: 'CNY', destinationCurrency: 'CNY', amountMinorUnits: 1000000, destinationAmountMinorUnits: 1000000 }],
                missingEvidence: [!opening ? 'opening_total_assets_missing' : '', !closing ? 'closing_total_assets_missing' : ''].filter(Boolean),
                summary: { currency: 'CNY', cashFlowsComplete: true, issues: [], contributionsMinorUnits: 1000000, withdrawalsMinorUnits: 200000, internalTransfersMinorUnits: 0, investmentIncomeMinorUnits: 0, investmentExpensesMinorUnits: 0, deductedFeesMinorUnits: 0, netCashFlowMinorUnits: -800000, profitMinorUnits: opening && closing ? closing.totalAssetsMinorUnits - opening.totalAssetsMinorUnits - 800000 : null, nativeCurrencyFlows: [] }
            };
        } else if (url.pathname.endsWith('/snapshots')) {
            const draft = route.request().postDataJSON(); writes.push(draft);
            const saved = { ...draft, currency: 'CNY', version: 1 }; snapshots.push(saved); result = saved;
        } else if (url.pathname.includes('/accounts')) result = accounts;
        else if (url.pathname.includes('/user/profile') || url.pathname.includes('/users/profile')) result = { uid: '1', username: 'investment-fixture', language: 'zh_Hans', defaultCurrency: 'CNY' };
        else if (url.pathname.includes('exchange')) result = { baseCurrency: 'CNY', exchangeRates: [] };
        // Every API request is fulfilled locally; no fallback to the running service.
        await route.fulfill({ json: { success: true, result } });
    });
    return { writes };
}

for (const variant of closureVisualVariants) {
    test(variant.name, async ({ page }, testInfo) => {
        await prepareClosureVisual(page, variant);
        const { writes } = await isolateApi(page);
        const errors: string[] = []; page.on('pageerror', error => errors.push(error.message));
        await page.goto(variant.mobile ? '/mobile.html#!/statistics/investment' : '/desktop.html#/statistics/investment');
        const root = page.getByTestId(`${variant.mobile ? 'mobile' : 'desktop'}.investment.page`);
        await expect(root).toBeVisible();
        await expect(root.getByTestId('investment.profit')).toHaveText('未知');
        expect(await root.locator('.v-alert').count()).toBe(0);
        await checkClosureKeyboard(page);
        await expect(root.getByText('资金净流', { exact: true })).toBeVisible();
        if (!variant.mobile) await root.getByText('投资总资产快照', { exact: true }).click();
        await root.getByText('填写期初总资产', { exact: true }).click();
        const editor = variant.mobile ? page.locator('.popup.modal-in') : root;
        await editor.locator('input[inputmode="decimal"]').fill('0');
        await editor.getByText('保存', { exact: true }).click();
        await expect.poll(() => writes.length).toBe(1);
        await root.getByText('填写期末总资产', { exact: true }).click();
        await editor.locator('input[inputmode="decimal"]').fill('8500.00');
        await editor.getByText('保存', { exact: true }).click();
        await expect.poll(() => writes.length).toBe(2);
        if (variant.mobile) await expect(page.locator('.popup').filter({ has: page.locator('input[inputmode="decimal"]') })).toBeHidden();
        expect(writes[1]).toMatchObject({ totalAssetsMinorUnits: 850000, expectedVersion: null });
        await expect(root.getByTestId('investment.profit')).toContainText('500.00');
        // Framework7 moves the active navbar outside the page content element.
        await expect(page.getByText('投资资金', { exact: true }).first()).toBeVisible();
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
        expect(errors).toEqual([]);
        await root.getByTestId('investment.profit').scrollIntoViewIfNeeded();
        await page.screenshot({ path: testInfo.outputPath(`${variant.name}.png`), fullPage: true });
    });
}

for (const mobile of [false, true]) {
    test(`${mobile ? 'mobile' : 'desktop'} investment failure remains discoverable without a colored banner`, async ({ page }, testInfo) => {
        await prepareClosureVisual(page, closureVisualVariants[mobile ? 2 : 1]!);
        await isolateApi(page, true);
        await page.goto(mobile ? '/mobile.html#!/statistics/investment' : '/desktop.html#/statistics/investment');
        const root = page.getByTestId(`${mobile ? 'mobile' : 'desktop'}.investment.page`);
        await expect(root.getByRole('alert')).toBeVisible();
        await expect(root.getByRole('alert')).not.toBeEmpty();
        expect(await root.locator('.v-alert').count()).toBe(0);
        await checkClosureKeyboard(page);
        await page.screenshot({ path: testInfo.outputPath('investment-failure.png'), fullPage: true });
    });
}
