type Translate = (key: string, params?: Record<string, number>) => string;

export interface ImportLlmScopeCounts {
    selected_count: number;
    eligible_count: number;
    processed_count: number;
    remaining_count: number;
}

export function formatImportLlmSuccess(kind: 'recommend' | 'analyze', data: unknown, created: number, tt: Translate): string {
    const counts = formatImportLlmCounts(data, tt);
    const createdMessage = kind === 'recommend'
        ? tt('LLM preview recommendation updated {count} rows', { count: created })
        : tt('LLM session analysis created {count} candidate rules', { count: created });
    if (counts) return kind === 'recommend' ? counts : `${counts} ${createdMessage}`;
    if (created > 0) return createdMessage;
    return tt(kind === 'recommend'
        ? 'LLM preview recommendation completed, but no suggestions were generated'
        : 'LLM session analysis completed, but no candidate rules satisfied induction conditions');
}

export function formatImportLlmCounts(data: unknown, tt: Translate): string | undefined {
    const counts = data as ImportLlmScopeCounts | undefined;
    if (!counts || ![counts.selected_count, counts.eligible_count, counts.processed_count, counts.remaining_count]
        .every(value => Number.isSafeInteger(value) && value >= 0)) return undefined;

    return tt('LLM rows: selected {selected}, eligible {eligible}, completed {processed}, remaining {remaining}', {
        selected: counts.selected_count, eligible: counts.eligible_count,
        processed: counts.processed_count, remaining: counts.remaining_count
    });
}

export function formatImportLlmError(error: unknown, tt: Translate): string | undefined {
    const failure = error as { code?: string; response?: { data?: { code?: string; error_code?: string; data?: ImportLlmScopeCounts & { limit?: number; candidates_created?: number } } } } | null;
    if (failure?.code === 'ERR_CANCELED' || failure?.code === 'ECONNABORTED') {
        return tt('The LLM request was interrupted; server work may still finish. Refresh the preview before retrying.');
    }
    const body = failure?.response?.data;
    const code = body?.code || body?.error_code;
    const messages: Record<string, string> = {
        LLM_REQUEST_TOO_LARGE: 'LLM input is too large. Reduce transaction text or candidate context before retrying.',
        LLM_INPUT_TOKEN_LIMIT: 'LLM input is too large. Reduce transaction text or candidate context before retrying.',
        LLM_OUTPUT_TOKEN_LIMIT: 'LLM output budget is invalid. Adjust the model output token setting.',
        LLM_OUTPUT_INCOMPLETE: 'The model used the whole output budget on reasoning and returned no result. Raise Max Tokens in the advanced settings, then retry the same rows.',
        LLM_BUSY: 'LLM is busy. Wait for the current requests to finish before retrying.',
        LLM_RESPONSE_SCOPE_INVALID: 'LLM returned invalid row IDs. No recommendations from this response were applied.',
        PREVIEW_SELECTION_TOO_LARGE: 'Too many draft rows. Reduce the selection and submit a smaller batch.'
    };
    let message: string | undefined;
    if (code === 'LLM_SCOPE_LIMIT_EXCEEDED' && Number.isSafeInteger(body?.data?.limit) && Number(body?.data?.limit) > 0) {
        message = tt('Select at most {limit} rows and explicitly submit smaller batches. No model call was made.', { limit: body!.data!.limit! });
    } else if (code && messages[code]) {
        message = tt(messages[code]);
    }
    const counts = formatImportLlmCounts(body?.data, tt);
    if (counts) {
        message = `${message || tt('LLM request did not complete. Review the preview before retrying remaining rows.')} ${counts}`;
        if (Number(body?.data?.candidates_created) > 0) {
            message += ` ${tt('LLM session analysis created {count} candidate rules', { count: body!.data!.candidates_created! })}`;
        }
    }
    return message;
}
