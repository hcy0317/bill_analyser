import fs from 'node:fs';
import path from 'node:path';

import { beforeEach, describe, expect, jest, test } from '@jest/globals';

const mockUse = jest.fn();
const mockCanvasRenderer = { kind: 'CanvasRenderer' };
const mockCharts = {
    LineChart: { kind: 'LineChart' },
    BarChart: { kind: 'BarChart' },
    PieChart: { kind: 'PieChart' },
    ScatterChart: { kind: 'ScatterChart' },
    CandlestickChart: { kind: 'CandlestickChart' },
    RadarChart: { kind: 'RadarChart' },
    SankeyChart: { kind: 'SankeyChart' },
    CustomChart: { kind: 'CustomChart' }
};
const mockComponents = {
    GridComponent: { kind: 'GridComponent' },
    PolarComponent: { kind: 'PolarComponent' },
    GraphicComponent: { kind: 'GraphicComponent' },
    TooltipComponent: { kind: 'TooltipComponent' },
    LegendComponent: { kind: 'LegendComponent' }
};
const mockVChart = { name: 'MockVChart' };

jest.mock('echarts/core', () => ({
    use: (...args: unknown[]) => mockUse(...args)
}));
jest.mock('echarts/renderers', () => ({
    CanvasRenderer: mockCanvasRenderer
}));
jest.mock('echarts/charts', () => mockCharts);
jest.mock('echarts/components', () => mockComponents);
jest.mock('vue-echarts', () => ({
    __esModule: true,
    default: mockVChart
}));

function readWebFile(relativePath: string): string {
    return fs.readFileSync(path.resolve(process.cwd(), relativePath), 'utf-8').replace(/\r\n/g, '\n');
}

describe('echarts_lazy registration and entry wiring', () => {
    beforeEach(() => {
        jest.resetModules();
        mockUse.mockClear();
    });

    test('registers all required ECharts extensions once idempotently and exports VChart', async () => {
        const mod = await import('@/lib/echarts_lazy.ts');

        expect(mod.default).toBe(mockVChart);
        expect(mockUse).toHaveBeenCalledTimes(1);
        expect(mockUse).toHaveBeenCalledWith([
            mockCanvasRenderer,
            mockCharts.LineChart,
            mockCharts.BarChart,
            mockCharts.PieChart,
            mockCharts.ScatterChart,
            mockCharts.CandlestickChart,
            mockCharts.RadarChart,
            mockCharts.SankeyChart,
            mockCharts.CustomChart,
            mockComponents.GridComponent,
            mockComponents.PolarComponent,
            mockComponents.GraphicComponent,
            mockComponents.TooltipComponent,
            mockComponents.LegendComponent
        ]);
        expect(mod.ECHARTS_EXTENSIONS).toHaveLength(14);

        expect(mod.ensureEChartsRegistered()).toBe(false);
        expect(mockUse).toHaveBeenCalledTimes(1);
    });

    test('desktop and mobile entry points lazily register VChart without eager ECharts imports', () => {
        for (const entryPath of ['src/desktop-main.ts', 'src/mobile-main.ts']) {
            const source = readWebFile(entryPath);

            expect(source).toContain("defineAsyncComponent(() => import('@/lib/echarts_lazy.ts'))");
            expect(source).toContain("app.component('VChart', VChart);");
            expect(source).not.toMatch(/from\s+['"]echarts(?:\/|['"])/);
            expect(source).not.toMatch(/from\s+['"]vue-echarts['"]/);
            expect(source).not.toContain('echarts.use(');
        }
    });

    test('vite config enables tree-shaking and isolates ECharts into vendor-echarts chunk', () => {
        const viteConfig = readWebFile('vite.config.ts');

        expect(viteConfig).not.toContain('treeshake: false');
        expect(viteConfig).toMatch(/\(echarts\|zrender\|tslib\|resize-detector\|vue-echarts\)[\s\S]*?return 'vendor-echarts';/);
        expect(viteConfig).toMatch(/echarts_lazy[\s\S]*?return 'vendor-echarts';/);
    });
});
