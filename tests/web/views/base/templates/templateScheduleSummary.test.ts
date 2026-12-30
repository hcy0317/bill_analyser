import { describe, expect, test } from '@jest/globals';
import { templateScheduleSummary } from '@/views/base/templates/templateScheduleSummary.ts';

const formatters = {
    tt: (key: string, args?: Record<string, unknown>) => args ? `${key}:${args['days']}` : key,
    weekdays: (days: number[]) => `week-${days.join(',')}`,
    monthdays: (days: number[]) => `month-${days.join(',')}`
};
describe('shared plan summary', () => {
    test('shows state, actual rule and stored next date without conflating hidden and paused', () => {
        expect(templateScheduleSummary({ enabled: false, scheduledFrequencyType: 2, scheduledFrequency: '5,20', scheduledNextDate: '2026-11-05' }, formatters))
            .toBe('Plan Paused · format.misc.everyMultiDaysOfMonth:month-5,20 · Next Date: 2026-11-05');
        expect(templateScheduleSummary({ enabled: true, scheduledFrequencyType: 1, scheduledFrequency: '1,3' }, formatters))
            .toBe('Enabled · format.misc.everyMultiDaysOfWeek:week-1,3 · Next Date: —');
    });
    test('keeps named legacy evidence and does not invent a computed date or interval', () => {
        expect(templateScheduleSummary({ scheduledFrequency: 'quarterly' }, formatters)).toContain('quarterly');
        expect(templateScheduleSummary({}, formatters)).toContain('Disabled');
        expect(templateScheduleSummary({ scheduledFrequencyType: 1 }, formatters)).toContain('Weekly');
        expect(templateScheduleSummary({ scheduledFrequencyType: 2, scheduledFrequency: 'bad' }, formatters)).toContain('Monthly');
    });
});
