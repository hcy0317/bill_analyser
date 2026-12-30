import { ref, computed } from 'vue';
import { defineStore } from 'pinia';

import { type BeforeResolveFunction, itemAndIndex, entries } from '@/core/base.ts';

import { TransactionType } from '@/core/transaction.ts';
import { TemplateType } from '@/core/template.ts';

import {
    type TransactionTemplateInfoResponse,
    type TransactionTemplateNewDisplayOrderRequest,
    TransactionTemplate
} from '@/models/transaction_template.ts';

import { isDefined, isObject, isArray, isEquals } from '@/lib/common.ts';

import logger from '@/lib/logger.ts';
import services, { type ApiResponsePromise } from '@/lib/services.ts';

export const useTransactionTemplatesStore = defineStore('transactionTemplates', () =>{
    const allTransactionTemplates = ref<Record<number, TransactionTemplate[]>>({});
    const allTransactionTemplatesMap = ref<Record<number, Record<string, TransactionTemplate>>>({});
    const transactionTemplateListStatesInvalid = ref<Record<number, boolean>>({});
    const loadAllTemplatesPromises = ref<Record<number, Promise<TransactionTemplate[]> | null>>({});

    const allVisibleTemplates = computed<Record<number, TransactionTemplate[]>>(() => {
        const allVisibleTemplates: Record<number, TransactionTemplate[]> = {};

        for (const [templateType, allTemplates] of entries(allTransactionTemplates.value)) {
            const visibleTemplates: TransactionTemplate[] = [];

            for (const template of allTemplates) {
                if (!template.hidden) {
                    visibleTemplates.push(template);
                }
            }

            allVisibleTemplates[parseInt(templateType)] = visibleTemplates;
        }

        return allVisibleTemplates;
    });

    const allAvailableTemplatesCount = computed<Record<number, number>>(() => {
        const allAvailableTemplateCounts: Record<number, number> = {};

        for (const [templateType, allTemplates] of entries(allTransactionTemplates.value)) {
            allAvailableTemplateCounts[parseInt(templateType)] = allTemplates.length;
        }

        return allAvailableTemplateCounts;
    });

    const allVisibleTemplatesCount = computed<Record<number, number>>(() => {
        const allVisibleTemplateCounts: Record<number, number> = {};

        for (const [templateType, allTemplates] of entries(allVisibleTemplates.value)) {
            allVisibleTemplateCounts[parseInt(templateType)] = allTemplates.length;
        }

        return allVisibleTemplateCounts;
    });

    function loadTransactionTemplateList(templateType: number, templates: TransactionTemplate[]): void {
        allTransactionTemplates.value[templateType] = templates;
        allTransactionTemplatesMap.value[templateType] = {};

        for (const template of templates) {
            allTransactionTemplatesMap.value[templateType][template.id] = template;
        }
    }

    function addTemplateToTransactionTemplateList(templateType: number, template: TransactionTemplate): void {
        const templates = allTransactionTemplates.value[templateType];
        const templateMap = allTransactionTemplatesMap.value[templateType];

        if (isArray(templates)) {
            templates.push(template);
        }

        if (isObject(templateMap)) {
            templateMap[template.id] = template;
        }
    }

    function updateTemplateInTransactionTemplateList(templateType: number, updatedTemplate: TransactionTemplate): void {
        const templates = allTransactionTemplates.value[templateType];
        const templateMap = allTransactionTemplatesMap.value[templateType];

        if (isArray(templates)) {
            for (const [template, index] of itemAndIndex(templates)) {
                if (template.id === updatedTemplate.id) {
                    templates.splice(index, 1, updatedTemplate);
                    break;
                }
            }
        }

        if (isObject(templateMap)) {
            templateMap[updatedTemplate.id] = updatedTemplate;
        }
    }

    function updateTemplateDisplayOrderInTransactionTemplateList(templateType: number, { from, to }: { from: number, to: number }): void {
        const templates = allTransactionTemplates.value[templateType];

        if (isArray(templates)) {
            templates.splice(to, 0, templates.splice(from, 1)[0] as TransactionTemplate);
        }
    }

    function updateTemplateVisibilityInTransactionTemplateList(templateType: number, { template, hidden }: { template: TransactionTemplate, hidden: boolean }): void {
        const templateMap = allTransactionTemplatesMap.value[templateType];

        if (isObject(templateMap)) {
            if (templateMap[template.id]) {
                templateMap[template.id]!.hidden = hidden;
            }
        }
    }

    function removeTemplateFromTransactionTemplateList(templateType: number, currentTemplate: TransactionTemplate): void {
        const templates = allTransactionTemplates.value[templateType];
        const templateMap = allTransactionTemplatesMap.value[templateType];

        if (isArray(templates)) {
            for (const [template, index] of itemAndIndex(templates)) {
                if (template.id === currentTemplate.id) {
                    templates.splice(index, 1);
                    break;
                }
            }
        }

        if (isObject(templateMap)) {
            if (templateMap[currentTemplate.id]) {
                delete templateMap[currentTemplate.id];
            }
        }
    }

    let templatesSessionVersion = 0;
    const templateTypeRequestVersions: Record<number, number> = {};

    function updateTransactionTemplateListInvalidState(templateType: number, invalidState: boolean): void {
        transactionTemplateListStatesInvalid.value[templateType] = invalidState;
        if (invalidState) {
            templateTypeRequestVersions[templateType] = (templateTypeRequestVersions[templateType] ?? 0) + 1;
            loadAllTemplatesPromises.value[templateType] = null;
        }
    }

    function resetTransactionTemplates(): void {
        templatesSessionVersion += 1;
        allTransactionTemplates.value = {};
        allTransactionTemplatesMap.value = {};
        transactionTemplateListStatesInvalid.value = {};
        loadAllTemplatesPromises.value = {};
    }

    function loadAllTemplates({ templateType, force }: { templateType: number, force?: boolean }): Promise<TransactionTemplate[]> {
        if (!force && isDefined(transactionTemplateListStatesInvalid.value[templateType]) && !transactionTemplateListStatesInvalid.value[templateType]) {
            return new Promise((resolve) => {
                resolve(allTransactionTemplates.value[templateType] || []);
            });
        }

        if (!force && loadAllTemplatesPromises.value[templateType]) {
            return loadAllTemplatesPromises.value[templateType] as Promise<TransactionTemplate[]>;
        }

        const requestSessionVersion = templatesSessionVersion;
        const requestTypeVersion = templateTypeRequestVersions[templateType] ?? 0;
        const promise = new Promise<TransactionTemplate[]>((resolve, reject) => {
            services.getAllTransactionTemplates({ templateType }).then(response => {
                const data = response.data;

                if (!data || !data.success || !data.result) {
                    reject({ message: 'Unable to retrieve template list' });
                    return;
                }

                if (requestSessionVersion !== templatesSessionVersion || requestTypeVersion !== (templateTypeRequestVersions[templateType] ?? 0)) {
                    resolve(allTransactionTemplates.value[templateType] || []);
                    return;
                }

                if (!isDefined(transactionTemplateListStatesInvalid.value[templateType]) || transactionTemplateListStatesInvalid.value[templateType]) {
                    updateTransactionTemplateListInvalidState(templateType, false);
                }

                const templates = TransactionTemplate.ofMultiTemplates(data.result);

                if (force && data.result && isEquals(allTransactionTemplates.value[templateType], templates)) {
                    reject({ message: 'Template list is up to date', isUpToDate: true });
                    return;
                }

                loadTransactionTemplateList(templateType, templates);

                resolve(templates);
            }).catch(error => {
                if (force) {
                    logger.error('failed to force load template list', error);
                } else {
                    logger.error('failed to load template list', error);
                }

                if (error.response && error.response.data && error.response.data.message) {
                    reject({ error: error.response.data });
                } else if (!error.processed) {
                    reject({ message: 'Unable to retrieve template list' });
                } else {
                    reject(error);
                }
            });
        }).finally(() => {
            if (loadAllTemplatesPromises.value[templateType] === promise) {
                loadAllTemplatesPromises.value[templateType] = null;
            }
        });

        if (!force) {
            loadAllTemplatesPromises.value[templateType] = promise;
        }

        return promise;
    }

    function getTemplate({ templateId, templateType }: { templateId: string, templateType?: number }): Promise<TransactionTemplate> {
        return new Promise((resolve, reject) => {
            services.getTransactionTemplate({
                id: templateId,
                templateType: templateType
            }).then(response => {
                const data = response.data;

                if (!data || !data.success || !data.result) {
                    reject({ message: 'Unable to retrieve template' });
                    return;
                }

                const template = TransactionTemplate.ofTemplate(data.result);

                resolve(template);
            }).catch(error => {
                logger.error('failed to load template info', error);

                if (error.response && error.response.data && error.response.data.message) {
                    reject({ error: error.response.data });
                } else if (!error.processed) {
                    reject({ message: 'Unable to retrieve template' });
                } else {
                    reject(error);
                }
            });
        });
    }

    function saveTemplateContent({ template, isEdit, clientSessionId }: { template: TransactionTemplate, isEdit: boolean, clientSessionId: string }): Promise<TransactionTemplate> {
        return new Promise((resolve, reject) => {
            let promise: ApiResponsePromise<TransactionTemplateInfoResponse>;

            if (template.type !== TransactionType.Expense &&
                template.type !== TransactionType.Income &&
                template.type !== TransactionType.Transfer) {
                reject({ message: 'An error occurred' });
                return;
            }

            if (!isEdit) {
                promise = services.addTransactionTemplate(template.toTemplateCreateRequest(clientSessionId));
            } else {
                promise = services.modifyTransactionTemplate(template.toTemplateModifyRequest());
            }

            promise.then(response => {
                const data = response.data;

                if (!data || !data.success || !data.result) {
                    if (!isEdit) {
                        reject({ message: 'Unable to add template' });
                    } else {
                        reject({ message: 'Unable to save template' });
                    }
                    return;
                }

                const template = TransactionTemplate.ofTemplate(data.result);

                if (!isEdit) {
                    addTemplateToTransactionTemplateList(template.templateType, template);
                } else {
                    updateTemplateInTransactionTemplateList(template.templateType, template);
                }

                resolve(template);
            }).catch(error => {
                logger.error('failed to save template', error);

                if (error.response && error.response.data && error.response.data.message) {
                    reject({ error: error.response.data });
                } else if (!error.processed) {
                    if (!isEdit) {
                        reject({ message: 'Unable to add template' });
                    } else {
                        reject({ message: 'Unable to save template' });
                    }
                } else {
                    reject(error);
                }
            });
        });
    }

    function changeTemplateDisplayOrder({ templateType, templateId, from, to }: { templateType: number, templateId: string, from: number, to: number }): Promise<void> {
        return new Promise((resolve, reject) => {
            let currentTemplate: TransactionTemplate | null = null;

            if (!isArray(allTransactionTemplates.value[templateType])) {
                reject({ message: 'Unable to move template' });
                return;
            }

            for (const template of allTransactionTemplates.value[templateType]) {
                if (template.id === templateId) {
                    currentTemplate = template;
                    break;
                }
            }

            if (!currentTemplate || !allTransactionTemplates.value[templateType][to]) {
                reject({ message: 'Unable to move template' });
                return;
            }

            if (isDefined(transactionTemplateListStatesInvalid.value[templateType]) && !transactionTemplateListStatesInvalid.value[templateType]) {
                updateTransactionTemplateListInvalidState(templateType, true);
            }

            updateTemplateDisplayOrderInTransactionTemplateList(templateType, { from, to });

            resolve();
        });
    }

    function updateTemplateDisplayOrders({ templateType }: { templateType: number }): Promise<boolean> {
        const newDisplayOrders: TransactionTemplateNewDisplayOrderRequest[] = [];

        if (isArray(allTransactionTemplates.value[templateType])) {
            for (const [template, index] of itemAndIndex(allTransactionTemplates.value[templateType])) {
                newDisplayOrders.push({
                    id: template.id,
                    displayOrder: index + 1
                });
            }
        }

        return new Promise((resolve, reject) => {
            services.moveTransactionTemplate({
                templateType: templateType,
                newDisplayOrders: newDisplayOrders
            }).then(response => {
                const data = response.data;

                if (!data || !data.success || !data.result) {
                    reject({ message: 'Unable to move template' });
                    return;
                }

                if (!isDefined(transactionTemplateListStatesInvalid.value[templateType]) || transactionTemplateListStatesInvalid.value[templateType]) {
                    updateTransactionTemplateListInvalidState(templateType, false);
                }

                resolve(data.result);
            }).catch(error => {
                logger.error('failed to save templates display order', error);

                if (error.response && error.response.data && error.response.data.message) {
                    reject({ error: error.response.data });
                } else if (!error.processed) {
                    reject({ message: 'Unable to move template' });
                } else {
                    reject(error);
                }
            });
        });
    }

    async function setScheduleEnabled({ template, enabled }: { template: TransactionTemplate; enabled: boolean }): Promise<void> {
        if (template.templateType !== TemplateType.Schedule.type) throw new Error('Unable to save template');
        const response = await services.setScheduledTemplateEnabled({ id: template.id, enabled });
        const result = response.data.result;
        if (!response.data.success || !result || result.id !== template.id || typeof result.enabled !== 'boolean') {
            throw new Error('Unable to save template');
        }
        updateTemplateInTransactionTemplateList(template.templateType, TransactionTemplate.ofTemplate(result));
    }

    function hideTemplate({ template, hidden }: { template: TransactionTemplate, hidden: boolean }): Promise<boolean> {
        return new Promise((resolve, reject) => {
            services.hideTransactionTemplate({
                id: template.id,
                templateType: template.templateType,
                hidden: hidden
            }).then(response => {
                const data = response.data;

                if (!data || !data.success || !data.result) {
                    if (hidden) {
                        reject({ message: 'Unable to hide this template' });
                    } else {
                        reject({ message: 'Unable to unhide this template' });
                    }

                    return;
                }

                updateTemplateVisibilityInTransactionTemplateList(template.templateType, {
                    template: template,
                    hidden: hidden
                });

                resolve(true);
            }).catch(error => {
                logger.error('failed to change template visibility', error);

                if (error.response && error.response.data && error.response.data.message) {
                    reject({ error: error.response.data });
                } else if (!error.processed) {
                    if (hidden) {
                        reject({ message: 'Unable to hide this template' });
                    } else {
                        reject({ message: 'Unable to unhide this template' });
                    }
                } else {
                    reject(error);
                }
            });
        });
    }

    function deleteTemplate({ template, beforeResolve }: { template: TransactionTemplate, beforeResolve?: BeforeResolveFunction }): Promise<boolean> {
        return new Promise((resolve, reject) => {
            services.deleteTransactionTemplate({
                id: template.id,
                templateType: template.templateType
            }).then(response => {
                const data = response.data;

                if (!data || !data.success || !data.result) {
                    reject({ message: 'Unable to delete this template' });
                    return;
                }

                if (beforeResolve) {
                    beforeResolve(() => {
                        removeTemplateFromTransactionTemplateList(template.templateType, template);
                    });
                } else {
                    removeTemplateFromTransactionTemplateList(template.templateType, template);
                }

                resolve(data.result);
            }).catch(error => {
                logger.error('failed to delete template', error);

                if (error.response && error.response.data && error.response.data.message) {
                    reject({ error: error.response.data });
                } else if (!error.processed) {
                    reject({ message: 'Unable to delete this template' });
                } else {
                    reject(error);
                }
            });
        });
    }

    return {
        // 状态
        allTransactionTemplates,
        allTransactionTemplatesMap,
        transactionTemplateListStatesInvalid,
        // 计算状态
        allVisibleTemplates,
        allAvailableTemplatesCount,
        allVisibleTemplatesCount,
        // 函数
        updateTransactionTemplateListInvalidState,
        resetTransactionTemplates,
        loadAllTemplates,
        getTemplate,
        saveTemplateContent,
        changeTemplateDisplayOrder,
        updateTemplateDisplayOrders,
        hideTemplate,
        setScheduleEnabled,
        deleteTemplate
    };
});
