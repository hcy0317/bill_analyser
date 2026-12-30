<template>
    <v-row class="match-height account-recognition-rule-panel">
        <v-col cols="12">
            <v-card
                :variant="props.embedded || props.hideHeader ? 'flat' : undefined"
                class="finance-workspace-panel"
                :class="{ 'account-rule-panel--embedded': props.embedded || props.hideHeader }"
            >
                <v-card-title v-if="!props.hideHeader" class="d-flex align-center">
                    <v-icon :icon="mdiBookAccountOutline" class="me-2" />
                    <span>{{ title || tt('Account Recognition Rules') }}</span>
                    <v-spacer />
                    <v-btn color="default" variant="outlined" :disabled="loading" @click="fetchAll">
                        <v-icon start :icon="mdiRefresh" />
                        {{ tt('Refresh') }}
                    </v-btn>
                </v-card-title>

                <v-progress-linear v-if="loading" indeterminate color="primary" />

                <div v-if="error" role="alert" class="finance-notice finance-notice--error mb-4">
                    <span>{{ error }}</span>
                    <v-btn variant="text" size="small" @click="error = null">
                        {{ tt('Close') }}
                    </v-btn>
                </div>

                <Teleport defer :disabled="!hasHeaderActionsTarget" :to="headerActionsTarget">
                    <div
                        class="account-rule-table-toolbar d-flex flex-column flex-lg-row align-lg-center ga-3"
                        :class="{
                            'account-rule-table-toolbar--local pa-4': !hasHeaderActionsTarget,
                            'account-rule-table-toolbar--external': hasHeaderActionsTarget,
                        }"
                    >
                        <div class="account-rule-section-actions d-flex align-center flex-wrap ga-2">
                            <div v-if="!hasHeaderActionsTarget" class="account-rule-section-title d-flex align-center ga-2">
                                <span class="font-weight-medium">{{ tt('Account Recognition Rules') }}</span>
                                <v-chip size="x-small" variant="tonal" class="finance-tabular">{{ accountRules.length }}</v-chip>
                            </div>
                            <v-btn
                                color="default"
                                variant="outlined"
                                :disabled="loading || accountOptions.length === 0"
                                @click="openCreateDialog"
                            >
                                <v-icon start :icon="mdiPlus" />
                                {{ tt('Add Rule') }}
                            </v-btn>
                            <settings-json-import-export-button
                                v-if="props.showSettingsBundleControls"
                                section-key="accountRecognitionRules"
                                filename-prefix="account-recognition-rules"
                                :disabled="loading"
                                @imported="fetchAll"
                            />
                            <v-btn
                                color="default"
                                variant="text"
                                density="compact"
                                size="32"
                                :icon="true"
                                :loading="loading"
                                :disabled="loading"
                                @click="fetchAll"
                            >
                                <template #loader>
                                    <v-progress-circular indeterminate size="18" />
                                </template>
                                <v-icon :icon="mdiRefresh" size="20" />
                                <v-tooltip activator="parent">{{ tt('Refresh') }}</v-tooltip>
                            </v-btn>
                        </div>
                    </div>
                </Teleport>

                <div
                    v-if="accountRules.length > 0"
                    data-testid="account-rule-filter-bar"
                    class="finance-subbar account-rule-filter-bar"
                >
                    <div class="finance-subbar__group account-rule-search-group">
                        <v-text-field
                            v-model="searchKeyword"
                            class="account-rule-search-field"
                            density="compact"
                            variant="outlined"
                            hide-details
                            clearable
                            :prepend-inner-icon="mdiMagnify"
                            :placeholder="tt('Search')"
                            :aria-label="tt('Search')"
                            @click:clear="clearAccountRuleFilter"
                        />
                        <v-chip
                            v-if="hasAccountRuleFilter"
                            size="small"
                            color="primary"
                            variant="tonal"
                            class="finance-tabular"
                        >
                            {{ filteredAccountRules.length }} / {{ accountRules.length }}
                        </v-chip>
                    </div>
                    <div class="finance-subbar__group">
                        <v-btn
                            v-if="hasAccountRuleFilter"
                            size="small"
                            variant="text"
                            color="primary"
                            @click="clearAccountRuleFilter"
                        >
                            {{ tt('Clear All Filters') }}
                        </v-btn>
                        <v-btn
                            v-if="accountRuleGroups.length > 1 && !hasAccountRuleFilter"
                            size="small"
                            variant="text"
                            color="default"
                            data-testid="account-rule-toggle-all-groups"
                            @click="toggleAllCategoryGroups"
                        >
                            <v-icon start size="16" :icon="allCategoryGroupsExpanded ? mdiChevronDown : mdiChevronRight" />
                            {{ allCategoryGroupsExpanded ? tt('Collapse All') : tt('Expand All') }}
                        </v-btn>
                    </div>
                </div>

                <v-table class="account-rule-table table-striped" density="compact" hover>
                    <thead>
                    <tr>
                        <th class="account-rule-column-account">
                            <div class="account-rule-header-cell">{{ tt('Account') }}</div>
                        </th>
                        <th class="account-rule-column-expression">
                            <div class="account-rule-header-cell">{{ tt('Rule Matching Expression') }}</div>
                        </th>
                    </tr>
                    </thead>
                    <tbody v-if="loading && accountRuleGroups.length === 0">
                    <tr class="no-hover account-rule-empty-row">
                        <td :colspan="accountRuleTableColumnCount" class="account-rule-empty-cell">
                            <div class="finance-empty-stage finance-empty-stage--table" role="status" aria-live="polite">
                                <v-progress-circular indeterminate color="primary" size="28" width="3" class="finance-empty-stage__icon" />
                                <div class="finance-empty-stage__title">{{ tt('Loading') }}</div>
                            </div>
                        </td>
                    </tr>
                    </tbody>
                    <tbody v-else-if="accountRuleGroups.length > 0">
                    <template v-for="categoryGroup in accountRuleGroups" :key="categoryGroup.key">
                        <tr
                            class="account-rule-category-row account-rule-category-group-row"
                            role="button"
                            tabindex="0"
                            :aria-expanded="isCategoryExpanded(categoryGroup.key)"
                            @click="toggleCategoryGroup(categoryGroup.key)"
                            @keydown.enter.prevent="toggleCategoryGroup(categoryGroup.key)"
                            @keydown.space.prevent="toggleCategoryGroup(categoryGroup.key)"
                        >
                            <td :colspan="accountRuleTableColumnCount">
                                <div class="account-rule-category-header">
                                    <v-btn
                                        icon
                                        variant="text"
                                        size="x-small"
                                        @click.stop="toggleCategoryGroup(categoryGroup.key)"
                                    >
                                        <v-icon :icon="isCategoryExpanded(categoryGroup.key) ? mdiChevronDown : mdiChevronRight" />
                                    </v-btn>
                                    <ItemIcon
                                        icon-type="account"
                                        size="22px"
                                        :icon-id="categoryGroup.categoryIcon"
                                        :color="categoryGroup.categoryColor"
                                    />
                                    <span class="font-weight-medium">{{ categoryGroup.categoryName }}</span>
                                    <v-chip size="x-small" variant="tonal" class="finance-tabular">{{ categoryGroup.ruleCount }}</v-chip>
                                </div>
                            </td>
                        </tr>
                        <tr
                            v-for="accountGroup in categoryGroup.accounts"
                            v-show="isCategoryExpanded(categoryGroup.key)"
                            :key="accountGroup.key"
                        >
                            <td class="account-rule-column-account">
                                <div class="account-rule-account-cell" :title="accountGroup.displayName">
                                    <ItemIcon
                                        icon-type="account"
                                        size="24px"
                                        :icon-id="accountGroup.icon"
                                        :color="accountGroup.color"
                                    />
                                    <div class="account-rule-account-text">
                                        <span class="text-truncate">{{ accountGroup.accountName }}</span>
                                        <span v-if="accountGroup.parentAccountName" class="text-caption text-medium-emphasis text-truncate">
                                            {{ accountGroup.parentAccountName }}
                                        </span>
                                    </div>
                                </div>
                            </td>
                            <td class="account-rule-column-expression">
                                <div
                                    v-for="rule in accountGroup.rules"
                                    :key="rule.id"
                                    class="account-rule-expression-item account-rule-target-expression-line"
                                >
                                    <div class="account-rule-expression-main">
                                        <rule-expression-display
                                            :rule-id="rule.id"
                                            :groups="getRuleExpressionGroups(rule)"
                                            :expanded-clause-keys="expandedExpressionClauseKeys"
                                            :max-collapsed-terms="4"
                                            @update:expanded-clause-keys="expandedExpressionClauseKeys = $event"
                                        />
                                    </div>
                                    <div class="account-rule-expression-actions">
                                        <div class="d-inline-flex" @click.stop>
                                            <v-switch
                                                :model-value="rule.enabled"
                                                density="compact"
                                                hide-details
                                                color="success"
                                                :disabled="isRuleToggling(rule.id)"
                                                @update:model-value="toggleEnabled(rule, $event)"
                                            />
                                        </div>
                                        <v-tooltip :text="tt('Move Up')" location="top">
                                            <template #activator="{ props }">
                                                <v-btn
                                                    v-bind="props"
                                                    icon
                                                    variant="text"
                                                    size="small"
                                                    :disabled="getOrderedRuleIndex(rule) === 0 || reordering"
                                                    @click="moveRule(rule, -1)"
                                                >
                                                    <v-icon :icon="mdiArrowUp" size="small" />
                                                </v-btn>
                                            </template>
                                        </v-tooltip>
                                        <v-tooltip :text="tt('Move Down')" location="top">
                                            <template #activator="{ props }">
                                                <v-btn
                                                    v-bind="props"
                                                    icon
                                                    variant="text"
                                                    size="small"
                                                    :disabled="getOrderedRuleIndex(rule) >= orderedAccountRules.length - 1 || reordering"
                                                    @click="moveRule(rule, 1)"
                                                >
                                                    <v-icon :icon="mdiArrowDown" size="small" />
                                                </v-btn>
                                            </template>
                                        </v-tooltip>
                                        <v-tooltip :text="tt('Test')" location="top">
                                            <template #activator="{ props }">
                                                <v-btn
                                                    v-bind="props"
                                                    icon
                                                    variant="text"
                                                    size="small"
                                                    color="success"
                                                    @click="openTestDialog(rule)"
                                                >
                                                    <v-icon :icon="mdiTestTube" size="small" />
                                                </v-btn>
                                            </template>
                                        </v-tooltip>
                                        <v-tooltip :text="tt('Edit')" location="top">
                                            <template #activator="{ props }">
                                                <v-btn
                                                    v-bind="props"
                                                    icon
                                                    variant="text"
                                                    size="small"
                                                    @click="openEditDialog(rule)"
                                                >
                                                    <v-icon :icon="mdiPencilOutline" size="small" />
                                                </v-btn>
                                            </template>
                                        </v-tooltip>
                                        <v-tooltip :text="tt('Delete')" location="top">
                                            <template #activator="{ props }">
                                                <v-btn
                                                    v-bind="props"
                                                    icon
                                                    variant="text"
                                                    size="small"
                                                    color="error"
                                                    @click="confirmDelete(rule)"
                                                >
                                                    <v-icon :icon="mdiDeleteOutline" size="small" />
                                                </v-btn>
                                            </template>
                                        </v-tooltip>
                                    </div>
                                </div>
                            </td>
                        </tr>
                    </template>
                    </tbody>
                    <tbody v-else>
                    <tr class="no-hover account-rule-empty-row">
                        <td :colspan="accountRuleTableColumnCount" class="account-rule-empty-cell">
                            <div v-if="hasAccountRuleFilter" class="finance-empty-stage finance-empty-stage--table">
                                <v-icon :icon="mdiMagnify" size="36" class="finance-empty-stage__icon" aria-hidden="true" />
                                <div class="finance-empty-stage__title">{{ tt('No results') }}</div>
                                <div class="finance-empty-stage__actions">
                                    <v-btn
                                        size="small"
                                        variant="outlined"
                                        color="default"
                                        @click="clearAccountRuleFilter"
                                    >
                                        {{ tt('Clear All Filters') }}
                                    </v-btn>
                                </div>
                            </div>
                            <div v-else class="finance-empty-stage finance-empty-stage--table">
                                <v-icon :icon="mdiBookAccountOutline" size="36" class="finance-empty-stage__icon" aria-hidden="true" />
                                <div class="finance-empty-stage__title">{{ tt('No account rules') }}</div>
                                <div class="finance-empty-stage__actions">
                                    <v-btn
                                        size="small"
                                        variant="outlined"
                                        color="default"
                                        :disabled="loading || accountOptions.length === 0"
                                        @click="openCreateDialog"
                                    >
                                        <v-icon start :icon="mdiPlus" />
                                        {{ tt('Add Rule') }}
                                    </v-btn>
                                </div>
                            </div>
                        </td>
                    </tr>
                    </tbody>
                </v-table>
            </v-card>
        </v-col>
    </v-row>

    <account-rule-dialogs
        v-model:show-edit-dialog="showEditDialog"
        v-model:show-test-dialog="showTestDialog"
        v-model:show-delete-dialog="showDeleteDialog"
        v-model:rule-form="ruleForm"
        v-model:rule-builder-model="ruleBuilderModel"
        v-model:test-context="testContext"
        :editing-rule="editingRule"
        :account-options="accountOptions"
        :auto-rule-name="autoRuleName"
        :saving="saving"
        :is-account-locked="isAccountLocked"
        :test-rule-name="testRuleName"
        :test-result="testResult"
        :testing="testing"
        :deleting-rule="deletingRule"
        :deleting="deleting"
        @save="saveRule"
        @run-test="runTest"
        @delete="doDelete"
    />

    <snack-bar ref="snackbar" />
</template>

<script setup lang="ts">
import { computed, onMounted, ref, useTemplateRef, watch } from 'vue';
import {
    mdiArrowDown,
    mdiArrowUp,
    mdiBookAccountOutline,
    mdiChevronDown,
    mdiChevronRight,
    mdiDeleteOutline,
    mdiMagnify,
    mdiPencilOutline,
    mdiPlus,
    mdiRefresh,
    mdiTestTube,
} from '@mdi/js';

import { buildAccountRuleEditPatch, createAccountRuleEditDraft } from '@/components/common/accountRuleEditing.ts';
import ItemIcon from '@/components/desktop/ItemIcon.vue';
import SettingsJsonImportExportButton from '@/components/desktop/SettingsJsonImportExportButton.vue';
import SnackBar from '@/components/desktop/SnackBar.vue';
import services from '@/lib/services.ts';
import { useI18n } from '@/locales/helpers.ts';
import type { Account } from '@/models/account.ts';
import {
    buildAccountRuleGroups,
    buildAccountRulePayload,
    filterAccountRules,
    buildAccountRuleTestContext,
    createDefaultAccountRuleForm,
    createDefaultAccountRuleTestForm,
    hasAccountRuleTestContextInput,
    normalizeAccountRuleItem,
    type AccountRuleForm,
    type AccountRuleItem,
    type AccountRuleTestForm,
    type AccountRuleTestResult,
} from '@/models/account_rule.ts';
import { useAccountsStore } from '@/stores/account.ts';
import RuleExpressionDisplay from './RuleExpressionDisplay.vue';
import AccountRuleDialogs from './AccountRuleDialogs.vue';
import {
    buildRuleExpressionDisplayGroups,
    type RuleExpressionDisplayGroup,
} from './ruleExpressionDisplay.ts';

interface AccountRuleAccountOption {
    id: string;
    name: string;
    icon: string;
    color: string;
}

const props = withDefaults(defineProps<{
    accountId?: number | null;
    title?: string;
    hideHeader?: boolean;
    headerActionsTarget?: string;
    showSettingsBundleControls?: boolean;
    embedded?: boolean;
}>(), {
    accountId: null,
    title: '',
    hideHeader: false,
    headerActionsTarget: '',
    showSettingsBundleControls: true,
    embedded: false,
});

const { tt } = useI18n();
const accountsStore = useAccountsStore();
type SnackBarType = InstanceType<typeof SnackBar>;

const loading = ref(false);
const saving = ref(false);
const deleting = ref(false);
const testing = ref(false);
const reordering = ref(false);
const error = ref<string | null>(null);
const accountRules = ref<AccountRuleItem[]>([]);
const togglingRuleIds = ref<number[]>([]);
const expandedExpressionClauseKeys = ref<string[]>([]);
const expandedCategoryKeys = ref<string[]>([]);
const knownCategoryKeys = ref<string[]>([]);
const searchCollapsedCategoryKeys = ref<string[]>([]);
const searchKeyword = ref('');
const showEditDialog = ref(false);
const editingRule = ref<AccountRuleItem | null>(null);
const editBaseline = ref<Readonly<AccountRuleForm> | null>(null);
const editingRuleId = ref<number | null>(null);
const ruleForm = ref<AccountRuleForm>(createDefaultAccountRuleForm(props.accountId));
const showTestDialog = ref(false);
const testRuleId = ref<number>(0);
const testRuleName = ref('');
const testContext = ref<AccountRuleTestForm>(createDefaultAccountRuleTestForm());
const testResult = ref<AccountRuleTestResult | null>(null);
const showDeleteDialog = ref(false);
const deletingRule = ref<AccountRuleItem | null>(null);
const snackbar = useTemplateRef<SnackBarType>('snackbar');
const accountRuleTableColumnCount = 2;

const title = computed(() => props.title);
const hasHeaderActionsTarget = computed(() => Boolean(props.headerActionsTarget));
const headerActionsTarget = computed(() => props.headerActionsTarget || 'body');
const isAccountLocked = computed(() => props.accountId !== null && props.accountId !== undefined);
const allAccounts = computed<Account[]>(() => accountsStore.allMixedPlainAccounts as Account[]);
const accountOptions = computed<AccountRuleAccountOption[]>(() => allAccounts.value.map(account => ({
    id: String(account.id),
    name: account.name,
    icon: account.icon,
    color: account.color,
})));
const orderedAccountRules = computed<AccountRuleItem[]>(() => (
    [...accountRules.value].sort((firstRule, secondRule) => (
        firstRule.priority - secondRule.priority
        || firstRule.accountId - secondRule.accountId
        || firstRule.id - secondRule.id
    ))
));
const orderedRulePositions = computed(() => {
    const positions = new Map<number, number>();
    for (const [index, rule] of orderedAccountRules.value.entries()) {
        if (!positions.has(rule.id)) {
            positions.set(rule.id, index);
        }
    }
    return positions;
});
const hasAccountRuleFilter = computed(() => searchKeyword.value.trim().length > 0);
const allAccountRuleGroups = computed(() => buildAccountRuleGroups(accountRules.value, allAccounts.value, tt));
const filteredAccountRules = computed(() => filterAccountRules(accountRules.value, allAccounts.value, searchKeyword.value));
const accountRuleGroups = computed(() => (
    hasAccountRuleFilter.value
        ? buildAccountRuleGroups(filteredAccountRules.value, allAccounts.value, tt)
        : allAccountRuleGroups.value
));
const allCategoryGroupsExpanded = computed(() => (
    accountRuleGroups.value.length > 0
    && accountRuleGroups.value.every(group => isCategoryExpanded(group.key))
));
const selectedAccountOption = computed(() => accountOptions.value.find(option => option.id === ruleForm.value.accountId) ?? null);
const autoRuleName = computed(() => `${selectedAccountOption.value?.name || tt('Account')} · ${tt('Account Rule')}`);
const ruleBuilderModel = computed({
    get: () => ({
        priority: ruleForm.value.priority,
        ruleExpression: ruleForm.value.ruleExpression,
        regexEnabled: ruleForm.value.regexEnabled,
        enabled: ruleForm.value.enabled,
    }),
    set: (value: {
        priority: number;
        ruleExpression: string;
        regexEnabled: boolean;
        enabled: boolean;
    }) => {
        ruleForm.value = {
            ...ruleForm.value,
            priority: value.priority,
            ruleExpression: value.ruleExpression,
            regexEnabled: value.regexEnabled,
            enabled: value.enabled,
        };
    },
});

function getOrderedRuleIndex(rule: AccountRuleItem): number {
    return orderedRulePositions.value.get(rule.id) ?? -1;
}

function isCategoryExpanded(key: string): boolean {
    if (hasAccountRuleFilter.value) {
        return !searchCollapsedCategoryKeys.value.includes(key);
    }

    return expandedCategoryKeys.value.includes(key);
}

function toggleCategoryGroup(key: string): void {
    if (hasAccountRuleFilter.value) {
        searchCollapsedCategoryKeys.value = searchCollapsedCategoryKeys.value.includes(key)
            ? searchCollapsedCategoryKeys.value.filter(item => item !== key)
            : [...searchCollapsedCategoryKeys.value, key];
        return;
    }

    expandedCategoryKeys.value = expandedCategoryKeys.value.includes(key)
        ? expandedCategoryKeys.value.filter(item => item !== key)
        : [...expandedCategoryKeys.value, key];
}

function toggleAllCategoryGroups(): void {
    if (hasAccountRuleFilter.value) {
        searchCollapsedCategoryKeys.value = allCategoryGroupsExpanded.value
            ? accountRuleGroups.value.map(group => group.key)
            : [];
        return;
    }

    expandedCategoryKeys.value = allCategoryGroupsExpanded.value
        ? []
        : allAccountRuleGroups.value.map(group => group.key);
}

function clearAccountRuleFilter(): void {
    searchKeyword.value = '';
}

function getRuleExpressionGroups(rule: AccountRuleItem): RuleExpressionDisplayGroup[] {
    return buildRuleExpressionDisplayGroups(rule.ruleExpression, {
        empty: tt('Empty'),
        raw: tt('Raw'),
    });
}

/**
 * 校验账户规则 API envelope，避免后续流程在失败响应上继续更新本地状态。
 */
function requireApiSuccess<T>(response: { data?: { success?: boolean; result: T } }, fallback: string): T {
    if (response.data?.success) {
        return response.data.result;
    }

    throw new Error(fallback);
}

function getRequestErrorMessage(err: unknown, fallback: string): string {
    if (err instanceof Error && err.message) {
        return tt(err.message);
    }

    return fallback;
}

function showSuccessMessage(message: string, options?: Record<string, unknown>): void {
    snackbar.value?.showMessage(message, options);
}

function isRuleToggling(ruleId: number): boolean {
    return togglingRuleIds.value.includes(ruleId);
}

function setRuleToggling(ruleId: number, enabled: boolean): void {
    togglingRuleIds.value = enabled
        ? [...new Set([...togglingRuleIds.value, ruleId])]
        : togglingRuleIds.value.filter(item => item !== ruleId);
}

function openCreateDialog(): void {
    editingRule.value = null;
    editingRuleId.value = null;
    editBaseline.value = null;
    ruleForm.value = createDefaultAccountRuleForm(props.accountId ?? accountOptions.value[0]?.id ?? '');
    showEditDialog.value = true;
}

function openEditDialog(item: AccountRuleItem): void {
    const { form, baseline } = createAccountRuleEditDraft(item);
    editingRule.value = item;
    editingRuleId.value = item.id;
    editBaseline.value = baseline;
    ruleForm.value = form;
    showEditDialog.value = true;
}

function confirmDelete(item: AccountRuleItem): void {
    deletingRule.value = item;
    showDeleteDialog.value = true;
}

/**
 * 保存账户识别规则创建/编辑表单，成功后刷新账户规则列表。
 */
async function saveRule(): Promise<void> {
    if (saving.value) {
        return;
    }

    saving.value = true;
    error.value = null;
    try {
        if (editingRule.value || editingRuleId.value !== null) {
            if (editingRuleId.value === null || !editBaseline.value) {
                throw new Error(tt('Failed to save rule'));
            }
            const patch = buildAccountRuleEditPatch(ruleForm.value, editBaseline.value, autoRuleName.value);
            if (patch === null) {
                showEditDialog.value = false;
                return;
            }
            requireApiSuccess(
                await services.updateAccountRule(editingRuleId.value, patch),
                tt('Failed to save rule')
            );
            showSuccessMessage('Rule updated');
        } else {
            requireApiSuccess(
                await services.createAccountRule(buildAccountRulePayload(ruleForm.value, autoRuleName.value)),
                tt('Failed to save rule')
            );
            showSuccessMessage('Rule created');
        }
        showEditDialog.value = false;
        await fetchAccountRules();
    } catch (err: unknown) {
        error.value = getRequestErrorMessage(err, tt('Failed to save rule'));
    } finally {
        saving.value = false;
    }
}

/**
 * 乐观切换账户识别规则启用状态；服务端失败时恢复切换前规则列表。
 */
async function toggleEnabled(item: AccountRuleItem, nextEnabled: unknown): Promise<void> {
    if (isRuleToggling(item.id)) {
        return;
    }

    const normalizedNextEnabled = !!nextEnabled;
    if (normalizedNextEnabled === item.enabled) {
        return;
    }

    const previousRules = accountRules.value;
    error.value = null;
    setRuleToggling(item.id, true);
    accountRules.value = accountRules.value.map(rule => rule.id === item.id
        ? { ...rule, enabled: normalizedNextEnabled }
        : rule
    );
    try {
        requireApiSuccess(
            await services.updateAccountRule(item.id, { enabled: normalizedNextEnabled }),
            tt('Failed to toggle rule')
        );
        await fetchAccountRules();
    } catch (err: unknown) {
        accountRules.value = previousRules;
        error.value = getRequestErrorMessage(err, tt('Failed to toggle rule'));
    } finally {
        setRuleToggling(item.id, false);
    }
}

/**
 * 调整账户识别规则优先级顺序，并把完整排序提交给后端。
 */
async function moveRule(item: AccountRuleItem, direction: -1 | 1): Promise<void> {
    const currentIndex = getOrderedRuleIndex(item);
    const targetIndex = currentIndex + direction;
    if (currentIndex < 0 || targetIndex < 0 || targetIndex >= orderedAccountRules.value.length) {
        return;
    }

    const nextRules = [...orderedAccountRules.value];
    const [movedRule] = nextRules.splice(currentIndex, 1);
    if (!movedRule) {
        return;
    }
    nextRules.splice(targetIndex, 0, movedRule);

    reordering.value = true;
    error.value = null;
    try {
        requireApiSuccess(
            await services.reorderAccountRules(nextRules.map(rule => rule.id)),
            tt('Failed to reorder rules')
        );
        await fetchAccountRules();
    } catch (err: unknown) {
        error.value = getRequestErrorMessage(err, tt('Failed to reorder rules'));
    } finally {
        reordering.value = false;
    }
}

/**
 * 删除当前确认弹窗中的账户识别规则，成功后刷新规则列表。
 */
async function doDelete(): Promise<void> {
    if (!deletingRule.value) {
        return;
    }

    deleting.value = true;
    error.value = null;
    try {
        requireApiSuccess(
            await services.deleteAccountRule(deletingRule.value.id),
            tt('Failed to delete rule')
        );
        showDeleteDialog.value = false;
        showSuccessMessage('Rule deleted');
        await fetchAccountRules();
    } catch (err: unknown) {
        error.value = getRequestErrorMessage(err, tt('Failed to delete rule'));
    } finally {
        deleting.value = false;
    }
}

function openTestDialog(item: AccountRuleItem): void {
    testRuleId.value = item.id;
    testRuleName.value = item.name || item.accountName || tt('Account');
    testContext.value = createDefaultAccountRuleTestForm();
    testResult.value = null;
    showTestDialog.value = true;
}

/**
 * 使用当前输入文本构造测试上下文并调用只读账户规则测试端点。
 */
async function runTest(): Promise<void> {
    if (!hasAccountRuleTestContextInput(testContext.value)) {
        return;
    }

    testing.value = true;
    error.value = null;
    try {
        const result = requireApiSuccess<AccountRuleTestResult>(
            await services.testAccountRule(
                testRuleId.value,
                buildAccountRuleTestContext(testContext.value)
            ),
            tt('Test failed')
        );
        testResult.value = { ...result, matched: !!result?.matched };
    } catch (err: unknown) {
        testResult.value = null;
        error.value = getRequestErrorMessage(err, tt('Test failed'));
    } finally {
        testing.value = false;
    }
}

/**
 * 加载账户识别规则列表并归一前端展示模型。
 */
async function fetchAccountRules(): Promise<void> {
    try {
        const result = requireApiSuccess<Record<string, unknown>[]>(
            await services.getAccountRules(props.accountId ?? undefined),
            tt('Failed to load account rules')
        );
        accountRules.value = (result ?? []).map(item => normalizeAccountRuleItem(item));
    } catch (err: unknown) {
        error.value = getRequestErrorMessage(err, tt('Failed to load account rules'));
    }
}

/**
 * 同步加载账户下拉数据与账户规则列表，作为面板初始化入口。
 */
async function fetchAll(): Promise<void> {
    loading.value = true;
    error.value = null;
    try {
        await Promise.all([
            accountsStore.loadAllAccounts({ force: false }),
            fetchAccountRules(),
        ]);
    } finally {
        loading.value = false;
    }
}

watch(
    () => props.accountId,
    () => {
        if (showEditDialog.value && isAccountLocked.value && editingRuleId.value === null) {
            ruleForm.value.accountId = props.accountId ? String(props.accountId) : '';
        }
        void fetchAccountRules();
    }
);

watch(
    allAccountRuleGroups,
    (groups) => {
        const nextKeys = groups.map(group => group.key);
        const previousKnownKeys = new Set(knownCategoryKeys.value);
        const previousExpandedKeys = new Set(expandedCategoryKeys.value);
        expandedCategoryKeys.value = nextKeys.filter(
            key => !previousKnownKeys.has(key) || previousExpandedKeys.has(key)
        );
        knownCategoryKeys.value = nextKeys;
    },
    { immediate: true }
);

watch(
    () => searchKeyword.value.trim(),
    () => {
        searchCollapsedCategoryKeys.value = [];
    }
);

onMounted(() => fetchAll());

defineExpose({
    refresh: fetchAll,
});
</script>

<style scoped>
.account-rule-panel--embedded {
    background: transparent;
}

.account-rule-section-actions {
    flex: 0 0 auto;
}

.account-recognition-rule-panel,
.account-recognition-rule-panel :deep(.v-col) {
    min-width: 0;
    max-width: 100%;
}

.account-rule-table-toolbar--external {
    padding: 0;
}

.account-rule-table-toolbar--external .account-rule-section-actions {
    min-height: 32px;
}

.account-rule-section-title {
    min-height: 38px;
}

.account-rule-search-group {
    flex: 1 1 240px;
    min-width: 0;
}

.account-rule-search-field {
    max-width: 320px;
    min-width: 180px;
    flex: 1 1 220px;
}

.account-rule-table {
    table-layout: fixed;
}

.account-rule-table :deep(.v-table__wrapper) {
    max-width: 100%;
    overflow-x: auto;
}

.account-rule-table :deep(th),
.account-rule-table :deep(td) {
    vertical-align: middle;
}

.account-rule-table :deep(table) {
    width: 100%;
}

.account-rule-table :deep(th) {
    border-bottom: 1px solid rgba(var(--v-border-color), var(--v-border-opacity)) !important;
    white-space: nowrap;
    text-align: center;
    padding-block: 10px;
    text-transform: none;
}

.account-rule-header-cell {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-height: 32px;
    width: 100%;
}

.account-rule-column-account {
    width: clamp(168px, 26%, 240px);
}

.account-rule-column-expression {
    min-width: 240px;
}

.account-rule-category-group-row {
    background: rgba(var(--v-theme-on-surface), 0.022);
    cursor: pointer;
    font-size: 0.9375rem;
}

.account-rule-category-group-row td {
    padding-block: 12px;
}

.account-rule-category-group-row:hover {
    background: rgba(var(--v-theme-on-surface), 0.045);
}

.account-rule-category-header {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 32px;
}

.account-rule-account-cell {
    display: flex;
    align-items: center;
    min-width: 0;
}

.account-rule-account-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    margin-left: 8px;
}

.account-rule-target-expression-line {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding-block: 10px;
}

.account-rule-target-expression-line + .account-rule-target-expression-line {
    border-top: 1px solid rgba(var(--v-border-color), var(--v-border-opacity));
}

.account-rule-expression-main {
    min-width: 0;
    flex: 1 1 auto;
}

.account-rule-expression-actions {
    display: inline-flex;
    align-items: center;
    justify-content: flex-end;
    gap: 4px;
    flex: 0 0 auto;
    flex-wrap: nowrap;
}

.account-rule-expression-actions :deep(.v-btn) {
    opacity: 0.86;
    transition: opacity 140ms ease, background-color 140ms ease;
}

.account-rule-expression-actions :deep(.v-btn:hover),
.account-rule-expression-actions :deep(.v-btn:focus-visible) {
    opacity: 1;
}

.account-rule-empty-row:hover {
    background: transparent !important;
}

.account-rule-empty-cell {
    padding: 0 !important;
    border-bottom: 0 !important;
    background: transparent !important;
}

@media (max-width: 960px) {
    .account-rule-table {
        table-layout: auto;
    }

    .account-rule-target-expression-line {
        flex-direction: column;
    }

    .account-rule-expression-actions {
        justify-content: flex-start;
    }
}
</style>
