import { nextTick, ref, type Ref } from 'vue';

import type { ImportSessionSummary } from '@/models/import_preview.ts';
import type { ImportTransaction } from '@/models/imported_transaction.ts';
import { getDefaultImportDirectoryHandle } from '@/lib/importDirectoryPreference.ts';
import { openImportFileDialog } from '@/lib/importFileDialog.ts';
import services from '@/lib/services.ts';
import logger from '@/lib/logger.ts';
import { prepareImportRecoveryConsent } from '@/lib/importRecoveryConsent.ts';

import type { ImportPreviewMetadata } from '../importPreviewIndex.ts';
import type { ImportTransactionDialogStep } from './types.ts';
import { requiresPdfOpenPassword } from './importConfigHelpers.ts';

interface PendingPreviewPageRequest {
    page: number;
    pageSize: number;
    sortBy: string;
    sortDirection: 'asc' | 'desc';
}

interface ConfirmDialogBridge {
    open(
        title: string,
        text: string,
        options: Record<string, unknown>
    ): Promise<unknown>;
}

interface ImportEntryContinuityOptions {
    readonly currentStep: Ref<ImportTransactionDialogStep>;
    readonly formatCount: (count: number) => string;
    readonly getConfiguredDirectoryName: () => string;
    readonly getConfirmDialog: () => ConfirmDialogBridge | null;
    readonly importProcess: Ref<number>;
    readonly importTransactions: Ref<ImportTransaction[] | undefined>;
    readonly pendingInitialCheckDataPageRequest: Ref<PendingPreviewPageRequest | null>;
    readonly previewMetadata: Ref<ImportPreviewMetadata | null>;
    readonly previewPageSortBy: Ref<string>;
    readonly previewPageSortDirection: Ref<'asc' | 'desc'>;
    readonly previewTotalCount: Ref<number>;
    readonly serverPagedPreviewMode: Ref<boolean>;
    readonly serverSessionId: Ref<string>;
    readonly showError: (error: unknown) => void;
    readonly showState: Ref<boolean>;
}

export function useImportEntryContinuity(options: ImportEntryContinuityOptions) {
    const defaultDirectoryHandle = ref<FileSystemDirectoryHandle | null>(null);
    let entryGeneration = 0;

    function reportImportContinuityError(message: string, error: unknown): void {
        logger.warn(message, error);
        options.showError(error);
    }

    async function loadDefaultImportDirectory(): Promise<void> {
        try {
            defaultDirectoryHandle.value = await getDefaultImportDirectoryHandle();
        } catch (error) {
            defaultDirectoryHandle.value = null;
            logger.warn('[三阶段导入] 读取默认导入位置失败:', error);
        }
    }

    async function openConfiguredImportFileDialog({
        accept,
        fileInput,
        onFilesSelected
    }: {
        accept: string;
        fileInput: HTMLInputElement | null;
        onFilesSelected: (files: readonly File[]) => void;
    }): Promise<void> {
        try {
            await openImportFileDialog({
                accept,
                defaultDirectoryHandle: options.getConfiguredDirectoryName()
                    ? defaultDirectoryHandle.value
                    : null,
                fileInput,
                onFilesSelected
            });
        } catch (error) {
            reportImportContinuityError('[三阶段导入] 打开文件选择器失败:', error);
        }
    }

    async function cleanupServerSession(): Promise<void> {
        entryGeneration++;
        if (!options.serverSessionId.value) return;
        const sessionId = options.serverSessionId.value;
        await services.deleteImportSession({ sessionId });
        logger.info(`[三阶段导入] 已清理会话: ${sessionId}`);
        if (options.serverSessionId.value === sessionId) {
            options.serverSessionId.value = '';
            options.previewMetadata.value = null;
        }
    }

    function resumeImportSession(session: ImportSessionSummary): void {
        options.serverSessionId.value = session.session_id;
        options.previewTotalCount.value = Math.max(Number(session.preview_count) || 0, 0);
        options.previewMetadata.value = null;
        options.serverPagedPreviewMode.value = true;
        options.previewPageSortBy.value = '';
        options.previewPageSortDirection.value = 'asc';
        options.importTransactions.value = [];
        options.pendingInitialCheckDataPageRequest.value = {
            page: 1,
            pageSize: 10,
            sortBy: '',
            sortDirection: 'asc'
        };
        options.currentStep.value = 'checkData';
        options.importProcess.value = 100;
    }

    async function offerRecoverableImportSession(requestedSessionId?: string): Promise<void> {
        const generation = ++entryGeneration;
        try {
            if (requestedSessionId) {
                const response = await services.getImportSession({ sessionId: requestedSessionId });
                if (!options.showState.value || generation !== entryGeneration) return;
                const session = response.data.result;
                if (!response.data.success || !session || session.session_id !== requestedSessionId
                    || session.status !== 'preview' || !Number.isSafeInteger(session.preview_count) || session.preview_count <= 0
                    || !Number.isSafeInteger(session.session_version) || session.session_version <= 0) {
                    throw new Error('Import session is no longer available');
                }
                resumeImportSession(session);
                return;
            }
            const response = await services.getRecoverableImportSessions();
            const sessions = Array.isArray(response.data?.result) ? response.data.result : [];
            const latest = sessions[0];
            if (!options.showState.value || generation !== entryGeneration || !latest?.session_id) return;
            await nextTick();
            if (!options.showState.value || generation !== entryGeneration) return;
            const shouldResume = await options.getConfirmDialog()?.open(
                'Unfinished import session found',
                'Resume the previous import preview?',
                {
                    count: options.formatCount(latest.preview_count || 0),
                    details: [`${latest.created_at} · ${options.formatCount(latest.preview_count || 0)}`]
                }
            );
            if (!options.showState.value || generation !== entryGeneration) return;
            if (shouldResume) {
                resumeImportSession(latest);
                return;
            }
            // Declining recovery is not consent to discard any saved preview.
        } catch (error) {
            logger.warn('[三阶段导入] 检查残留会话失败:', error);
            throw error;
        }
    }

    // PDF 打开口令只随本次上传表单提交：不落库、不写日志、不进入恢复会话。
    const pdfPassword = ref('');

    function setPdfPassword(value: string): void {
        pdfPassword.value = value;
    }

    async function prepareNewImportFiles(files: readonly File[]) {
        const generation = entryGeneration;
        const plan = await prepareImportRecoveryConsent(async () => {
            const response = await services.getImportRecoveryCreationPlan();
            if (!response.data.success || !response.data.result) throw new Error('Unable to load import recovery slots');
            return response.data.result;
        }, async targets => {
            if (!options.showState.value || generation !== entryGeneration) return false;
            return !!await options.getConfirmDialog()?.open(
                'Replace an unfinished import?',
                'Starting this import will remove only the listed previews and their draft changes. Imported transactions are not affected.',
                { details: targets.map(slot => `${slot.session_id} · ${slot.updated_at} · ${options.formatCount(slot.preview_count)} / ${options.formatCount(slot.parsed_count)}`) }
            );
        });
        if (!plan || !options.showState.value || generation !== entryGeneration) return null;
        const formData = new FormData();
        for (const file of files) formData.append('files', file);
        formData.append('parser_type', 'auto');
        formData.append('recovery_consent', JSON.stringify(plan));
        const password = pdfPassword.value;
        if (requiresPdfOpenPassword(files) && password) {
            formData.append('pdf_password', password);
        }
        return formData;
    }

    return {
        cleanupServerSession,
        pdfPassword,
        setPdfPassword,
        prepareNewImportFiles,
        loadDefaultImportDirectory,
        offerRecoverableImportSession,
        openConfiguredImportFileDialog,
        reportImportContinuityError
    };
}
