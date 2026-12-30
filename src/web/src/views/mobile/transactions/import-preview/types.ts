import type { ImportPreviewRecord } from '@/models/import_preview.ts';
import type { ImportPreviewSignalViewModel } from '@/views/desktop/transactions/import/checkDataMatching.ts';

export interface MobileImportPreviewRow {
    id: number;
    record: ImportPreviewRecord;
    selected: boolean;
    signal: ImportPreviewSignalViewModel;
    busy: boolean;
}
