import { DEFAULT_IMPORT_PARSE_API_TIMEOUT } from '@/consts/api.ts';
import { fetchImportStage, readImportStage } from './importStageTransport.ts';

interface ImportParseResponse {
    success: boolean;
    error?: string;
    data?: {
        session_id?: string;
        parsed_count?: number;
        unmatched_files?: unknown[];
    };
}

export async function requestImportParse(formData: FormData): Promise<ImportParseResponse> {
    const response = await fetchImportStage<ImportParseResponse>('bills/import/v2/parse', {
        method: 'POST',
        data: formData
    }, '阶段1解析', DEFAULT_IMPORT_PARSE_API_TIMEOUT);
    return readImportStage(response, '阶段1失败');
}
