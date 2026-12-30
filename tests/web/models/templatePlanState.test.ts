import { describe, expect, test } from '@jest/globals';
import { TransactionTemplate } from '@/models/transaction_template.ts';

const source: any = {
    id: '7', templateType: 2, name: 'Rent', type: 3, categoryId: '4',
    sourceAccountId: '1', destinationAccountId: '0', sourceAmountCents: 12345,
    destinationAmountCents: 0, hideAmount: false, tagIds: [], comment: '',
    displayOrder: 1, hidden: true, enabled: false, scheduledFrequencyType: 2,
    scheduledFrequency: '5', scheduledStartDate: '2026-10-05', scheduledNextDate: '2026-11-05'
};
describe('template and plan source state', () => {
    test('preserves pause independently of visibility and reads the stored next date', () => {
        const plan = TransactionTemplate.ofTemplate(source);
        expect(plan.hidden).toBe(true);
        expect(plan.enabled).toBe(false);
        expect(plan.scheduledNextDate).toBe('2026-11-05');
        const request = plan.toTemplateModifyRequest();
        expect(request.sourceAmountCents).toBe(12345);
        expect(request).not.toHaveProperty('enabled');
        expect(request).not.toHaveProperty('scheduledNextDate');
    });
    test('legacy records keep existing default activation and named schedule evidence', () => {
        const legacy = TransactionTemplate.ofTemplate({ ...source, enabled: undefined, scheduledFrequencyType: undefined, scheduledFrequency: 'quarterly', scheduledNextDate: undefined });
        expect(legacy.enabled).toBe(true);
        expect(legacy.scheduledFrequency).toBe('quarterly');
        expect(legacy.scheduledNextDate).toBeUndefined();
        const draft = TransactionTemplate.createNewTransactionTemplate(legacy);
        draft.fillFrom(legacy);
        expect(draft.scheduledFrequency).toBe('quarterly');
        expect(draft.enabled).toBe(true);
    });
});
