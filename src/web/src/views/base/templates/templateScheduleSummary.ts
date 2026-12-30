interface PlanSummaryInput {
    enabled?: boolean;
    scheduledFrequencyType?: number;
    scheduledFrequency?: string;
    scheduledNextDate?: string;
}

interface PlanSummaryFormatters {
    tt: (key: string, args?: Record<string, string>) => string;
    weekdays: (days: number[]) => string;
    monthdays: (days: number[]) => string;
}

// Presentation only: the next date is source evidence, not a client-side forecast.
export function templateScheduleSummary(plan: PlanSummaryInput, format: PlanSummaryFormatters): string {
    const values = (plan.scheduledFrequency || '').split(',').map(value => value.trim())
        .filter(Boolean).map(Number).filter(Number.isInteger);
    let frequency = plan.scheduledFrequency || format.tt('Disabled');
    if (plan.scheduledFrequencyType === 1) {
        frequency = values.length ? format.tt('format.misc.everyMultiDaysOfWeek', { days: format.weekdays(values) }) : format.tt('Weekly');
    } else if (plan.scheduledFrequencyType === 2) {
        frequency = values.length ? format.tt('format.misc.everyMultiDaysOfMonth', { days: format.monthdays(values) }) : format.tt('Monthly');
    }
    return [format.tt(plan.enabled === false ? 'Plan Paused' : 'Enabled'), frequency,
        `${format.tt('Next Date')}: ${plan.scheduledNextDate || '—'}`].join(' · ');
}
