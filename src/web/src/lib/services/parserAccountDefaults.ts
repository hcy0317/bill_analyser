import axios from 'axios';

import {
    buildApiResponse,
    type ApiDataResponse,
    type ApiResponsePromise
} from './http.ts';

export interface ImportParserAccountDefault {
    parser_id: string;
    name: string;
    source_account_id: number | null;
}

export function isAssignableParserDefaultAccountId(value: unknown): value is number {
    return typeof value === 'number' && Number.isSafeInteger(value) && value > 0;
}

export function isParserAccountDefaultEntry(candidate: unknown): candidate is ImportParserAccountDefault {
    if (!candidate || typeof candidate !== 'object') return false;
    const { parser_id: parserId, name, source_account_id: id } = candidate as Partial<ImportParserAccountDefault>;
    // Existing i64 IDs may be outside the safe range. They are unavailable for assignment, not unset.
    return typeof parserId === 'string' && parserId.trim().length > 0
        && typeof name === 'string' && name.trim().length > 0
        && (id === null || (typeof id === 'number' && Number.isInteger(id) && id > 0));
}

const parserAccountDefaultsRoute = 'bills/import/v2/parser-account-defaults';

const parserAccountDefaultsServices = {
    getImportParserAccountDefaults: ({
        abortSignal
    }: { abortSignal?: AbortSignal } = {}): ApiResponsePromise<ImportParserAccountDefault[]> => {
        return axios.get<ApiDataResponse<ImportParserAccountDefault[]>>(
            parserAccountDefaultsRoute, { signal: abortSignal }
        ).then(response => {
            return buildApiResponse(response, response.data?.data);
        });
    },
    setImportParserAccountDefault: async ({
        parserId,
        sourceAccountId
    }: { parserId: string, sourceAccountId: number | null }): ApiResponsePromise<ImportParserAccountDefault> => {
        if (sourceAccountId !== null && !isAssignableParserDefaultAccountId(sourceAccountId)) {
            throw new RangeError('sourceAccountId must be a positive safe integer or null');
        }

        const response = await axios.put<ApiDataResponse<ImportParserAccountDefault>>(parserAccountDefaultsRoute, {
            parser_id: parserId,
            source_account_id: sourceAccountId
        });
        return buildApiResponse(response, response.data?.data);
    },
};

export default parserAccountDefaultsServices;
