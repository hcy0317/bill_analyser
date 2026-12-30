import { isObject, isString } from '@/lib/common.ts';

export const IMPORT_FETCH_ERROR_FALLBACK = '服务器未提供错误详情';

function stringField(value: unknown): string | null {
    if (!isString(value)) {
        return null;
    }

    const trimmed = value.trim();
    return trimmed ? trimmed : null;
}

function objectField(value: object, key: string): unknown {
    return (value as Record<string, unknown>)[key];
}

function responseDataMessage(data: unknown): string | null {
    if (isString(data)) {
        return stringField(data);
    }

    if (!isObject(data)) {
        return null;
    }

    return stringField(objectField(data, 'error'))
        ?? stringField(objectField(data, 'message'));
}

/** Read an already received HTTP error without exposing its raw response body. */
export async function readFetchErrorMessage(response: Response, fallback: string): Promise<string> {
    let body: string;
    try {
        body = await response.text();
    } catch (error) {
        if (isObject(error) && objectField(error, 'name') === 'AbortError') {
            throw error;
        }
        return fallback;
    }

    return getHttpErrorMessage(body, response.headers.get('content-type'), fallback);
}

/** Axios may already have decoded JSON; never render a raw proxy page or malformed envelope. */
export function getHttpErrorMessage(payload: unknown, contentType: unknown, fallback: string): string {
    const mediaType = stringField(contentType)?.split(';', 1)[0]?.trim().toLowerCase();
    const plainText = !mediaType || mediaType === 'text/plain';
    const json = mediaType === 'application/json' || mediaType?.endsWith('+json');
    if (!plainText && !json) {
        return fallback;
    }

    const body = isString(payload) ? payload.trim() : '';
    try {
        const data: unknown = isString(payload) ? JSON.parse(body) : payload;
        const message = isObject(data) ? responseDataMessage(data) : null;
        return message && !message.startsWith('<') ? message : fallback;
    } catch {
        // A mislabeled JSON response must never fall through as readable text.
        const looksLikeJson = body.startsWith('{') || body.startsWith('[') || body.startsWith('"');
        return plainText && body && !body.startsWith('<') && !looksLikeJson ? body : fallback;
    }
}

export function getApiErrorMessage(error: unknown): string | null {
    if (isObject(error)) {
        const response = objectField(error, 'response');
        if (isObject(response)) {
            const message = responseDataMessage(objectField(response, 'data'));
            if (message) {
                return message;
            }
        }

        const directMessage = stringField(objectField(error, 'message'));
        if (directMessage) {
            return directMessage;
        }
    }

    return stringField(error);
}

export function getApiErrorMessageOrDefault(error: unknown, fallback: string): string {
    return getApiErrorMessage(error) || fallback;
}

/** An authenticated account mutation was denied, not the login session. */
export function isInvalidOperationPasswordError(error: unknown): boolean {
    if (!isObject(error)) return false;
    const response = objectField(error, 'response');
    if (!isObject(response) || objectField(response, 'status') !== 403) return false;
    const data = objectField(response, 'data');
    return isObject(data) && objectField(data, 'code') === 'OPERATION_PASSWORD_INVALID';
}
