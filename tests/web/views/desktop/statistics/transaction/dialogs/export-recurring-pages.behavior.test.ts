import { beforeEach, describe, expect, jest, test } from '@jest/globals';

let mockUserNickname = 'Alice';
const mockCopyTextToClipboard = jest.fn();
const mockStartDownloadFile = jest.fn();
const mockShowMessage = jest.fn();

jest.mock('vue', () => {
    const actual = jest.requireActual('vue') as any;
    return {
        ...actual,
        useTemplateRef: () => actual.ref(null)
    };
});
jest.mock('@/components/desktop/SnackBar.vue', () => ({
    __esModule: true,
    default: { name: 'Wave11ExportSnackBarStub', template: '<div />' }
}));
jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({
        tt: (key: string, values?: { nickname?: string }) => values?.nickname
            ? `tt:${key}:${values.nickname}`
            : `tt:${key}`
    })
}));
jest.mock('@/stores/user.ts', () => ({
    useUserStore: () => ({
        get currentUserNickname() {
            return mockUserNickname;
        }
    })
}));
jest.mock('@/lib/common.ts', () => ({
    replaceAll: (value: string, search: string, replacement: string) => value.split(search).join(replacement)
}));
jest.mock('@/lib/ui/common.ts', () => ({
    copyTextToClipboard: (...args: unknown[]) => mockCopyTextToClipboard(...args),
    startDownloadFile: (...args: unknown[]) => mockStartDownloadFile(...args)
}));
import { KnownFileType } from '@/core/file.ts';
import ExportDialog from '@/views/desktop/statistics/transaction/dialogs/ExportDialog.vue';

function setupExportDialog(): { bindings: any; exposed: Record<string, unknown> } {
    const exposed: Record<string, unknown> = {};
    const bindings = (ExportDialog as any).setup({}, {
        attrs: {},
        slots: {},
        emit: jest.fn(),
        expose: (value: Record<string, unknown>) => Object.assign(exposed, value)
    });
    bindings.buttonContainer.value = { id: 'button-container' };
    bindings.snackbar.value = { showMessage: mockShowMessage };
    return { bindings, exposed };
}

beforeEach(() => {
    jest.clearAllMocks();
    mockUserNickname = 'Alice';
});

describe('statistics ExportDialog', () => {
    test('opens with CSV defaults and projects headers and rows into table bindings', () => {
        const { bindings, exposed } = setupExportDialog();
        const options = {
            headers: ['Name,Label', 'Amount'],
            data: [
                ['Coffee, shop', '12.34'],
                ['Salary', '1000.00']
            ]
        };

        expect(exposed).toEqual({ open: bindings.open });
        (exposed['open'] as (value: typeof options) => void)(options);

        expect(bindings.showState.value).toBe(true);
        expect(bindings.fileFormat.value).toBe(KnownFileType.CSV.extension);
        expect(bindings.showRawData.value).toBe(false);
        expect(bindings.dataTableHeaders.value).toEqual([
            { key: '0', value: 'column0', title: 'Name,Label', sortable: false, nowrap: true },
            { key: '1', value: 'column1', title: 'Amount', sortable: true, nowrap: true }
        ]);
        expect(bindings.dataTableItems.value).toEqual([
            { column0: 'Coffee, shop', column1: '12.34' },
            { column0: 'Salary', column1: '1000.00' }
        ]);
        expect(bindings.exportedData.value).toBe(
            'Name Label,Amount\nCoffee  shop,12.34\nSalary,1000.00'
        );

        bindings.open({ headers: undefined, data: undefined } as any);
        expect(bindings.headers.value).toEqual([]);
        expect(bindings.data.value).toEqual([]);
        expect(bindings.exportedData.value).toBe('');
    });

    test('exports TSV and Markdown while sanitizing format delimiters', () => {
        const { bindings } = setupExportDialog();
        bindings.open({
            headers: ['Name\tLabel', 'Pipe|Value'],
            data: [['A\tB', 'C|D']]
        });

        bindings.fileFormat.value = KnownFileType.TSV.extension;
        expect(bindings.exportedData.value).toBe('Name Label\tPipe|Value\nA B\tC|D');

        bindings.fileFormat.value = KnownFileType.MARKDOWN.extension;
        expect(bindings.exportedData.value).toBe(
            '| Name\tLabel | Pipe Value |\n| --- | --- |\n| A\tB | C D |'
        );

        bindings.fileFormat.value = 'unsupported';
        expect(bindings.exportedData.value).toBe('');
    });

    test('copies, downloads with known/fallback formats, resolves filenames, and cancels', () => {
        const { bindings } = setupExportDialog();
        bindings.open({ headers: ['Name'], data: [['Coffee']] });

        expect(bindings.fileName.value).toBe('tt:dataExport.exportStatisticsFileName:Alice');
        bindings.copy();
        expect(mockCopyTextToClipboard).toHaveBeenCalledWith(
            'Name\nCoffee',
            { id: 'button-container' }
        );
        expect(mockShowMessage).toHaveBeenCalledWith('Data copied');

        bindings.fileFormat.value = KnownFileType.MARKDOWN.extension;
        bindings.save();
        expect(mockStartDownloadFile).toHaveBeenLastCalledWith(
            'tt:dataExport.exportStatisticsFileName:Alice.md',
            expect.objectContaining({ type: 'text/markdown' })
        );

        mockUserNickname = '';
        const fallback = setupExportDialog().bindings;
        fallback.open({ headers: ['Name'], data: [['Coffee']] });
        fallback.fileFormat.value = 'unsupported';
        fallback.save();
        expect(fallback.fileName.value).toBe('tt:dataExport.defaultExportStatisticsFileName');
        expect(mockStartDownloadFile).toHaveBeenLastCalledWith(
            'tt:dataExport.defaultExportStatisticsFileName.csv',
            expect.objectContaining({ type: 'text/csv' })
        );

        bindings.cancel();
        expect(bindings.showState.value).toBe(false);
    });
});
