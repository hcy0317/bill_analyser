import { test, expect } from '@playwright/test';

for (const foreign of [false, true]) {
    test(`existing fee and ${foreign ? 'FX' : 'same-currency'} settlement`, async ({ page }, testInfo) => {
        await page.setViewportSize({ width: foreign ? 900 : 1440, height: 1000 });
        await page.emulateMedia({ colorScheme: foreign ? 'dark' : 'light' });
        await page.addInitScript(() => {
            localStorage.setItem('ebk_user_token', 'settlement-browser-fixture-only');
            localStorage.setItem('ebk_last_login_time', String(Date.now()));
            localStorage.setItem('ebk_user_info', JSON.stringify({ uid: '1', username: 'settlement-fixture', language: 'zh_Hans', defaultCurrency: 'CNY' }));
        });
        const time = Math.floor(Date.now() / 1000), target = foreign ? 1386 : 9900;
        const accounts = [1, 2].map(id => ({ id: String(id), name: `转账账户${id}`, type: 1, category: 1, currency: id === 2 && foreign ? 'USD' : 'CNY', balanceCents: 0, visible: true, hidden: false, icon: 'cash', color: '808080', displayOrder: id }));
        const bill = { id: '1', timeSequenceId: String(time * 1000), type: 3, categoryId: '1', time, utcOffset: 480, sourceAccountId: '1', destinationAccountId: '', sourceAmountCents: 10000, destinationAmountCents: 0, hideAmount: false, tagIds: [], tags: [], pictures: [], comment: '费用凭证浏览器测试', editable: true, sourceAccount: accounts[0] };
        const options = [
            { billId: 1, accountId: 1, role: 'outgoing', amountMinorUnits: -10000, currency: 'CNY', transactionType: 3 },
            { billId: 2, accountId: 2, role: 'incoming', amountMinorUnits: target, currency: foreign ? 'USD' : 'CNY', transactionType: 2 },
            { billId: 3, accountId: 1, role: 'outgoing', amountMinorUnits: -50, currency: 'CNY', transactionType: 3 }
        ].map(member => ({ ...member, billVersion: 1, accountVersion: 1, available: true, capacityMinorUnits: Math.abs(member.amountMinorUnits), remainingMinorUnits: Math.abs(member.amountMinorUnits), reservedMinorUnits: 0, date: '2026-10-04', description: '实际收付记录' }));
        const groups: Record<string, unknown>[] = [], writes: Record<string, unknown>[] = [];
        let deletes = 0;
        await page.route('**/api/**', async route => {
            const url = new URL(route.request().url()); let result: unknown = [];
            if (url.pathname.endsWith('/transfer-allocations') && route.request().method() === 'GET') result = { billId: 1, options, groups };
            else if (url.pathname.endsWith('/matching/transfer-allocations')) {
                const payload = route.request().postDataJSON(); writes.push(payload);
                expect(payload.members.map((member: { amountMinorUnits: number }) => member.amountMinorUnits)).toEqual([10000, target]);
                expect(payload.settlement.evidence.includedFeeMinorUnits).toBe(100);
                expect(payload.settlement.externalFees[0].amountMinorUnits).toBe(50);
                expect(payload.settlement.evidence.fx?.rate).toBe(foreign ? '0.14' : undefined);
                groups.push({ groupId: 9, groupVersion: 1, schemaVersion: 4, kind: 'settlement', status: 'accepted', stale: false, members: options.map(member => ({ ...member, fee: member.billId === 3 })), settlement: { sourceCurrency: 'CNY', targetCurrency: foreign ? 'USD' : 'CNY', sourceAmountMinorUnits: 10000, targetAmountMinorUnits: target, includedFeeMinorUnits: 100, feeSource: 'bank statement', fx: payload.settlement.evidence.fx, totalPaidByCurrency: { CNY: 10050 } } });
                result = { group: groups[0], replayed: false };
            } else if (url.pathname.endsWith('/matching/transfer-allocations/9')) {
                deletes++;
                expect(route.request().postDataJSON()).toEqual({ expectedGroupVersion: 1 }); groups[0]!['status'] = 'rejected'; groups[0]!['groupVersion'] = 2; result = { group: groups[0], replayed: false };
            } else if (url.pathname.includes('/matching/') && url.pathname.endsWith('/candidates')) result = { billId: 1, candidates: [], linkedPair: null };
            else if (url.pathname.includes('/matching/') && url.pathname.endsWith('/feedback')) result = { events: [] };
            else if (url.pathname.endsWith('/recurring-candidates')) result = { candidates: [] };
            else if (url.pathname.endsWith('/bills/get')) result = bill;
            else if (url.pathname === '/api/bills/' || url.pathname === '/api/bills' || url.pathname.endsWith('/bills/by-month')) result = { items: [bill], totalCount: 1, hasMore: false };
            else if (url.pathname.includes('/accounts')) result = accounts;
            else if (url.pathname.includes('/user/profile')) result = { uid: '1', username: 'settlement-fixture', language: 'zh_Hans', defaultCurrency: 'CNY' };
            else if (url.pathname.includes('exchange')) result = { baseCurrency: 'CNY', exchangeRates: [] };
            await route.fulfill({ json: { success: true, data: result, result } });
        });
        const errors: string[] = []; page.on('pageerror', error => errors.push(error.message));
        await page.goto('/desktop.html#/transaction/list'); await page.getByText('费用凭证浏览器测试', { exact: true }).first().click();
        const open = page.getByRole('button', { name: /拆分.*合并转账/ }); await open.click();
        const editor = page.locator('section').filter({ has: open });
        await editor.getByLabel('费用与跨币种凭证').check();
        for (const id of [1, 2, 3]) await editor.getByRole('checkbox', { name: new RegExp(`^#${id} `) }).check();
        const feeRow = editor.locator('.allocation-option').filter({ has: page.getByRole('checkbox', { name: /^#3 / }) });
        await feeRow.getByLabel('另付费用流水').check();
        await editor.getByLabel('原转出金额中已含费用').fill('1.00'); await editor.getByLabel('原转出金额中已含费用').press('Tab');
        await editor.getByLabel('费用账单或凭证说明').fill('bank statement');
        if (foreign) {
            await editor.getByLabel(/^历史汇率/).fill('0.14'); await editor.getByLabel('汇率凭证来源').fill('bank FX statement'); await editor.getByLabel('汇率凭证日期').fill('2026-10-04');
        }
        await editor.getByRole('button', { name: '确认转账分配', exact: true }).click(); await expect.poll(() => writes.length).toBe(1);
        await expect(editor.getByText('已含费用不再次扣除，不同币种分别展示')).toBeVisible(); expect(await editor.locator('.v-alert').count()).toBe(0);
        await editor.screenshot({ path: testInfo.outputPath(`settlement-${foreign ? 'fx' : 'fee'}.png`) });
        await editor.getByRole('button', { name: '清除配对', exact: true }).click(); await expect(page.getByText('仅解除此关联，保留原始收付与费用流水。确认继续？')).toBeVisible();
        await page.getByRole('button', { name: '取消', exact: true }).last().click();
        await expect(page.getByText('仅解除此关联，保留原始收付与费用流水。确认继续？')).not.toBeVisible();
        await expect(editor.getByRole('button', { name: '清除配对', exact: true })).toBeVisible();
        expect(deletes).toBe(0);
        await editor.getByRole('button', { name: '清除配对', exact: true }).click();
        await page.getByRole('button', { name: '确定', exact: true }).click(); await expect(editor.getByRole('button', { name: '清除配对', exact: true })).toHaveCount(0);
        expect(deletes).toBe(1);
        await expect(editor.getByText(/已有流水转出合计/)).toBeVisible(); expect(errors).toEqual([]);
    });
}
