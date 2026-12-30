import axios, { type AxiosResponse } from 'axios';

import { DEFAULT_UPLOAD_API_TIMEOUT } from '@/consts/api.ts';
import { getHttpErrorMessage, IMPORT_FETCH_ERROR_FALLBACK } from '@/lib/api_error.ts';

export function isAbortError(error: unknown): boolean {
    return axios.isCancel(error) || (!!error && typeof error === 'object' && (
        ('name' in error && error.name === 'AbortError') || ('code' in error && error.code === 'ERR_CANCELED')
    ));
}

export function formatTimeoutSeconds(timeoutMs: number): string {
    return `${Math.round(timeoutMs / 1000)}秒`;
}

interface ImportStageOptions {
    method: 'GET' | 'POST';
    data?: FormData | Record<string, unknown>;
    params?: URLSearchParams;
    signal?: AbortSignal;
}

export async function fetchImportStage<T>(
    url: string,
    init: ImportStageOptions,
    stageLabel: string,
    timeoutMs = DEFAULT_UPLOAD_API_TIMEOUT
): Promise<AxiosResponse<T>> {
    const controller = new AbortController();
    const externalSignal = init.signal;
    const abortFromExternalSignal = () => controller.abort();
    let timedOut = false;
    const timeoutId = setTimeout(() => {
        timedOut = !controller.signal.aborted;
        controller.abort();
    }, timeoutMs);

    if (externalSignal?.aborted) {
        abortFromExternalSignal();
    } else {
        externalSignal?.addEventListener('abort', abortFromExternalSignal, { once: true });
    }

    try {
        // Only the stage deadline should abort the request, not Axios’s 10-second default.
        return await axios.request<T>({ ...init, url, timeout: 0, signal: controller.signal });
    } catch (error) {
        if (isAbortError(error)) {
            if (!timedOut) throw error;
            throw new Error(`${stageLabel}客户端等待超时（${formatTimeoutSeconds(timeoutMs)}），请检查后端 parser/import 日志确认是否仍在解析或写入`);
        }
        // Let the caller check request/session ownership before interpreting HTTP errors.
        if (axios.isAxiosError(error) && error.response) return error.response;
        throw error;
    } finally {
        clearTimeout(timeoutId);
        externalSignal?.removeEventListener('abort', abortFromExternalSignal);
    }
}

export function readImportStage<T>(response: AxiosResponse<T>, failurePrefix: string): T {
    if (response.status < 200 || response.status >= 300) {
        const reason = getHttpErrorMessage(response.data, response.headers?.['content-type'], IMPORT_FETCH_ERROR_FALLBACK);
        throw new Error(`${failurePrefix}: ${reason}`);
    }
    return response.data;
}
