import type { TransactionCategory } from '@/models/transaction_category.ts';

// Batch updates merge fields into the stored bill: a main-only choice must clear any old child.
export function billCategoryNames(categories: Record<string, TransactionCategory>, id: string) {
    const category = categories[id];
    if (!category?.name || category.hidden) return null;
    if (!category.parentId || category.parentId === '0') {
        return { main_category: category.name, sub_category: '' };
    }
    const parent = categories[category.parentId];
    return parent?.name && !parent.hidden ? { main_category: parent.name, sub_category: category.name } : null;
}
