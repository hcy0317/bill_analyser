import { test, expect } from '@playwright/test';

for (const width of [1024, 1440]) {
    test(`desktop ${width}: recovery refusal is non-destructive and creation needs precise consent`, async ({ page }, info) => {
        await page.setViewportSize({ width, height: 1000 });
        await page.emulateMedia({ colorScheme: width === 1440 ? 'dark' : 'light' });
        await page.addInitScript(() => {
            localStorage.setItem('ebk_user_token', 't20-synthetic-only');
            localStorage.setItem('ebk_last_login_time', String(Date.now()));
            localStorage.setItem('ebk_user_info', JSON.stringify({ uid: '1', username: 'fixture', language: 'zh_Hans', defaultCurrency: 'CNY' }));
        });
        const sessions = ['recent-fixture', 'older-fixture'].map(session_id => ({
            session_id, session_version: 2, status: 'preview', updated_at: '2026-10-05 08:00:00+00', created_at: '2026-10-05',
            file_count: 1, parsed_count: 20, preview_count: 18, preview_revision: 'fixture', selected_count: 12, protected: false
        }));
        const plan = { sessions, evict_session_ids: ['older-fixture'] };
        const writes: string[] = [];
        let reads = 0;
        await page.route('**/api/**', async route => {
            const request = route.request(), path = new URL(request.url()).pathname;
            let result: unknown = [];
            if (request.method() !== 'GET') {
                writes.push(path);
                expect(path).toBe('/api/bills/import/v2/parse');
                expect(request.postDataBuffer()?.toString()).toContain('older-fixture');
                expect(request.postDataBuffer()?.toString()).toContain('recovery_consent');
                await route.fulfill({ status: 409, json: { success: false, code: 'IMPORT_RECOVERY_SNAPSHOT_CHANGED', error: '恢复位已变化，请重新核对' } });
                return;
            }
            if (path.endsWith('/sessions/recoverable')) result = sessions;
            else if (path.endsWith('/sessions/creation-plan')) { reads++; result = plan; }
            else if (path.includes('/user/profile')) result = { uid: '1', username: 'fixture', language: 'zh_Hans', defaultCurrency: 'CNY' };
            else if (path.includes('/accounts')) result = [{ id: '21', name: '钱包', category: 1, type: 1, visible: true, currency: 'CNY', balanceCents: 0 }];
            else if (path.includes('/categories')) result = {};
            else if (path.includes('/bills/list')) result = { items: [], total: 0 };
            await route.fulfill({ json: { success: true, data: result, result } });
        });
        await page.goto('/desktop.html#/transaction/list?pageType=0&dateType=7');
        await page.getByTestId('desktop.transactions.action.import').click();
        const recovery = page.getByRole('dialog').filter({ hasText: '发现未完成的导入会话' });
        await recovery.getByRole('button', { name: '取消', exact: true }).click();
        expect(writes).toEqual([]);
        await page.getByTestId('desktop.import.file-input').setInputFiles({ name: 'synthetic.csv', mimeType: 'text/csv', buffer: Buffer.from('日期,金额\n2026-10-05,12.34') });
        await page.getByTestId('desktop.import.action.next').click();
        const consent = page.getByRole('dialog').filter({ hasText: '替换一份未完成的导入？' });
        await expect(consent).toContainText('older-fixture');
        await expect(consent).not.toContainText('recent-fixture');
        await expect(consent).toContainText('18 / 20');
        await consent.screenshot({ path: info.outputPath(`consent-${width}.png`), animations: 'disabled' });
        await consent.getByRole('button', { name: '取消', exact: true }).click();
        expect(writes).toEqual([]);
        await page.getByTestId('desktop.import.action.next').click();
        await consent.getByRole('button', { name: '确定', exact: true }).click();
        await expect.poll(() => writes.length).toBe(1);
        await expect(page.getByTestId('desktop.import.action.next')).toBeEnabled();
        expect(reads).toBe(2);
        expect(writes).toEqual(['/api/bills/import/v2/parse']);
    });
}
