import type { ImportPreviewRecord } from '@/models/import_preview.ts';
import { isImportPreviewStateSnapshot } from '@/models/import_preview_state.ts';
import { collectClassificationAbstentionReasons } from '@/models/imported_transaction/matching.ts';
import type { ImportPreviewSignalViewModel } from '@/views/desktop/transactions/import/checkDataMatching.ts';

interface PreviewDisplayRow {
    record: ImportPreviewRecord;
    signal: ImportPreviewSignalViewModel;
}

export function rowSubtitle(row: Pick<PreviewDisplayRow, 'record'>, translate: (key: string) => string = key => key): string {
    const snapshot = row.record.preview_state;
    const issues = isImportPreviewStateSnapshot(snapshot) ? snapshot.issues : [];
    return [
        row.record.preview_date || '',
        row.record.preview_main_category || '',
        row.record.preview_sub_category || '',
        row.record.preview_description || '',
        row.record.matching?.transfer_review?.read_only === true ? translate(row.record.matching.transfer_review.reason) : '',
        ...collectClassificationAbstentionReasons(row.record.matching?.classification_policy, {
            category: issues.includes('missing_category') || issues.includes('invalid_category'),
            source_account: issues.includes('missing_source_account') || issues.includes('invalid_source_account'),
            destination_account: issues.includes('missing_destination_account') || issues.includes('invalid_destination_account')
        })
    ].filter(Boolean).join(' · ');
}

export function formatAmount(row: Pick<PreviewDisplayRow, 'record'>): string {
    const amount = Number(row.record.preview_amount_cents || 0) / 100;
    return Number.isFinite(amount) ? amount.toFixed(2) : '0.00';
}

export function signalChips(row: Pick<PreviewDisplayRow, 'signal'>): Array<{ label: string; tone: string; historyBillId?: number }> {
    const chips: Array<{ label: string; tone: string; historyBillId?: number }> = [];
    if (row.signal.parser) chips.push({ label: 'Parser', tone: 'neutral' });
    if (row.signal.dedup) chips.push({ label: row.signal.dedup.labelKey, tone: 'neutral' });
    if (row.signal.historyRewrite) chips.push({
        label: row.signal.historyRewrite.labelKey,
        tone: 'warning',
        historyBillId: row.signal.historyRewrite.historyBillId
    });
    if (row.signal.transferSuggestion) chips.push({ label: row.signal.transferSuggestion.labelKey, tone: 'info' });
    if (row.signal.learning) chips.push({ label: row.signal.learning.labelKey, tone: row.signal.learning.color === 'success' ? 'success' : 'warning' });
    if (row.signal.llm) chips.push({ label: row.signal.llm.labelKey, tone: 'warning' });
    return chips;
}

export function detailLines(row: Pick<PreviewDisplayRow, 'signal'>): string[] {
    return [
        ...(row.signal.historyRewrite?.detailLines || []),
        ...(row.signal.transferSuggestion?.detailLines || []),
        ...(row.signal.learning?.detailLines || []),
        ...(row.signal.llm?.detailLines || []),
        ...(row.signal.dedup?.detailLines || [])
    ];
}
