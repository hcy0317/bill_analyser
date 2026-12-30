import { use } from 'echarts/core';
import { CanvasRenderer } from 'echarts/renderers';
import {
    LineChart,
    BarChart,
    PieChart,
    ScatterChart,
    CandlestickChart,
    RadarChart,
    SankeyChart,
    CustomChart
} from 'echarts/charts';
import {
    GridComponent,
    PolarComponent,
    GraphicComponent,
    TooltipComponent,
    LegendComponent
} from 'echarts/components';
import VChart from 'vue-echarts';

export const ECHARTS_EXTENSIONS = [
    CanvasRenderer,
    LineChart,
    BarChart,
    PieChart,
    ScatterChart,
    CandlestickChart,
    RadarChart,
    SankeyChart,
    CustomChart,
    GridComponent,
    PolarComponent,
    GraphicComponent,
    TooltipComponent,
    LegendComponent
] as const;

let registered = false;

export function ensureEChartsRegistered(): boolean {
    if (registered) {
        return false;
    }

    use([...ECHARTS_EXTENSIONS]);
    registered = true;
    return true;
}

ensureEChartsRegistered();

export default VChart;
