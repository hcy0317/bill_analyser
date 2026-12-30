<template>
    <v-row
        v-if="templateType === TemplateType.Schedule.type"
        class="match-height finance-workspace schedule-workspace"
        data-testid="desktop.schedules.page"
    >
        <v-col cols="12" lg="5">
            <v-card class="schedule-plans-card finance-workspace-card">
                <v-card-title class="finance-page-header title-and-toolbar d-flex align-center">
                    <span>{{ tt('Scheduled Transactions') }}</span>
                    <v-btn
                        class="ms-3"
                        color="default"
                        variant="outlined"
                        data-testid="desktop.schedules.action.add"
                        :disabled="loading || updating"
                        @click="add"
                    >
                        {{ tt('Add') }}
                    </v-btn>
                    <settings-json-import-export-button
                        :section-key="settingsBundleSectionKey"
                        :filename-prefix="settingsBundleFilePrefix"
                        :disabled="loading || updating"
                        @imported="reload"
                    />
                    <v-btn
                        v-if="displayOrderModified"
                        class="ms-3"
                        color="default"
                        variant="outlined"
                        :disabled="loading || updating"
                        @click="saveSortResult"
                    >
                        {{ tt('Save Display Order') }}
                    </v-btn>
                    <v-btn
                        density="compact"
                        color="default"
                        variant="text"
                        size="24"
                        class="ms-2"
                        :icon="true"
                        :disabled="loading || updating"
                        :loading="loading"
                        @click="reload"
                    >
                        <template #loader>
                            <v-progress-circular indeterminate size="20" />
                        </template>
                        <v-icon :icon="mdiRefresh" size="24" />
                        <v-tooltip activator="parent">{{ tt('Refresh') }}</v-tooltip>
                    </v-btn>
                    <v-spacer />
                    <v-btn
                        density="comfortable"
                        color="default"
                        variant="text"
                        class="ms-2"
                        :disabled="loading || updating"
                        :icon="true"
                    >
                        <v-icon :icon="mdiDotsVertical" />
                        <v-menu activator="parent">
                            <v-list>
                                <v-list-item
                                    v-if="!showHidden"
                                    :prepend-icon="mdiEyeOutline"
                                    :title="tt('Show Hidden Transaction Templates')"
                                    @click="showHidden = true"
                                />
                                <v-list-item
                                    v-if="showHidden"
                                    :prepend-icon="mdiEyeOffOutline"
                                    :title="tt('Hide Hidden Transaction Templates')"
                                    @click="showHidden = false"
                                />
                            </v-list>
                        </v-menu>
                    </v-btn>
                </v-card-title>
                <div class="finance-page-description d-flex flex-wrap align-center ga-3 finance-tabular">
                    <span>{{ tt('Hiding a plan only changes its visibility, not its activation.') }}</span>
                    <span v-if="!loading && availableTemplateCount > 0">
                        {{ tt('Enabled') }} {{ enabledScheduleCount }}
                        <template v-if="pausedScheduleCount > 0"> · {{ tt('Paused') }} {{ pausedScheduleCount }}</template>
                    </span>
                </div>
                <v-divider />
                <v-card-text class="pa-0">
                    <v-table
                        class="transaction-templates-table schedule-plans-table"
                        :class="{ 'transaction-templates-table--empty': !loading && noAvailableTemplate }"
                        :hover="!loading && !noAvailableTemplate"
                    >
                        <tbody v-if="loading && noAvailableTemplate">
                            <tr v-for="itemIdx in [ 1, 2, 3 ]" :key="itemIdx">
                                <td class="px-5">
                                    <v-skeleton-loader type="text" :loading="true" />
                                </td>
                            </tr>
                        </tbody>

                        <tbody v-if="!loading && noAvailableTemplate" class="transaction-templates-empty-body">
                            <tr>
                                <td class="transaction-templates-empty-cell schedule-plans-empty-cell">
                                    <div class="finance-empty-stage">
                                        <v-icon :icon="mdiClockTimeNineOutline" size="36" class="finance-empty-stage__icon" />
                                        <div class="finance-empty-stage__title">
                                            {{ tt('No available scheduled transactions') }}
                                        </div>
                                        <div class="finance-empty-stage__actions">
                                            <v-btn
                                                variant="outlined"
                                                color="default"
                                                size="small"
                                                :prepend-icon="mdiPlus"
                                                :disabled="loading || updating"
                                                @click="add"
                                            >
                                                {{ tt('Add Scheduled Transaction') }}
                                            </v-btn>
                                        </div>
                                    </div>
                                </td>
                            </tr>
                        </tbody>

                        <draggable-list
                            tag="tbody"
                            item-key="id"
                            handle=".drag-handle"
                            ghost-class="dragging-item"
                            :disabled="noAvailableTemplate"
                            v-model="templates"
                            @change="onMove"
                        >
                            <template #item="{ element }">
                                <tr v-if="showHidden || !element.hidden" class="transaction-templates-table-row schedule-plan-row text-sm">
                                    <td class="px-5 py-3">
                                        <div class="schedule-plan-row__top">
                                            <div class="d-flex align-center template-row-identity">
                                                <v-badge
                                                    v-if="element.hidden"
                                                    class="right-bottom-icon"
                                                    color="secondary"
                                                    location="bottom right"
                                                    offset-x="8"
                                                    :icon="mdiEyeOffOutline"
                                                >
                                                    <v-icon size="20" start :icon="mdiClockTimeNineOutline" />
                                                </v-badge>
                                                <v-icon v-else size="20" start :icon="mdiClockTimeNineOutline" />
                                                <div class="min-width-0">
                                                    <div class="d-flex align-center flex-wrap ga-2">
                                                        <span class="transaction-template-name font-weight-medium">{{ element.name }}</span>
                                                        <v-chip
                                                            size="x-small"
                                                            variant="outlined"
                                                            :color="element.enabled === false ? 'warning' : 'success'"
                                                        >
                                                            {{ tt(element.enabled === false ? 'Paused' : 'Enabled') }}
                                                        </v-chip>
                                                    </div>
                                                    <div class="text-caption text-medium-emphasis mt-1 finance-tabular">{{ describePlan(element) }}</div>
                                                </div>
                                            </div>
                                            <span class="ms-2 flex-shrink-0">
                                                <v-icon
                                                    :class="!loading && !updating && availableTemplateCount > 1 ? 'drag-handle' : 'disabled'"
                                                    :icon="mdiDrag"
                                                />
                                                <v-tooltip v-if="!loading && !updating && availableTemplateCount > 1" activator="parent">
                                                    {{ tt('Drag to Reorder') }}
                                                </v-tooltip>
                                            </span>
                                        </div>
                                        <div class="schedule-plan-row__actions">
                                            <v-btn
                                                variant="outlined"
                                                size="small"
                                                density="comfortable"
                                                :color="element.enabled === false ? 'primary' : 'default'"
                                                :disabled="loading || updating"
                                                @click="toggleSchedule(element)"
                                            >
                                                {{ tt(element.enabled === false ? 'Resume Plan' : 'Pause Plan') }}
                                            </v-btn>
                                            <v-btn
                                                class="px-2"
                                                color="default"
                                                size="small"
                                                density="comfortable"
                                                variant="text"
                                                :prepend-icon="element.hidden ? mdiEyeOutline : mdiEyeOffOutline"
                                                :loading="templateHiding[element.id]"
                                                :disabled="loading || updating"
                                                @click="hide(element, !element.hidden)"
                                            >
                                                <template #loader>
                                                    <v-progress-circular indeterminate size="18" width="2" />
                                                </template>
                                                {{ element.hidden ? tt('Show') : tt('Hide') }}
                                            </v-btn>
                                            <v-btn
                                                class="px-2"
                                                color="default"
                                                size="small"
                                                density="comfortable"
                                                variant="text"
                                                :prepend-icon="mdiPencilOutline"
                                                :disabled="loading || updating"
                                                @click="edit(element)"
                                            >
                                                <template #loader>
                                                    <v-progress-circular indeterminate size="18" width="2" />
                                                </template>
                                                {{ tt('Edit') }}
                                            </v-btn>
                                            <v-btn
                                                class="px-2"
                                                color="default"
                                                size="small"
                                                density="comfortable"
                                                variant="text"
                                                :prepend-icon="mdiDeleteOutline"
                                                :loading="templateRemoving[element.id]"
                                                :disabled="loading || updating"
                                                @click="remove(element)"
                                            >
                                                <template #loader>
                                                    <v-progress-circular indeterminate size="18" width="2" />
                                                </template>
                                                {{ tt('Delete') }}
                                            </v-btn>
                                        </div>
                                    </td>
                                </tr>
                            </template>
                        </draggable-list>
                    </v-table>
                </v-card-text>
            </v-card>
        </v-col>

        <v-col cols="12" lg="7">
            <occurrence-panel ref="occurrencePanel" class="finance-workspace-card" />
        </v-col>
    </v-row>

    <v-row
        v-else
        class="match-height finance-workspace"
        data-testid="desktop.templates.page"
    >
        <v-col cols="12">
            <v-card class="finance-workspace-card">
                <v-card-title class="finance-page-header title-and-toolbar d-flex align-center">
                    <span>{{ tt('Transaction Templates') }}</span>
                    <v-btn
                        class="ms-3"
                        color="default"
                        variant="outlined"
                        data-testid="desktop.templates.action.add"
                        :disabled="loading || updating"
                        @click="add"
                    >
                        {{ tt('Add') }}
                    </v-btn>
                    <settings-json-import-export-button
                        :section-key="settingsBundleSectionKey"
                        :filename-prefix="settingsBundleFilePrefix"
                        :disabled="loading || updating"
                        @imported="reload"
                    />
                    <v-btn
                        v-if="displayOrderModified"
                        class="ms-3"
                        color="default"
                        variant="outlined"
                        :disabled="loading || updating"
                        @click="saveSortResult"
                    >
                        {{ tt('Save Display Order') }}
                    </v-btn>
                    <v-btn
                        density="compact"
                        color="default"
                        variant="text"
                        size="24"
                        class="ms-2"
                        :icon="true"
                        :disabled="loading || updating"
                        :loading="loading"
                        @click="reload"
                    >
                        <template #loader>
                            <v-progress-circular indeterminate size="20" />
                        </template>
                        <v-icon :icon="mdiRefresh" size="24" />
                        <v-tooltip activator="parent">{{ tt('Refresh') }}</v-tooltip>
                    </v-btn>
                    <v-spacer />
                    <v-btn
                        density="comfortable"
                        color="default"
                        variant="text"
                        class="ms-2"
                        :disabled="loading || updating"
                        :icon="true"
                    >
                        <v-icon :icon="mdiDotsVertical" />
                        <v-menu activator="parent">
                            <v-list>
                                <v-list-item
                                    v-if="!showHidden"
                                    :prepend-icon="mdiEyeOutline"
                                    :title="tt('Show Hidden Transaction Templates')"
                                    @click="showHidden = true"
                                />
                                <v-list-item
                                    v-if="showHidden"
                                    :prepend-icon="mdiEyeOffOutline"
                                    :title="tt('Hide Hidden Transaction Templates')"
                                    @click="showHidden = false"
                                />
                            </v-list>
                        </v-menu>
                    </v-btn>
                </v-card-title>

                <v-table
                    class="transaction-templates-table table-striped"
                    :class="{ 'transaction-templates-table--empty': !loading && noAvailableTemplate }"
                    :hover="!loading && !noAvailableTemplate"
                >
                    <thead>
                        <tr>
                            <th>
                                <div class="d-flex align-center">
                                    <span>{{ tt('Template Name') }}</span>
                                    <v-spacer />
                                    <span>{{ tt('Operation') }}</span>
                                </div>
                            </th>
                        </tr>
                    </thead>

                    <tbody v-if="loading && noAvailableTemplate">
                        <tr v-for="itemIdx in [ 1, 2, 3 ]" :key="itemIdx">
                            <td class="px-0">
                                <v-skeleton-loader type="text" :loading="true" />
                            </td>
                        </tr>
                    </tbody>

                    <tbody v-if="!loading && noAvailableTemplate" class="transaction-templates-empty-body">
                        <tr>
                            <td class="transaction-templates-empty-cell">
                                <div class="finance-empty-stage finance-empty-stage--table">
                                    <v-icon :icon="mdiTextBoxOutline" size="36" class="finance-empty-stage__icon" />
                                    <div class="finance-empty-stage__title">{{ tt('No available template') }}</div>
                                    <div v-if="templateType === TemplateType.Normal.type" class="finance-empty-stage__subtitle">
                                        {{ tt('No available template. Once you add templates, you can quickly add a new transaction using the dropdown menu of the Add button on the transaction list page') }}
                                    </div>
                                    <div class="finance-empty-stage__actions">
                                        <v-btn
                                            variant="outlined"
                                            color="default"
                                            size="small"
                                            :prepend-icon="mdiPlus"
                                            :disabled="loading || updating"
                                            @click="add"
                                        >
                                            {{ tt('Add Transaction Template') }}
                                        </v-btn>
                                    </div>
                                </div>
                            </td>
                        </tr>
                    </tbody>

                    <draggable-list
                        tag="tbody"
                        item-key="id"
                        handle=".drag-handle"
                        ghost-class="dragging-item"
                        :disabled="noAvailableTemplate"
                        v-model="templates"
                        @change="onMove"
                    >
                        <template #item="{ element }">
                            <tr v-if="showHidden || !element.hidden" class="transaction-templates-table-row text-sm">
                                <td>
                                    <div class="d-flex align-center flex-wrap ga-2">
                                        <div class="d-flex align-center template-row-identity">
                                            <v-badge
                                                v-if="element.hidden"
                                                class="right-bottom-icon"
                                                color="secondary"
                                                location="bottom right"
                                                offset-x="8"
                                                :icon="mdiEyeOffOutline"
                                            >
                                                <v-icon size="20" start :icon="mdiTextBoxOutline" />
                                            </v-badge>
                                            <v-icon v-else size="20" start :icon="mdiTextBoxOutline" />
                                            <span class="transaction-template-name font-weight-medium">{{ element.name }}</span>
                                        </div>

                                        <v-spacer />

                                        <div class="d-flex align-center flex-wrap ga-1">
                                            <template v-if="templateType === TemplateType.Normal.type">
                                                <v-btn variant="outlined" color="default" size="small" :disabled="loading || updating" @click="useTemplate(element)">
                                                    {{ tt('Use Template') }}
                                                </v-btn>
                                                <v-btn variant="text" color="default" size="small" :disabled="loading || updating" @click="copyTemplate(element)">
                                                    {{ tt('Copy') }}
                                                </v-btn>
                                            </template>
                                            <v-btn
                                                class="px-2"
                                                color="default"
                                                density="comfortable"
                                                variant="text"
                                                :class="{ 'd-none': loading, 'hover-display': !loading }"
                                                :prepend-icon="element.hidden ? mdiEyeOutline : mdiEyeOffOutline"
                                                :loading="templateHiding[element.id]"
                                                :disabled="loading || updating"
                                                @click="hide(element, !element.hidden)"
                                            >
                                                <template #loader>
                                                    <v-progress-circular indeterminate size="20" width="2" />
                                                </template>
                                                {{ element.hidden ? tt('Show') : tt('Hide') }}
                                            </v-btn>
                                            <v-btn
                                                class="px-2"
                                                color="default"
                                                density="comfortable"
                                                variant="text"
                                                :class="{ 'd-none': loading, 'hover-display': !loading }"
                                                :prepend-icon="mdiPencilOutline"
                                                :disabled="loading || updating"
                                                @click="edit(element)"
                                            >
                                                <template #loader>
                                                    <v-progress-circular indeterminate size="20" width="2" />
                                                </template>
                                                {{ tt('Edit') }}
                                            </v-btn>
                                            <v-btn
                                                class="px-2"
                                                color="default"
                                                density="comfortable"
                                                variant="text"
                                                :class="{ 'd-none': loading, 'hover-display': !loading }"
                                                :prepend-icon="mdiDeleteOutline"
                                                :loading="templateRemoving[element.id]"
                                                :disabled="loading || updating"
                                                @click="remove(element)"
                                            >
                                                <template #loader>
                                                    <v-progress-circular indeterminate size="20" width="2" />
                                                </template>
                                                {{ tt('Delete') }}
                                            </v-btn>
                                            <span class="ms-2">
                                                <v-icon
                                                    :class="!loading && !updating && availableTemplateCount > 1 ? 'drag-handle' : 'disabled'"
                                                    :icon="mdiDrag"
                                                />
                                                <v-tooltip v-if="!loading && !updating && availableTemplateCount > 1" activator="parent">
                                                    {{ tt('Drag to Reorder') }}
                                                </v-tooltip>
                                            </span>
                                        </div>
                                    </div>
                                </td>
                            </tr>
                        </template>
                    </draggable-list>
                </v-table>
            </v-card>
        </v-col>
    </v-row>

    <edit-dialog ref="editDialog" :type="TransactionEditPageType.Template" />
    <edit-dialog v-if="templateType === TemplateType.Normal.type" ref="transactionDialog" :type="TransactionEditPageType.Transaction" />

    <confirm-dialog ref="confirmDialog" />
    <snack-bar ref="snackbar" />
</template>

<script setup lang="ts">
import ConfirmDialog from '@/components/desktop/ConfirmDialog.vue';
import SnackBar from '@/components/desktop/SnackBar.vue';
import SettingsJsonImportExportButton from '@/components/desktop/SettingsJsonImportExportButton.vue';
import EditDialog from '@/views/desktop/transactions/list/dialogs/EditDialog.vue';
import OccurrencePanel from './OccurrencePanel.vue';
import { TransactionEditPageType } from '@/views/base/transactions/TransactionEditPageBase.ts';

import { ref, computed, useTemplateRef, onMounted, watch } from 'vue';

import { useI18n } from '@/locales/helpers.ts';

import { useTransactionTemplatesStore } from '@/stores/transactionTemplate.ts';

import { TemplateType } from '@/core/template.ts';
import type { SettingsBundleSectionKey } from '@/models/data_management.ts';
import { TransactionTemplate } from '@/models/transaction_template.ts';
import { templateScheduleSummary } from '@/views/base/templates/templateScheduleSummary.ts';
import { getApiErrorMessageOrDefault } from '@/lib/api_error.ts';

import {
    isNoAvailableTemplate,
    getAvailableTemplateCount
} from '@/lib/template.ts';

import {
    mdiRefresh,
    mdiPencilOutline,
    mdiEyeOffOutline,
    mdiEyeOutline,
    mdiDeleteOutline,
    mdiDrag,
    mdiDotsVertical,
    mdiPlus,
    mdiTextBoxOutline,
    mdiClockTimeNineOutline
} from '@mdi/js';

type ConfirmDialogType = InstanceType<typeof ConfirmDialog>;
type SnackBarType = InstanceType<typeof SnackBar>;
type EditDialogType = InstanceType<typeof EditDialog>;
type OccurrencePanelType = InstanceType<typeof OccurrencePanel>;

const props = defineProps<{
    initType: number;
}>();

const { tt, getMultiWeekdayLongNames, getMultiMonthdayShortNames } = useI18n();

const transactionTemplatesStore = useTransactionTemplatesStore();

const confirmDialog = useTemplateRef<ConfirmDialogType>('confirmDialog');
const snackbar = useTemplateRef<SnackBarType>('snackbar');
const editDialog = useTemplateRef<EditDialogType>('editDialog');
const transactionDialog = useTemplateRef<EditDialogType>('transactionDialog');
const occurrencePanel = useTemplateRef<OccurrencePanelType>('occurrencePanel');

const templateType = ref<number>(TemplateType.Normal.type);
const loading = ref<boolean>(true);
const updating = ref<boolean>(false);
const templateHiding = ref<Record<string, boolean>>({});
const templateRemoving = ref<Record<string, boolean>>({});
const displayOrderModified = ref<boolean>(false);
const showHidden = ref<boolean>(false);

const templates = computed<TransactionTemplate[]>(() => transactionTemplatesStore.allTransactionTemplates[templateType.value] || []);
const noAvailableTemplate = computed<boolean>(() => isNoAvailableTemplate(templates.value, showHidden.value));
const availableTemplateCount = computed<number>(() => getAvailableTemplateCount(templates.value, showHidden.value));
const visibleTemplates = computed<TransactionTemplate[]>(() => (
    showHidden.value ? templates.value : templates.value.filter(template => !template.hidden)
));
const enabledScheduleCount = computed<number>(() => (
    visibleTemplates.value.filter(template => template.enabled !== false).length
));
const pausedScheduleCount = computed<number>(() => (
    visibleTemplates.value.filter(template => template.enabled === false).length
));
const settingsBundleSectionKey = computed<SettingsBundleSectionKey>(() => (
    templateType.value === TemplateType.Schedule.type ? 'scheduledTransactions' : 'transactionTemplates'
));
const settingsBundleFilePrefix = computed<string>(() => (
    templateType.value === TemplateType.Schedule.type ? 'scheduled-transactions' : 'transaction-templates'
));

function refreshOccurrences(): void {
    if (templateType.value === TemplateType.Schedule.type) {
        void occurrencePanel.value?.refresh?.();
    }
}

function init(): void {
    templateType.value = props.initType;
    loading.value = true;

    transactionTemplatesStore.loadAllTemplates({
        templateType: templateType.value,
        force: false
    }).then(() => {
        loading.value = false;
    }).catch(error => {
        loading.value = false;

        if (!error.processed) {
            snackbar.value?.showError(error);
        }
    });
}

function handleInitTypeChange(newType: number): void {
    if (templateType.value === newType && !loading.value) {
        return;
    }

    displayOrderModified.value = false;
    showHidden.value = false;
    init();
}

function reload(): void {
    loading.value = true;

    transactionTemplatesStore.loadAllTemplates({
        templateType: templateType.value,
        force: true
    }).then(() => {
        loading.value = false;
        displayOrderModified.value = false;

        snackbar.value?.showMessage('Template list has been updated');
        refreshOccurrences();
    }).catch(error => {
        loading.value = false;

        if (error && error.isUpToDate) {
            displayOrderModified.value = false;
        }

        if (!error.processed) {
            snackbar.value?.showError(error);
        }
    });
}

function add(): void {
    editDialog.value?.open({
        templateType: templateType.value
    }).then(result => {
        if (result && result.message) {
            snackbar.value?.showMessage(result.message);
        }
        if (result) {
            refreshOccurrences();
        }
    }).catch(error => {
        if (error) {
            snackbar.value?.showError(error);
        }
    });
}

function edit(template: TransactionTemplate): void {
    editDialog.value?.open({
        id: template.id,
        currentTemplate: template
    }).then(result => {
        if (result && result.message) {
            snackbar.value?.showMessage(result.message);
        }
        if (result) {
            refreshOccurrences();
        }
    }).catch(error => {
        if (error) {
            snackbar.value?.showError(error);
        }
    });
}

function describePlan(template: TransactionTemplate): string {
    return templateScheduleSummary(template, { tt, weekdays: getMultiWeekdayLongNames, monthdays: getMultiMonthdayShortNames });
}

function useTemplate(template: TransactionTemplate): void {
    if (loading.value || updating.value || template.templateType !== TemplateType.Normal.type) return;
    transactionDialog.value?.open({ template, noTransactionDraft: true }).catch(error => {
        if (error) snackbar.value?.showError(error);
    });
}

function copyTemplate(template: TransactionTemplate): void {
    if (loading.value || updating.value || template.templateType !== TemplateType.Normal.type) return;
    editDialog.value?.open({ templateType: TemplateType.Normal.type, template }).catch(error => {
        if (error) snackbar.value?.showError(error);
    });
}

async function toggleSchedule(template: TransactionTemplate): Promise<void> {
    if (loading.value || updating.value || template.templateType !== TemplateType.Schedule.type) return;
    updating.value = true;
    try {
        await transactionTemplatesStore.setScheduleEnabled({ template, enabled: template.enabled === false });
        refreshOccurrences();
    } catch (error) {
        if (!(error as { processed?: boolean })?.processed) snackbar.value?.showError(getApiErrorMessageOrDefault(error, 'Unable to save template'));
    } finally {
        updating.value = false;
    }
}

function hide(template: TransactionTemplate, hidden: boolean): void {
    updating.value = true;
    templateHiding.value[template.id] = true;

    transactionTemplatesStore.hideTemplate({
        template: template,
        hidden: hidden
    }).then(() => {
        updating.value = false;
        templateHiding.value[template.id] = false;
    }).catch(error => {
        updating.value = false;
        templateHiding.value[template.id] = false;

        if (!error.processed) {
            snackbar.value?.showError(error);
        }
    });
}

function remove(template: TransactionTemplate): void {
    confirmDialog.value?.open('Are you sure you want to delete this template?').then(confirmed => {
        if (confirmed !== true) return;
        updating.value = true;
        templateRemoving.value[template.id] = true;

        transactionTemplatesStore.deleteTemplate({
            template: template
        }).then(() => {
            updating.value = false;
            templateRemoving.value[template.id] = false;
            refreshOccurrences();
        }).catch(error => {
            updating.value = false;
            templateRemoving.value[template.id] = false;

            if (!error.processed) {
                snackbar.value?.showError(error);
            }
        });
    });
}

function saveSortResult(): void {
    if (!displayOrderModified.value) {
        return;
    }

    loading.value = true;

    transactionTemplatesStore.updateTemplateDisplayOrders({
        templateType: templateType.value
    }).then(() => {
        loading.value = false;
        displayOrderModified.value = false;
    }).catch(error => {
        loading.value = false;

        if (!error.processed) {
            snackbar.value?.showError(error);
        }
    });
}

function onMove(event: { moved: { element: { id: string }, oldIndex: number, newIndex: number } }): void {
    if (!event || !event.moved) {
        return;
    }

    const moveEvent = event.moved;

    if (!moveEvent.element || !moveEvent.element.id) {
        snackbar.value?.showMessage('Unable to move template');
        return;
    }

    transactionTemplatesStore.changeTemplateDisplayOrder({
        templateType: templateType.value,
        templateId: moveEvent.element.id,
        from: moveEvent.oldIndex,
        to: moveEvent.newIndex
    }).then(() => {
        displayOrderModified.value = true;
    }).catch(error => {
        snackbar.value?.showError(error);
    });
}

onMounted(() => {
    init();
});

watch(() => props.initType, (newType) => {
    handleInitTypeChange(newType);
});
</script>

<style>
.finance-workspace-card > .transaction-templates-table--empty,
.schedule-plans-card .schedule-plans-table.transaction-templates-table--empty {
    flex: 1 1 auto;
    display: flex;
    flex-direction: column;
}

.transaction-templates-table--empty .v-table__wrapper {
    flex: 1 1 auto;
    display: flex;
    flex-direction: column;
}

.transaction-templates-table--empty table {
    flex: 1 1 auto;
    display: flex;
    flex-direction: column;
    width: 100%;
}

.transaction-templates-table--empty thead {
    display: block;
    width: 100%;
}

.transaction-templates-table--empty thead tr {
    display: flex;
    width: 100%;
}

.transaction-templates-table--empty thead th {
    flex: 1 1 auto;
    display: flex;
    align-items: center;
}

.transaction-templates-table--empty thead th > div {
    width: 100%;
}

.transaction-templates-table--empty .transaction-templates-empty-body {
    flex: 1 1 auto;
    display: flex;
    flex-direction: column;
}

.transaction-templates-table--empty .transaction-templates-empty-body tr {
    flex: 1 1 auto;
    display: flex;
    background: transparent !important;
}

.transaction-templates-table--empty .transaction-templates-empty-cell {
    flex: 1 1 auto;
    display: flex;
    flex-direction: column;
    border-bottom: 0 !important;
    padding: 0 20px 4px !important;
}

.transaction-templates-table--empty .schedule-plans-empty-cell {
    padding: 16px 20px 20px !important;
}

@media (max-width: 1279px) {
    .schedule-workspace .finance-workspace-card {
        min-height: auto;
    }
}

.transaction-templates-table tbody td {
    height: auto !important;
    padding-block: 12px;
}

.schedule-plan-row__top {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
}

.schedule-plan-row__actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 6px;
    margin-top: 8px;
}

.transaction-templates-table tr.transaction-templates-table-row .hover-display {
    display: none;
}

.transaction-templates-table tr.transaction-templates-table-row:hover .hover-display {
    display: inline-grid;
}

.transaction-templates-table tr:not(:last-child) > td > div {
    padding-bottom: 1px;
}

.transaction-templates-table .has-bottom-border tr:last-child > td > div {
    padding-bottom: 1px;
}

.transaction-templates-table tr.transaction-templates-table-row .right-bottom-icon .v-badge__badge {
    padding-bottom: 1px;
}

.transaction-templates-table .v-text-field .v-input__prepend {
    margin-inline-end: 0;
    color: rgba(var(--v-theme-on-surface));
}

.transaction-templates-table .v-text-field .v-input__prepend .v-badge > .v-badge__wrapper > .v-icon {
    opacity: var(--v-medium-emphasis-opacity);
}

.transaction-templates-table .v-text-field.v-input--plain-underlined .v-input__prepend {
    padding-top: 10px;
}

.transaction-templates-table .v-text-field .v-field__input {
    font-size: 0.875rem;
    padding-top: 0;
    color: rgba(var(--v-theme-on-surface));
}

.transaction-templates-table .transaction-template-name {
    font-size: 0.875rem;
}

.transaction-templates-table .template-row-identity {
    min-width: 0;
    overflow-wrap: anywhere;
}

.transaction-templates-table tr .v-text-field .v-field__input {
    padding-bottom: 1px;
}
</style>
