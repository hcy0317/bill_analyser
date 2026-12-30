import { computed, type ComputedRef, type Ref } from 'vue';

import { looksLikeStructuredBillStatementFile } from './importConfigHelpers.ts';

export interface ImportSourceSelectionOptions {
    importFile: ComputedRef<File | undefined>;
    importFiles: Ref<File[]>;
}

// 导入来源选择只根据文件名和选择状态派生 UI 可见项，不触发文件读取或服务端请求。
export function useImportSourceSelection(options: ImportSourceSelectionOptions) {
    const fileType = computed<string>(() => {
        const currentFile = options.importFile.value;
        const lowerName = currentFile?.name.toLowerCase() || '';
        if (lowerName.endsWith('.csv') || lowerName.endsWith('.txt')) {
            return 'dsv';
        }

        return 'auto';
    });

    const showHandlingMethodSelector = computed<boolean>(() => {
        if (options.importFiles.value.length > 1) {
            return false;
        }

        if (fileType.value !== 'dsv') {
            return false;
        }

        return !looksLikeStructuredBillStatementFile(options.importFile.value);
    });

    return {
        fileType,
        showHandlingMethodSelector,
        supportedImportFileExtensions: computed<string>(() => '.csv,.xls,.xlsx,.txt,.pdf,.html,.eml')
    };
}
