import { test, expect } from '@playwright/test';
import { closureVisualVariants, prepareClosureVisual, checkClosureKeyboard } from '../helpers/closure-visual-matrix';

for (const variant of closureVisualVariants) {
    const { mobile } = variant;
    test(`${variant.name} partial sources and authoritative conflict recovery`, async ({ page }, testInfo) => {
        await prepareClosureVisual(page, variant);
        await page.addInitScript(() => {
            localStorage.setItem('ebk_user_token', 'action-source-synthetic-only');
            localStorage.setItem('ebk_last_login_time', String(Date.now()));
            localStorage.setItem('ebk_user_info', JSON.stringify({ uid: '1', username: 'fixture', language: 'zh_Hans', defaultCurrency: 'CNY' }));
        });
        let pending = true, recoverable = true;
        const mutations: string[] = [], reads: string[] = [];
        const source = { session_id: 'chosen', session_version: 1, status: 'preview', preview_count: 3, created_at: '2026-10-04 10:00:00' };
        await page.route('**/api/**', async route => {
            const request = route.request(), url = new URL(request.url());
            const path = url.pathname;
            if (request.method() !== 'GET') mutations.push(`${request.method()} ${path}`);
            let result: unknown = [];
            if (path.endsWith('/insights/anomalies')) {
                await route.fulfill({ status: 503, json: { success: false, message: 'anomaly source unavailable' } }); return;
            }
            if (path.endsWith('/recurring/suggestions/7/accept')) {
                pending = false;
                await route.fulfill({ status: 404, json: { success: false, message: 'already processed' } }); return;
            }
            if (path.endsWith('/recurring/suggestions')) {
                const active = pending && url.searchParams.get('status') === 'pending';
                result = { items: active ? [{ id: 7, status: 'pending', name: '源状态待办', amountCents: 12345, confidenceScore: 0.9 }] : [], total: active ? 1 : 0 };
            } else if (path.endsWith('/sessions/recoverable')) {
                result = recoverable ? [source, source, { ...source, session_id: 'done', status: 'confirmed' }] : [];
            } else if (path.endsWith('/session/chosen') || path.endsWith('/preview/chosen')) {
                reads.push(path); recoverable = false;
                await route.fulfill({ status: 404, json: { success: false, error: 'source no longer available' } }); return;
            } else if (path.includes('/user/profile')) {
                result = { uid: '1', username: 'fixture', language: 'zh_Hans', defaultCurrency: 'CNY' };
            }
            await route.fulfill({ json: { success: true, data: result, result } });
        });
        const errors: string[] = [];
        page.on('pageerror', error => errors.push(error.message));
        await page.goto(mobile ? '/mobile.html#!/action-center' : '/desktop.html#/action-center');
        const root = page.getByTestId(`${mobile ? 'mobile' : 'desktop'}.action-center.page`);
        await expect(root.getByText('源状态待办', { exact: true })).toBeVisible();
        await expect(root.getByTestId('action-center.imports').getByText(source.created_at, { exact: true })).toHaveCount(1);
        await expect(root.getByText('anomaly source unavailable', { exact: true })).toBeVisible();
        await checkClosureKeyboard(page);
        await root.screenshot({ path: testInfo.outputPath('partial-sources.png') });
        await root.getByText('接受', { exact: true }).click();
        await expect(root.getByText('源状态待办', { exact: true })).toHaveCount(0);
        const imports = root.getByTestId('action-center.imports');
        if (mobile) await imports.getByText(source.created_at, { exact: true }).click();
        else await imports.getByRole('button', { name: '查看', exact: true }).click();
        await expect.poll(() => reads.length).toBeGreaterThan(0);
        if (mobile) await expect(page).toHaveURL(/sessionId=chosen/);
        else await expect(root.getByTestId('action-center.imports')).toHaveCount(0);
        expect(mutations).toEqual(['POST /api/recurring/suggestions/7/accept']);
        expect(errors).toEqual([]);
    });
}
