/**
 * 预算管理 Store
 * @version 6.22.0
 * @description 管理预算列表、执行详情、周期预计等状态
 */

import { ref, computed } from 'vue';
import { defineStore } from 'pinia';

import { isEquals } from '@/lib/common.ts';
import services from '@/lib/services.ts';
import logger from '@/lib/logger.ts';
import { applyExecutionData } from './budget/execution.ts';

import {
    Budget,
    BudgetType,
    BudgetPeriodType,
    BudgetForecastStrategy,
    type BudgetExecutionResponse,
    type BudgetForecastResponse,
    type BudgetHistoryResponse,
    type BudgetHistoryRequest,
    type BudgetInfoResponse
} from '@/models/budget.ts';

export const useBudgetStore = defineStore('budget', () => {
    // ============================================================================
    // 状态定义
    // ============================================================================

    /** 所有预算列表 */
    const allBudgets = ref<Budget[]>([]);

    /** 预算ID映射表 */
    const allBudgetsMap = ref<Record<string, Budget>>({});

    /** 预算列表状态是否无效（需要重新加载） */
    const budgetListStateInvalid = ref<boolean>(true);

    /** 全局预算失效版本号（供移动端洞察等订阅者在变更后自动清理并刷新） */
    const budgetInvalidationEpoch = ref<number>(0);

    /** 最近一次预算列表加载请求签名 */
    const budgetListRequestSignature = ref<string>('');

    /** 当前执行详情 */
    const currentExecution = ref<BudgetExecutionResponse | null>(null);

    /** 当前周期预计 */
    const currentForecast = ref<BudgetForecastResponse | null>(null);

    /** 当前预算历史 */
    const currentHistory = ref<BudgetHistoryResponse | null>(null);

    /** 当前预算历史对应的请求签名 */
    const currentHistoryRequestSignature = ref<string>('');

    /** 执行详情加载状态 */
    const executionLoading = ref<boolean>(false);

    /** 预计加载状态 */
    const forecastLoading = ref<boolean>(false);

    /** 历史加载状态 */
    const historyLoading = ref<boolean>(false);

    // 登出或写入失效后，旧请求不能重新填充列表。
    let budgetListRequestSeq = 0;
    let sessionVersion = 0;
    /** 最近一次预算历史加载序号，用于丢弃过期响应 */
    let budgetHistoryRequestSeq = 0;
    let budgetExecutionRequestSeq = 0;
    let budgetForecastRequestSeq = 0;

    // ============================================================================
    // 计算属性
    // ============================================================================

    /** 支出类型预算 */
    const expenseBudgets = computed<Budget[]>(() => {
        return allBudgets.value.filter(b => b.type === BudgetType.Expense);
    });

    /** 投资类型预算 */
    const investmentBudgets = computed<Budget[]>(() => {
        return allBudgets.value.filter(b => b.type === BudgetType.Investment);
    });

    /** 启用的预算数量 */
    const enabledBudgetsCount = computed<number>(() => {
        return allBudgets.value.filter(b => b.enabled).length;
    });

    /** 月度预算 */
    const monthlyBudgets = computed<Budget[]>(() => {
        return allBudgets.value.filter(b => b.periodType === BudgetPeriodType.Monthly);
    });

    /** 季度预算 */
    const quarterlyBudgets = computed<Budget[]>(() => {
        return allBudgets.value.filter(b => b.periodType === BudgetPeriodType.Quarterly);
    });

    /** 年度预算 */
    const yearlyBudgets = computed<Budget[]>(() => {
        return allBudgets.value.filter(b => b.periodType === BudgetPeriodType.Yearly);
    });

    // ============================================================================
    // 内部方法
    // ============================================================================

    /**
     * 更新预算列表状态
     */
    function setBudgets(budgets: Budget[]): void {
        allBudgets.value = budgets;

        const budgetsMap: Record<string, Budget> = {};
        for (const budget of budgets) {
            budgetsMap[budget.id] = budget;
        }
        allBudgetsMap.value = budgetsMap;

        budgetListStateInvalid.value = false;
    }

    function buildBudgetListRequestSignature(req: {
        type?: BudgetType,
        periodType?: BudgetPeriodType
    }): string {
        return JSON.stringify({
            type: req.type ?? null,
            periodType: req.periodType ?? null
        });
    }

    function buildBudgetHistoryRequestSignature(req: BudgetHistoryRequest): string {
        return JSON.stringify({
            type: req.type ?? null,
            periodType: req.periodType ?? null,
            year: req.year ?? null,
            month: req.month ?? null,
            quarter: req.quarter ?? null,
            startDate: req.startDate ?? null,
            endDate: req.endDate ?? null,
            categoryId: req.categoryId ?? null,
            accountIds: req.accountIds ?? [],
            tagIds: req.tagIds ?? []
        });
    }

    /**
     * 添加预算到列表
     */
    function addBudgetToList(budget: Budget): void {
        allBudgets.value.push(budget);
        allBudgetsMap.value[budget.id] = budget;
    }

    /**
     * 更新列表中的预算
     */
    function updateBudgetInList(budget: Budget): void {
        const index = allBudgets.value.findIndex(b => b.id === budget.id);
        if (index >= 0) {
            allBudgets.value[index] = budget;
        }
        allBudgetsMap.value[budget.id] = budget;
    }

    /**
     * 从列表中移除预算
     */
    function removeBudgetFromList(budgetId: string): void {
        const index = allBudgets.value.findIndex(b => b.id === budgetId);
        if (index >= 0) {
            allBudgets.value.splice(index, 1);
        }
        delete allBudgetsMap.value[budgetId];
    }

    // ============================================================================
    // 异步操作
    // ============================================================================

    /**
     * 加载所有预算
     */
    function loadAllBudgets({ force = false, type, periodType }: {
        force?: boolean,
        type?: BudgetType,
        periodType?: BudgetPeriodType
    } = {}): Promise<Budget[]> {
        return new Promise((resolve, reject) => {
            const req: any = {};
            if (type !== undefined) {
                req.type = type;
            }
            if (periodType !== undefined) {
                req.periodType = periodType;
            }
            const requestSignature = buildBudgetListRequestSignature(req);

            if (!force && !budgetListStateInvalid.value && budgetListRequestSignature.value === requestSignature) {
                resolve(allBudgets.value);
                return;
            }

            const requestSeq = ++budgetListRequestSeq;
            services.getAllBudgets(req).then(response => {
                const data = response.data;

                if (!data || !data.success || !data.result) {
                    reject({ message: 'Unable to get budget list' });
                    return;
                }

                // 服务层统一包装为 { items: [...] }，需要使用 items 数组
                // 使用类型断言避免TypeScript错误
                const result = data.result as unknown as { items?: BudgetInfoResponse[], [key: string]: unknown };
                const budgetItems = (result.items || []) as BudgetInfoResponse[];
                const budgets = Budget.ofMulti(budgetItems);

                if (requestSeq !== budgetListRequestSeq) {
                    resolve(budgets);
                    return;
                }

                if (force && isEquals(allBudgets.value, budgets)) {
                    budgetListStateInvalid.value = false;
                    budgetListRequestSignature.value = requestSignature;
                    resolve(allBudgets.value);
                    return;
                }

                setBudgets(budgets);
                budgetListRequestSignature.value = requestSignature;
                logger.info(`[BudgetStore] Loaded ${budgets.length} budgets`);
                resolve(budgets);
            }).catch(error => {
                logger.error('[BudgetStore] Failed to load budgets', error);
                reject(error);
            });
        });
    }

    /**
     * 加载预算执行详情
     */
    function loadBudgetExecution({ type, periodType, year, month, quarter, startDate, endDate, accountIds, tagIds }: {
        type?: BudgetType,
        periodType?: BudgetPeriodType,
        year?: number,
        month?: number,
        quarter?: number,
        startDate?: string,
        endDate?: string,
        accountIds?: string[],
        tagIds?: string[]
    } = {}): Promise<BudgetExecutionResponse> {
        const requestSeq = ++budgetExecutionRequestSeq;
        return new Promise((resolve, reject) => {
            executionLoading.value = true;

            const req: any = {};
            if (type !== undefined) req.type = type;
            if (periodType !== undefined) req.periodType = periodType;
            if (year !== undefined) req.year = year;
            if (month !== undefined) req.month = month;
            if (quarter !== undefined) req.quarter = quarter;
            if (startDate !== undefined) req.startDate = startDate;
            if (endDate !== undefined) req.endDate = endDate;
            if (accountIds !== undefined) req.accountIds = [...accountIds];
            if (tagIds !== undefined) req.tagIds = [...tagIds];

            services.getBudgetExecution(req).then(response => {
                const data = response.data;

                if (!data || !data.success || !data.result) {
                    if (requestSeq === budgetExecutionRequestSeq) executionLoading.value = false;
                    reject({ message: 'Unable to get budget execution' });
                    return;
                }

                if (requestSeq === budgetExecutionRequestSeq) {
                    currentExecution.value = data.result;
                    applyExecutionData(allBudgets.value, data.result);
                    executionLoading.value = false;
                }

                logger.info(`[BudgetStore] Loaded execution: ${data.result.categories?.length || 0} categories`);
                resolve(data.result);
            }).catch(error => {
                if (requestSeq === budgetExecutionRequestSeq) executionLoading.value = false;
                logger.error('[BudgetStore] Failed to load execution', error);
                reject(error);
            });
        });
    }

    /**
     * 创建预算历史快照
     */
    function createBudgetHistorySnapshot(req: BudgetHistoryRequest = {}): Promise<any> {
        return new Promise((resolve, reject) => {
            services.createBudgetHistorySnapshot(req).then(response => {
                const data = response.data;

                if (!data || !data.success) {
                    reject({ message: 'Unable to create budget history snapshot' });
                    return;
                }

                logger.info('[BudgetStore] Created budget history snapshot');
                resolve(data.result);
            }).catch(error => {
                logger.error('[BudgetStore] Failed to create budget history snapshot', error);
                reject(error);
            });
        });
    }

    /**
     * 加载预算历史快照
     */
    function loadBudgetHistory(req: BudgetHistoryRequest = {}): Promise<BudgetHistoryResponse> {
        return new Promise((resolve, reject) => {
            const requestSeq = ++budgetHistoryRequestSeq;
            const requestSignature = buildBudgetHistoryRequestSignature(req);

            historyLoading.value = true;

            services.getBudgetHistory(req).then(response => {
                const data = response.data;

                if (!data || !data.success || !data.result) {
                    if (requestSeq === budgetHistoryRequestSeq) {
                        historyLoading.value = false;
                    }
                    reject({ message: 'Unable to get budget history' });
                    return;
                }

                if (requestSeq !== budgetHistoryRequestSeq) {
                    resolve(data.result);
                    return;
                }

                currentHistory.value = data.result;
                currentHistoryRequestSignature.value = requestSignature;
                historyLoading.value = false;

                logger.info(`[BudgetStore] Loaded history: ${data.result.items?.length || 0} items`);
                resolve(data.result);
            }).catch(error => {
                if (requestSeq === budgetHistoryRequestSeq) {
                    historyLoading.value = false;
                }
                logger.error('[BudgetStore] Failed to load history', error);
                reject(error);
            });
        });
    }

    /**
     * 加载周期预计
     */
    function loadBudgetForecast({
        type,
        periodType,
        year,
        month,
        quarter,
        monthsHistory,
        forecastStrategy,
        startDate,
        endDate
    }: {
        type?: BudgetType,
        periodType?: BudgetPeriodType,
        year?: number,
        month?: number,
        quarter?: number,
        monthsHistory?: number,
        forecastStrategy?: BudgetForecastStrategy,
        startDate?: string,
        endDate?: string,
    } = {}): Promise<BudgetForecastResponse> {
        const requestSeq = ++budgetForecastRequestSeq;
        return new Promise((resolve, reject) => {
            forecastLoading.value = true;

            const req: any = {};
            if (type !== undefined) req.type = type;
            if (periodType !== undefined) req.periodType = periodType;
            if (year !== undefined) req.year = year;
            if (month !== undefined) req.month = month;
            if (quarter !== undefined) req.quarter = quarter;
            if (monthsHistory !== undefined) req.monthsHistory = monthsHistory;
            if (forecastStrategy !== undefined) req.forecastStrategy = forecastStrategy;
            if (startDate !== undefined) req.startDate = startDate;
            if (endDate !== undefined) req.endDate = endDate;

            services.getBudgetForecast(req).then(response => {
                const data = response.data;

                if (!data || !data.success || !data.result) {
                    if (requestSeq === budgetForecastRequestSeq) forecastLoading.value = false;
                    reject({ message: 'Unable to get budget forecast' });
                    return;
                }

                if (requestSeq === budgetForecastRequestSeq) {
                    currentForecast.value = data.result;
                    forecastLoading.value = false;
                }

                logger.info(`[BudgetStore] Loaded forecast: ${data.result.forecasts?.length || 0} items`);
                resolve(data.result);
            }).catch(error => {
                if (requestSeq === budgetForecastRequestSeq) forecastLoading.value = false;
                logger.error('[BudgetStore] Failed to load forecast', error);
                reject(error);
            });
        });
    }

    /**
     * 保存预算（创建或更新）
     */
    function saveBudget({ budget }: { budget: Budget }): Promise<Budget> {
        return new Promise((resolve, reject) => {
            const version = sessionVersion;
            const isNew = !budget.id;

            const promise = isNew
                ? services.addBudget(budget.toCreateRequest())
                : services.modifyBudget(budget.toModifyRequest());

            promise.then(response => {
                const data = response.data;

                if (!data || !data.success || !data.result) {
                    reject({ message: isNew ? 'Unable to add budget' : 'Unable to update budget' });
                    return;
                }

                const savedBudget = Budget.of(data.result);

                if (version !== sessionVersion) {
                    resolve(savedBudget);
                    return;
                }

                if (isNew) {
                    addBudgetToList(savedBudget);
                } else {
                    updateBudgetInList(savedBudget);
                }
                invalidateBudgetList();

                logger.info(`[BudgetStore] ${isNew ? 'Added' : 'Updated'} budget: ${savedBudget.id}`);
                resolve(savedBudget);
            }).catch(error => {
                logger.error(`[BudgetStore] Failed to ${isNew ? 'add' : 'update'} budget`, error);
                reject(error);
            });
        });
    }

    /**
     * 删除预算
     */
    function deleteBudget({ budgetId, beforeResolve }: {
        budgetId: string,
        beforeResolve?: () => void
    }): Promise<boolean> {
        return new Promise((resolve, reject) => {
            const version = sessionVersion;
            services.deleteBudget({ id: budgetId }).then(response => {
                const data = response.data;

                if (!data || !data.success) {
                    reject({ message: 'Unable to delete budget' });
                    return;
                }

                if (version !== sessionVersion) {
                    resolve(true);
                    return;
                }

                const rawDeletedIds = (data as { deleted_ids?: Array<number | string> }).deleted_ids;
                const deletedIds = Array.isArray(rawDeletedIds) && rawDeletedIds.length > 0
                    ? rawDeletedIds.map(id => String(id))
                    : [budgetId];

                if (beforeResolve) {
                    beforeResolve();
                }

                for (const id of deletedIds) {
                    removeBudgetFromList(id);
                }
                invalidateBudgetList();
                logger.info(`[BudgetStore] Deleted budget: ${budgetId} (removed: ${deletedIds.join(', ')})`);
                resolve(true);
            }).catch(error => {
                logger.error('[BudgetStore] Failed to delete budget', error);
                reject(error);
            });
        });
    }

    /**
     * 导出预算
     */
    function exportBudgets(): Promise<any> {
        return new Promise((resolve, reject) => {
            services.exportBudgets().then(response => {
                const data = response.data;

                if (!data || !data.success || !data.result) {
                    reject({ message: 'Unable to export budgets' });
                    return;
                }

                logger.info(`[BudgetStore] Exported ${data.result.budgets?.length || 0} budgets`);
                resolve(data.result);
            }).catch(error => {
                logger.error('[BudgetStore] Failed to export budgets', error);
                reject(error);
            });
        });
    }

    /**
     * 导入预算
     */
    function importBudgets({ budgets, overwriteExisting = false }: {
        budgets: any[],
        overwriteExisting?: boolean
    }): Promise<any> {
        return new Promise((resolve, reject) => {
            const version = sessionVersion;
            services.importBudgets({ budgets, overwriteExisting }).then(response => {
                const data = response.data;

                if (!data || !data.success || !data.result) {
                    reject({ message: 'Unable to import budgets' });
                    return;
                }

                if (version === sessionVersion) {
                    invalidateBudgetList();
                }

                logger.info(`[BudgetStore] Imported: ${data.result.importedCount} added, ${data.result.updatedCount} updated`);
                resolve(data.result);
            }).catch(error => {
                logger.error('[BudgetStore] Failed to import budgets', error);
                reject(error);
            });
        });
    }

    /**
     * 使预算列表状态无效
     */
    function invalidateBudgetList(): void {
        budgetListRequestSeq += 1;
        budgetExecutionRequestSeq += 1;
        budgetForecastRequestSeq += 1;
        budgetHistoryRequestSeq += 1;
        budgetListStateInvalid.value = true;
        budgetListRequestSignature.value = '';
        currentHistoryRequestSignature.value = '';
        executionLoading.value = false;
        forecastLoading.value = false;
        historyLoading.value = false;
        budgetInvalidationEpoch.value += 1;
    }

    /**
     * 清空所有状态
     */
    function resetBudgets(): void {
        sessionVersion += 1;
        allBudgets.value = [];
        allBudgetsMap.value = {};
        currentExecution.value = null;
        currentForecast.value = null;
        currentHistory.value = null;
        invalidateBudgetList();
    }

    // ============================================================================
    // 导出
    // ============================================================================

    return {
        // 状态
        allBudgets,
        allBudgetsMap,
        budgetListStateInvalid,
        budgetInvalidationEpoch,
        currentExecution,
        currentForecast,
        currentHistory,
        currentHistoryRequestSignature,
        executionLoading,
        forecastLoading,
        historyLoading,

        // 计算属性
        expenseBudgets,
        investmentBudgets,
        enabledBudgetsCount,
        monthlyBudgets,
        quarterlyBudgets,
        yearlyBudgets,

        // 方法
        loadAllBudgets,
        loadBudgetExecution,
        loadBudgetForecast,
        createBudgetHistorySnapshot,
        loadBudgetHistory,
        saveBudget,
        deleteBudget,
        exportBudgets,
        importBudgets,
        invalidateBudgetList,
        resetBudgets,
        resetBudgetData: resetBudgets
    };
});
