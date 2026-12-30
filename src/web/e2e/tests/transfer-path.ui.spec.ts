import { test, expect } from '@playwright/test';

for (const width of [1440, 900]) {
    test(`manual cross-batch path ${width}`, async ({ page }, testInfo) => {
        await page.setViewportSize({ width, height: 1000 });
        await page.emulateMedia({ colorScheme: width === 900 ? 'dark' : 'light' });
        await page.addInitScript(() => {
            localStorage.setItem('ebk_user_token', 'path-browser-fixture-only');
            localStorage.setItem('ebk_last_login_time', String(Date.now()));
            localStorage.setItem('ebk_user_info', JSON.stringify({ uid: '1', username: 'path-fixture', language: 'zh_Hans', defaultCurrency: 'CNY' }));
        });
        const time = Math.floor(Date.now() / 1000);
        const foreign = width === 900;
        const accounts = [1, 2, 3].map(id => ({ id: String(id), name: `路径账户${id}`, type: 1, category: 1, currency: 'CNY', balanceCents: 0, visible: true, hidden: false, icon: 'cash', color: '808080', displayOrder: id }));
        const bill = { id: '1', timeSequenceId: String(time * 1000), type: 4, categoryId: '1', time, utcOffset: 480, sourceAccountId: '1', destinationAccountId: '2', sourceAmountCents: 10000, destinationAmountCents: 10000, hideAmount: false, tagIds: [], tags: [], pictures: [], comment: '路径浏览器测试流水', editable: true, sourceAccount: accounts[0], destinationAccount: accounts[1] };
        const baseOption = (id: number) => ({ kind: 'bill', id, expectedEvidence: { version: 1, members: [
            { billId: id, billVersion: 1, accountId: id, accountVersion: 1, role: 'outgoing', amountMinorUnits: id === 1 ? -10000 : -7000, currency: 'CNY', occurredAt: (time + id) * 1000000 },
            { billId: id, billVersion: 1, accountId: id + 1, accountVersion: 1, role: 'incoming', amountMinorUnits: id === 1 ? 10000 : 7000, currency: 'CNY', occurredAt: (time + id) * 1000000 }
        ] } });
        const proof = { includedFeeMinorUnits: 100, feeSource: '费用原始凭证', fx: { rate: '0.14', source: '历史换汇凭证', effectiveDate: '2026-10-04' } };
        const option = (id: number) => {
            const value = baseOption(id);
            if (!foreign) return value;
            if (id === 1) return { kind: 'group', id, expectedEvidence: { version: 1, settlement: proof, members: [
                value.expectedEvidence.members[0], { ...value.expectedEvidence.members[1], currency: 'USD', amountMinorUnits: 1386 },
                { ...value.expectedEvidence.members[0], billId: 99, amountMinorUnits: -50, fee: true }
            ] } };
            return { ...value, expectedEvidence: { version: 1, members: value.expectedEvidence.members.map(m => ({ ...m, currency: 'USD', amountMinorUnits: m.role === 'outgoing' ? -1000 : 1000 })) } };
        };
        const paths: Record<string, unknown>[] = [], writes: Record<string, unknown>[] = [];
        let deletes = 0;
        await page.route('**/api/**', async route => {
            const url = new URL(route.request().url());
            let result: unknown = [];
            if (/\/matching\/bills\/\d+\/transfer-paths$/.test(url.pathname)) {
                const id = Number(url.pathname.split('/').at(-2));
                result = { billId: id, options: [option(id)], paths, neighbors: [{ billId: 2, date: '下一批次', description: '中间账户转出' }] };
            } else if (url.pathname.endsWith('/matching/transfer-paths/9')) {
                expect(route.request().method()).toBe('DELETE');
                deletes++;
                expect(route.request().postDataJSON()).toEqual({ expectedGroupVersion: 1 });
                paths[0]!['status'] = 'rejected'; paths[0]!['groupVersion'] = 2;
                result = { group: paths[0], replayed: false };
            } else if (url.pathname.endsWith('/matching/transfer-paths')) {
                const payload = route.request().postDataJSON(); writes.push(payload);
                const hops = [1, 2].map(id => {
                    const members = option(id).expectedEvidence.members.map(member => ({ ...member!, amountMinorUnits: Math.abs(member!.amountMinorUnits!) }));
                    return { legs: members.filter(m => m.billId !== 99), fees: members.filter(m => m.billId === 99), ...(foreign && id === 1 ? { settlement: proof } : {}) };
                });
                paths.push({ groupId: 9, groupVersion: 1, schemaVersion: 3, kind: 'path', status: 'accepted', stale: false, currency: foreign ? null : 'CNY', members: [], projection: { hops, accounts: [{ accountId: 2, currency: foreign ? 'USD' : 'CNY', unlinkedMinorUnits: foreign ? 386 : 3000 }, { accountId: 3, currency: foreign ? 'USD' : 'CNY', unlinkedMinorUnits: foreign ? 1000 : 7000 }] } });
                result = { group: paths[0], replayed: false };
            } else if (url.pathname.includes('/matching/') && url.pathname.endsWith('/candidates')) result = { billId: 1, candidates: [], linkedPair: null };
            else if (url.pathname.includes('/matching/') && url.pathname.endsWith('/feedback')) result = { events: [] };
            else if (url.pathname.endsWith('/recurring-candidates')) result = { candidates: [] };
            else if (url.pathname.endsWith('/bills/get')) result = bill;
            else if (url.pathname === '/api/bills/' || url.pathname === '/api/bills' || url.pathname.endsWith('/bills/by-month')) result = { items: [bill], totalCount: 1, hasMore: false };
            else if (url.pathname.includes('/accounts')) result = accounts;
            else if (url.pathname.includes('/user/profile')) result = { uid: '1', username: 'path-fixture', language: 'zh_Hans', defaultCurrency: 'CNY' };
            else if (url.pathname.includes('exchange')) result = { baseCurrency: 'CNY', exchangeRates: [] };
            await route.fulfill({ json: { success: true, data: result, result } });
        });
        const errors: string[] = []; page.on('pageerror', error => errors.push(error.message));
        await page.goto('/desktop.html#/transaction/list');
        await page.getByText('路径浏览器测试流水', { exact: true }).first().click();
        const open = page.getByRole('button', { name: '资金转账路径', exact: true });
        await open.click();
        const editor = page.locator('section').filter({ has: open });
        await editor.getByRole('button', { name: '加入路径', exact: true }).click();
        await editor.getByLabel('交易编号').fill('2');
        await editor.getByRole('button', { name: '搜索', exact: true }).click();
        await editor.getByRole('button', { name: '加入路径', exact: true }).click();
        await editor.getByRole('button', { name: '确认资金路径', exact: true }).click();
        await expect.poll(() => writes.length).toBe(1);
        expect((writes[0]!['hops'] as { id: number }[]).map(hop => hop.id)).toEqual([1, 2]);
        await expect(editor.getByText('未衔接金额仅指本路径剩余资金，不代表账户余额')).toBeVisible();
        if (foreign) {
            expect((writes[0]!['hops'] as { expectedEvidence: unknown }[])[0]!.expectedEvidence).toMatchObject({ settlement: proof });
            await expect(editor.getByText(/历史换汇凭证/)).toBeVisible();
            await expect(editor.getByText(/^路径账户2 · \$ 3\.86$/)).toBeVisible();
            await expect(editor.getByText(/另付费用保留为独立凭证/)).toBeVisible();
        }
        expect(await editor.locator('.v-alert').count()).toBe(0);
        expect(errors).toEqual([]);
        await editor.screenshot({ path: testInfo.outputPath(`path-${width}.png`) });
        await editor.getByRole('button', { name: '解除资金路径', exact: true }).click();
        await expect(page.getByText('仅解除此资金路径，保留原始交易和已有转账分配。确认继续？')).toBeVisible();
        await page.getByRole('button', { name: '取消', exact: true }).last().click();
        await expect(page.getByText('仅解除此资金路径，保留原始交易和已有转账分配。确认继续？')).not.toBeVisible();
        await expect(editor.getByText('#9 · 路径已关联')).toBeVisible();
        expect(deletes).toBe(0);
        await editor.getByRole('button', { name: '解除资金路径', exact: true }).click();
        await page.getByRole('button', { name: '确定', exact: true }).click();
        await expect(editor.getByText('#9 · 路径已解除')).toBeVisible();
        expect(deletes).toBe(1);
    });
}
