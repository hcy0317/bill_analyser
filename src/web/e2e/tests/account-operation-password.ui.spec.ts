import { expect, test, type Page } from '@playwright/test';

// This suite owns only a disposable browser session and loopback app. All API traffic is synthetic.
const account = { id: '31', name: 'Source wallet', parentId: '0', category: 1, type: 1, icon: 'wallet', color: '227766', currency: 'CNY', balanceCents: 15000, comment: '', visible: true, displayOrder: 1 };
const target = { ...account, id: '32', name: 'Target wallet', displayOrder: 2 };
const user = { uid: '1', username: 'fixture', language: 'en', defaultCurrency: 'CNY' };
const testToken = 'account-operation-synthetic-token';

async function openOperation(page: Page, mobile: boolean, action: 'clear' | 'move', expireSession = false): Promise<{ writes: number[]; password: ReturnType<Page['getByPlaceholder']> }> {
    await page.setViewportSize({ width: mobile ? 390 : 1440, height: 980 });
    await page.addInitScript(({ user, token }) => {
        if (sessionStorage.getItem('account-operation-fixture-initialized')) return;
        sessionStorage.setItem('account-operation-fixture-initialized', 'yes');
        localStorage.setItem('ebk_user_token', token);
        localStorage.setItem('ebk_last_login_time', String(Date.now()));
        localStorage.setItem('ebk_user_info', JSON.stringify(user));
    }, { user, token: testToken });
    const writes: number[] = [];
    await page.route('**/api/**', async route => {
        const request = route.request();
        const path = new URL(request.url()).pathname;
        if (path === `/api/accounts/31/transactions/${action}` && request.method() === 'POST') {
            const body = request.postDataJSON();
            if (action === 'move') expect(body.toAccountId).toBe(target.id);
            if (expireSession) {
                writes.push(401);
                await route.fulfill({ status: 401, json: { success: false, error: 'Authentication required' } });
            } else if (body.password === 'correct-fixture-password') {
                writes.push(200);
                await route.fulfill({ status: 200, json: { success: true, result: true } });
            } else {
                writes.push(403);
                await route.fulfill({ status: 403, json: { success: false, code: 'OPERATION_PASSWORD_INVALID', error: 'Invalid password' } });
            }
            return;
        }
        let result: unknown = [];
        if (path === '/api/accounts' || path === '/api/accounts/') result = [account, target];
        else if (path.includes('/user/profile')) result = user;
        else if (path.includes('exchange')) result = { baseCurrency: 'CNY', exchangeRates: [] };
        await route.fulfill({ json: { success: true, result, data: result } });
    });
    await page.goto(mobile ? '/mobile.html#!/account/list' : '/desktop.html#/account/list');
    const screen = page.getByTestId(mobile ? 'mobile.accounts.page' : 'desktop.accounts.page');
    await expect(screen.getByText(account.name, { exact: true })).toBeVisible();
    if (mobile) {
        // Open the actual swipeout action without depending on a pixel-sensitive swipe gesture.
        await screen.locator('li.swipeout').filter({ hasText: account.name }).getByText('More', { exact: true }).dispatchEvent('click');
    } else {
        const card = screen.locator('.account-card').filter({ hasText: account.name });
        await card.locator('.account-toolbar').hover();
        await card.getByRole('button', { name: 'More', exact: true }).hover();
    }
    await page.getByText(action === 'clear' ? 'Clear All Transactions' : 'Move All Transactions', { exact: true }).filter({ visible: true }).click();
    if (action === 'move') {
        if (mobile) await page.getByRole('link', { name: /Target Account Unspecified/ }).click();
        else await page.getByRole('dialog').filter({ hasText: 'Are you sure you want to move all transactions?' }).getByRole('combobox').first().click();
        if (mobile) {
            await page.getByRole('link', { name: /Cash.*300/ }).dispatchEvent('click', { timeout: 8000 });
            await page.locator('.secondary-list-container').getByRole('link', { name: /Target wallet/ }).dispatchEvent('click', { timeout: 8000 });
        } else {
            const picker = page.locator('.two-column-select-menu').filter({ visible: true });
            await picker.locator('.primary-list-container').getByText('Cash', { exact: true }).click({ timeout: 8000 });
            await picker.locator('.secondary-list-container').getByText(target.name, { exact: true }).click({ timeout: 8000 });
        }
        await page.getByPlaceholder('Please re-enter the target account name to confirm').filter({ visible: true }).fill(target.name);
    }
    const password = page.getByPlaceholder(action === 'clear' ? 'Current Password' : 'Enter password to confirm this operation').filter({ visible: true });
    await expect(password).toBeVisible();
    return { writes, password };
}

for (const mobile of [false, true]) {
    for (const action of ['clear', 'move'] as const) test(`${mobile ? 'mobile' : 'desktop'} ${action} keeps the session and allows retry after an operation password rejection`, async ({ page }) => {
        const { writes, password } = await openOperation(page, mobile, action);
        const confirm = page.getByText('Confirm', { exact: true }).filter({ visible: true });
        await password.fill('wrong-fixture-password');
        await confirm.click();
        await expect(page.getByText('Incorrect operation password', { exact: true })).toBeVisible();
        await expect(password).toBeVisible();
        expect(await page.evaluate(() => localStorage.getItem('ebk_user_token'))).toBe(testToken);
        expect(writes).toEqual([403]);
        await password.fill('correct-fixture-password');
        await confirm.click();
        await expect(password).toBeHidden();
        expect(writes).toEqual([403, 200]);
        expect(await page.evaluate(() => localStorage.getItem('ebk_user_token'))).toBe(testToken);
    });
}

test('true session 401 still clears the authenticated browser session', async ({ page }) => {
    const { writes, password } = await openOperation(page, false, 'clear', true);
    await password.fill('any-fixture-password');
    await page.getByText('Confirm', { exact: true }).filter({ visible: true }).click();
    await expect.poll(() => page.evaluate(() => localStorage.getItem('ebk_user_token'))).toBeNull();
    expect(writes).toEqual([401]);
});
