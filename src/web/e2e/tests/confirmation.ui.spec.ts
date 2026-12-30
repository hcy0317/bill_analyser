import { test, expect } from '@playwright/test';

for (const domain of ['account', 'category', 'transaction'] as const) {
    test(`${domain}: cancel by mouse or Enter never deletes; OK deletes once`, async ({ page }) => {
        await page.setViewportSize({ width: 1440, height: 1000 });
        await page.addInitScript(() => {
            localStorage.setItem('ebk_user_token', 'confirmation-synthetic-only');
            localStorage.setItem('ebk_last_login_time', String(Date.now()));
            localStorage.setItem('ebk_user_info', JSON.stringify({ uid: '1', username: 'fixture', language: 'zh_Hans', defaultCurrency: 'CNY' }));
        });
        const name = `取消删除测试${domain}`;
        const entity = { id: '1', name, parentId: '0', type: domain === 'category' ? 3 : 1, category: 1, currency: 'CNY', balanceCents: 0, visible: true, icon: 'cash', color: '808080', displayOrder: 0, comment: '', subCategories: [] };
        const time = Math.floor(Date.now() / 1000);
        const bill = { id: '1', timeSequenceId: String(time * 1000), type: 3, categoryId: '1', time, utcOffset: 480, sourceAccountId: '1', destinationAccountId: '', sourceAmountCents: 10000, destinationAmountCents: 0, hideAmount: false, tagIds: [], tags: [], pictures: [], comment: name, editable: true, sourceAccount: entity };
        const resource = { account: 'accounts', category: 'categories', transaction: 'bills' }[domain];
        const expectedDelete = 'DELETE /api/' + resource + '/1';
        const writes: string[] = [];
        await page.route('**/api/**', async route => {
            const request = route.request();
            const path = new URL(request.url()).pathname;
            let result: unknown = [];
            if (request.method() !== 'GET') {
                writes.push(`${request.method()} ${path}`);
                result = true;
            } else if (path.endsWith('/bills/get')) result = bill;
            else if (['/api/bills', '/api/bills/', '/api/bills/by-month'].includes(path)) {
                const items = writes.includes(expectedDelete) ? [] : [bill];
                result = { items, totalCount: items.length, hasMore: false };
            } else if (path.includes('/accounts')) result = domain !== 'category' ? [entity] : [];
            else if (path.includes('/categories')) result = { 3: domain === 'category' ? [entity] : [] };
            else if (path.includes('/profile')) result = { uid: '1', username: 'fixture', language: 'zh_Hans', defaultCurrency: 'CNY' };
            else if (path.includes('exchange')) result = { baseCurrency: 'CNY', exchangeRates: [] };
            await route.fulfill({ json: { success: true, result, data: result } });
        });
        await page.goto(`/desktop.html#/${domain}/list`);
        const row = domain === 'account'
            ? page.locator('.account-card').filter({ hasText: name })
            : domain === 'category' ? page.locator('.transaction-category-table-row').filter({ hasText: name })
            : page.getByRole('row').filter({ has: page.getByRole('cell', { name, exact: true }) });
        await expect(row).toBeVisible();
        const openDelete = async () => {
            if (domain === 'category') {
                await row.focus();
                await row.press('Delete');
            } else if (domain === 'transaction') {
                const deleteButton = page.getByRole('dialog').getByRole('button', { name: '删除', exact: true });
                if (!await deleteButton.isVisible()) await row.click();
                await deleteButton.click();
            } else {
                await row.locator('.account-toolbar').hover();
                await row.getByRole('button', { name: '删除', exact: true }).click();
            }
        };
        const dialog = page.getByRole('dialog').filter({ has: page.getByRole('button', { name: /^(确定|确认)$/ }) });
        await openDelete();
        const cancelButton = dialog.getByRole('button', { name: '取消', exact: true });
        await cancelButton.press('Delete');
        await expect(dialog).toBeVisible();
        expect(writes).toEqual([]);
        // Clicking dialog text clears button focus; send a real key, not a synthetic DOM event.
        await dialog.locator('p').click();
        await expect(cancelButton).not.toBeFocused();
        await page.keyboard.press('Enter');
        await expect(dialog).toBeVisible();
        expect(writes).toEqual([]);
        await page.keyboard.press('Escape');
        await expect(dialog).not.toBeVisible();
        expect(writes).toEqual([]);
        for (const keyboard of [false, true]) {
            await openDelete();
            const cancel = dialog.getByRole('button', { name: '取消', exact: true });
            if (keyboard) { await cancel.focus(); await cancel.press('Enter'); }
            else await cancel.click();
            await expect(dialog).not.toBeVisible();
            if (domain === 'transaction') await expect(page.getByRole('dialog').getByRole('button', { name: '删除', exact: true })).toBeVisible();
            else await expect(row).toBeVisible();
            expect(writes).toEqual([]);
        }
        await openDelete();
        await dialog.getByRole('button', { name: /^(确定|确认)$/ }).click();
        await expect.poll(() => writes.length).toBe(1);
        await expect(row).toHaveCount(0);
        expect(writes).toEqual([expectedDelete]);
    });
}
