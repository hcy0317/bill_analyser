export type BatchEntryFieldKey = 'time' | 'type' | 'category' | 'sourceAccount' | 'sourceAmountCents' | 'destinationAccount' | 'destinationAmountCents' | 'comment' | 'tags';

export function getGridNavigationTarget(fieldsByRow: readonly (readonly BatchEntryFieldKey[])[], rowIndex: number, fieldKey: BatchEntryFieldKey, key: 'Tab' | 'Enter', reverse: boolean): { rowIndex: number; fieldKey: BatchEntryFieldKey } | undefined {
    const step = reverse ? -1 : 1;
    if (key === 'Enter') {
        // Stay in the same column, skipping rows where that column is inapplicable.
        for (let index = rowIndex + step; index >= 0 && index < fieldsByRow.length; index += step) {
            if (fieldsByRow[index]?.includes(fieldKey)) {
                return { rowIndex: index, fieldKey };
            }
        }
        return undefined;
    }

    const cells = fieldsByRow.flatMap((fields, index) => fields.map(field => ({ rowIndex: index, fieldKey: field })));
    const currentIndex = cells.findIndex(cell => cell.rowIndex === rowIndex && cell.fieldKey === fieldKey);
    return currentIndex < 0 ? undefined : cells[(currentIndex + step + cells.length) % cells.length];
}
