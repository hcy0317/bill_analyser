export function extractApiErrorMessage(payload: unknown, fallbackMessage: string): string {
    if (!payload || typeof payload !== 'object') {
        return fallbackMessage;
    }

    const apiError = payload as {
        error?: string;
        message?: string;
    };

    return apiError.error || apiError.message || fallbackMessage;
}
