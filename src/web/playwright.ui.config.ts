import { defineConfig } from '@playwright/test';

export default defineConfig({
    testDir: './e2e',
    // Runs synthetic-fixture UI specs against a local Vite preview server; real-backend desktop specs stay in playwright.config.ts.
    testMatch: ['tests/*.ui.spec.ts'],
    outputDir: './test-results/ui-specs',
    workers: 1,
    retries: 0,
    timeout: 60_000,
    reporter: 'list',
    use: {
        // WebAuthn fixtures use localhost as the relying party ID.
        baseURL: 'http://localhost:18150',
        browserName: 'chromium',
        locale: 'zh-CN',
        timezoneId: 'Asia/Shanghai',
        screenshot: 'only-on-failure'
    },
    webServer: {
        command: 'node node_modules/vite/bin/vite.js preview --host localhost --port 18150 --strictPort',
        url: 'http://localhost:18150',
        reuseExistingServer: false
    }
});
