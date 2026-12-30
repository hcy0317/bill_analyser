import { getApiErrorMessageOrDefault } from '@/lib/api_error.ts';

export function getErrorMessage(error: unknown, fallbackMessage: string): string {
    return getApiErrorMessageOrDefault(error, fallbackMessage);
}
