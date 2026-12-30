<template>
    <v-row class="match-height">
        <v-col cols="12">
            <v-card
                :variant="props.hideHeader ? 'flat' : undefined"
                class="finance-workspace-panel"
                :class="{ 'rule-center-panel--embedded': props.hideHeader }"
            >
                <v-card-title v-if="!props.hideHeader" class="d-flex align-center">
                    <v-icon :icon="mdiBookCogOutline" class="me-2" />
                    <span>{{ title || tt('Rule Center') }}</span>
                    <v-spacer />
                    <v-btn color="default" variant="outlined" :disabled="loading" @click="fetchAll">
                        <v-icon start :icon="mdiRefresh" />
                        {{ tt('Refresh') }}
                    </v-btn>
                </v-card-title>

                <v-progress-linear v-if="loading" indeterminate color="primary" />

                <div v-if="error" role="alert" class="finance-notice finance-notice--error mb-4">
                    <div class="d-flex flex-column ga-1 flex-grow-1">
                        <span>{{ error }}</span>
                        <ul v-if="bulkItemErrors.length > 0" data-testid="rule-center-bulk-item-errors" class="text-caption ps-4 mb-0">
                            <li v-for="itemError in bulkItemErrors" :key="itemError.ruleId">
                                #{{ itemError.ruleId }} {{ itemError.ruleName }}: {{ itemError.message }}
                            </li>
                        </ul>
                    </div>
                    <v-btn variant="text" size="small" @click="clearErrorNotice">
                        {{ tt('Close') }}
                    </v-btn>
                </div>

                <v-tabs v-if="showTabSwitcher" v-model="activeTab" class="px-4">
                    <v-tab v-if="hasTab('rules')" value="rules">
                        <v-icon start :icon="mdiBookCogOutline" />
                        {{ tt('Category Rules') }} ({{ categoryRules.length }})
                    </v-tab>
                    <v-tab v-if="hasTab('learning')" value="learning">
                        <v-icon start :icon="mdiBrain" />
                        {{ tt('Learning Rules') }} ({{ overview.learningRuleCount }})
                    </v-tab>
                </v-tabs>

                <v-tabs-window v-model="activeTab">
                    <!-- Category Rules -->
                    <v-tabs-window-item v-if="hasTab('rules')" value="rules">
                        <Teleport defer :disabled="!hasHeaderActionsTarget" :to="headerActionsTarget">
                        <div
                            class="rule-center-table-toolbar d-flex flex-column flex-lg-row align-lg-center ga-3"
                            :class="{
                                'rule-center-table-toolbar--local pa-4': !hasHeaderActionsTarget,
                                'rule-center-table-toolbar--external': hasHeaderActionsTarget,
                            }"
                        >
                            <div class="rule-center-section-actions d-flex align-center flex-wrap ga-2">
                                <div v-if="!hasHeaderActionsTarget" class="rule-center-section-title d-flex align-center ga-2">
                                    <span class="font-weight-medium">{{ tt('Category Rules') }}</span>
                                    <v-chip size="x-small" variant="tonal">{{ categoryRules.length }}</v-chip>
                                </div>
                                <v-btn
                                    color="default"
                                    variant="outlined"
                                    :disabled="loading"
                                    @click="openCreateDialog"
                                >
                                    <v-icon start :icon="mdiPlus" />
                                    {{ tt('Add Rule') }}
                                </v-btn>
                                <rule-condition-templates :rules="categoryRules" :selected-ids="selectedRuleIds" :disabled="loading || bulkOperating" @refreshed="fetchAll" />
                                <settings-json-import-export-button
                                    section-key="categoryRecognitionRules"
                                    filename-prefix="category-recognition-rules"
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
                        <div v-if="activeRuleFilterChips.length > 0" class="finance-subbar rule-center-active-filters">
                            <div class="finance-subbar__group">
                                <v-chip
                                    v-for="chip in activeRuleFilterChips"
                                    :key="chip.key"
                                    size="small"
                                    color="primary"
                                    variant="tonal"
                                    closable
                                    @click:close="chip.clear()"
                                >
                                    {{ chip.label }}
                                </v-chip>
                            </div>
                            <v-btn
                                size="small"
                                variant="text"
                                color="primary"
                                @click="clearAllRuleFilters"
                            >
                                {{ tt('Clear All Filters') }}
                            </v-btn>
                        </div>
                        <div
                            v-if="selectedRuleCount > 0"
                            data-testid="rule-center-selection-bar"
                            class="finance-subbar rule-center-selection-bar"
                            role="region"
                            :aria-label="tt('Bulk Actions')"
                        >
                            <div class="finance-subbar__group">
                                <v-chip size="small" color="primary" variant="tonal" class="finance-tabular">
                                    {{ tt('Bulk Actions') }} ({{ selectedRuleCount }})
                                </v-chip>
                                <v-btn
                                    size="small"
                                    variant="outlined"
                                    color="default"
                                    :disabled="bulkOperating"
                                    @click="bulkUpdateSelectedRules({ enabled: true })"
                                >
                                    {{ tt('Enable Selected') }}
                                </v-btn>
                                <v-btn
                                    size="small"
                                    variant="outlined"
                                    color="default"
                                    :disabled="bulkOperating"
                                    @click="bulkUpdateSelectedRules({ enabled: false })"
                                >
                                    {{ tt('Disable Selected') }}
                                </v-btn>
                                <v-btn
                                    size="small"
                                    variant="outlined"
                                    color="error"
                                    :disabled="bulkOperating"
                                    @click="confirmBulkDelete"
                                >
                                    {{ tt('Delete Selected') }}
                                </v-btn>
                            </div>
                            <v-btn
                                size="small"
                                variant="text"
                                color="default"
                                :disabled="bulkOperating"
                                @click="clearSelectedRules"
                            >
                                {{ tt('Clear Selection') }}
                            </v-btn>
                        </div>
                        <v-table class="rule-center-rules-table table-striped" density="compact" hover>
                            <thead>
                            <tr>
                                <th class="rule-center-column-select text-no-wrap">
                                    <div class="rule-center-header-cell">
                                        <v-checkbox-btn
                                            :model-value="allVisibleRulesSelected"
                                            :indeterminate="someVisibleRulesSelected && !allVisibleRulesSelected"
                                            :disabled="paginatedCategoryRuleTargets.length === 0 || bulkOperating"
                                            density="compact"
                                            hide-details
                                            @update:model-value="setVisibleRulesSelected"
                                        />
                                    </div>
                                </th>
                                <th class="rule-center-column-category">
                                    <v-menu v-model="categoryFilterMenu" location="bottom">
                                        <template #activator="{ props: menuProps }">
                                            <v-btn
                                                v-bind="menuProps"
                                                variant="text"
                                                density="compact"
                                                size="small"
                                                class="rule-center-header-button"
                                                :color="rulePrimaryCategoryFilterKey ? 'primary' : undefined"
                                            >
                                                {{ tt('Category') }}
                                                <v-icon end size="16" :icon="rulePrimaryCategoryFilterKey ? mdiFilterVariant : mdiChevronDown" />
                                            </v-btn>
                                        </template>
                                        <v-list
                                            class="rule-center-header-menu rule-center-category-filter-menu"
                                            density="compact"
                                            min-width="260"
                                        >
                                            <v-list-item
                                                value=""
                                                :class="{ 'list-item-selected': !rulePrimaryCategoryFilterKey }"
                                                :append-icon="!rulePrimaryCategoryFilterKey ? mdiCheckCircle : undefined"
                                                @click="setPrimaryCategoryFilter('')"
                                            >
                                                <template #prepend>
                                                    <v-icon :icon="mdiViewGridOutline" />
                                                </template>
                                                <v-list-item-title>{{ tt('All') }}</v-list-item-title>
                                            </v-list-item>
                                            <template
                                                v-for="group in primaryCategoryFilterGroups"
                                                :key="group.type"
                                            >
                                                <v-divider />
                                                <v-list-subheader class="rule-center-category-filter-group">
                                                    {{ group.title }}
                                                </v-list-subheader>
                                                <v-list-item
                                                    v-for="option in group.options"
                                                    :key="option.value"
                                                    :value="option.value"
                                                    :class="{ 'list-item-selected': rulePrimaryCategoryFilterKey === option.value }"
                                                    :append-icon="rulePrimaryCategoryFilterKey === option.value ? mdiCheckCircle : undefined"
                                                    @click="setPrimaryCategoryFilter(option.value)"
                                                >
                                                    <template #prepend>
                                                        <ItemIcon
                                                            icon-type="category"
                                                            size="24px"
                                                            :icon-id="option.icon"
                                                            :color="option.color"
                                                        />
                                                    </template>
                                                    <v-list-item-title>{{ option.title }}</v-list-item-title>
                                                </v-list-item>
                                            </template>
                                        </v-list>
                                    </v-menu>
                                </th>
                                <th class="rule-center-column-expression">
                                    <v-menu v-model="expressionFilterMenu" :close-on-content-click="false" location="bottom">
                                        <template #activator="{ props: menuProps }">
                                            <v-btn
                                                v-bind="menuProps"
                                                variant="text"
                                                density="compact"
                                                size="small"
                                                class="rule-center-header-button"
                                                :color="ruleExpressionFilterActive ? 'primary' : undefined"
                                            >
                                                {{ tt('Rule Matching Expression') }}
                                                <v-icon end size="16" :icon="ruleExpressionFilterActive ? mdiFilterVariant : mdiChevronDown" />
                                            </v-btn>
                                        </template>
                                        <v-card class="rule-center-header-menu" min-width="320">
                                            <v-card-text class="pb-2">
                                                <v-text-field
                                                    v-model="ruleExpressionFilterQuery"
                                                    density="compact"
                                                    variant="outlined"
                                                    hide-details
                                                    clearable
                                                    :label="tt('Rule Matching Expression')"
                                                    placeholder="!key1 (key2|key3) !key4"
                                                />
                                                <v-switch
                                                    v-model="ruleExpressionFilterUseRegex"
                                                    class="mt-2"
                                                    density="compact"
                                                    hide-details
                                                    color="primary"
                                                    :label="tt('Use Regex')"
                                                />
                                            </v-card-text>
                                            <v-card-actions class="pt-0">
                                                <v-spacer />
                                                <v-btn variant="text" size="small" @click="clearExpressionFilter">
                                                    {{ tt('Clear') }}
                                                </v-btn>
                                            </v-card-actions>
                                        </v-card>
                                    </v-menu>
                                </th>
                                <th class="rule-center-column-regex text-no-wrap">
                                    <v-menu v-model="regexFilterMenu" location="bottom">
                                        <template #activator="{ props: menuProps }">
                                            <v-btn
                                                v-bind="menuProps"
                                                variant="text"
                                                density="compact"
                                                size="small"
                                                class="rule-center-header-button"
                                                :color="ruleRegexFilter !== 'all' ? 'primary' : undefined"
                                            >
                                                {{ tt('Use Regex') }}
                                                <v-icon end size="16" :icon="ruleRegexFilter !== 'all' ? mdiFilterVariant : mdiChevronDown" />
                                            </v-btn>
                                        </template>
                                        <v-list class="rule-center-header-menu" density="compact" min-width="160">
                                            <v-list-item
                                                v-for="option in ruleBooleanFilterOptions"
                                                :key="option.value"
                                                :value="option.value"
                                                :class="{ 'list-item-selected': ruleRegexFilter === option.value }"
                                                :append-icon="ruleRegexFilter === option.value ? mdiCheckCircle : undefined"
                                                @click="setRegexFilter(option.value)"
                                            >
                                                <v-list-item-title>{{ option.title }}</v-list-item-title>
                                            </v-list-item>
                                        </v-list>
                                    </v-menu>
                                </th>
                                <th class="rule-center-column-enabled text-no-wrap">
                                    <v-menu v-model="enabledFilterMenu" location="bottom">
                                        <template #activator="{ props: menuProps }">
                                            <v-btn
                                                v-bind="menuProps"
                                                variant="text"
                                                density="compact"
                                                size="small"
                                                class="rule-center-header-button"
                                                :color="ruleEnabledFilter !== 'all' ? 'primary' : undefined"
                                            >
                                                {{ tt('Enabled') }}
                                                <v-icon end size="16" :icon="ruleEnabledFilter !== 'all' ? mdiFilterVariant : mdiChevronDown" />
                                            </v-btn>
                                        </template>
                                        <v-list class="rule-center-header-menu" density="compact" min-width="160">
                                            <v-list-item
                                                v-for="option in ruleBooleanFilterOptions"
                                                :key="option.value"
                                                :value="option.value"
                                                :class="{ 'list-item-selected': ruleEnabledFilter === option.value }"
                                                :append-icon="ruleEnabledFilter === option.value ? mdiCheckCircle : undefined"
                                                @click="setEnabledFilter(option.value)"
                                            >
                                                <v-list-item-title>{{ option.title }}</v-list-item-title>
                                            </v-list-item>
                                        </v-list>
                                    </v-menu>
                                </th>
                                <th class="rule-center-column-applied text-no-wrap">
                                    <div class="rule-center-header-cell">{{ tt('Applied') }}</div>
                                </th>
                                <th class="rule-center-column-actions text-no-wrap">
                                    <div class="rule-center-header-cell">
                                        <v-menu location="bottom end">
                                            <template #activator="{ props: menuProps }">
                                                <v-btn
                                                    v-bind="menuProps"
                                                    variant="text"
                                                    density="compact"
                                                    size="small"
                                                    class="rule-center-header-button"
                                                    :disabled="selectedRuleCount === 0 || bulkOperating"
                                                >
                                                    {{ tt('Bulk Actions') }} ({{ selectedRuleCount }})
                                                    <v-icon end size="16" :icon="mdiChevronDown" />
                                                </v-btn>
                                            </template>
                                            <v-list density="compact" min-width="220">
                                                <v-list-item @click="bulkUpdateSelectedRules({ enabled: true })">
                                                    <v-list-item-title>{{ tt('Enable Selected') }}</v-list-item-title>
                                                </v-list-item>
                                                <v-list-item @click="bulkUpdateSelectedRules({ enabled: false })">
                                                    <v-list-item-title>{{ tt('Disable Selected') }}</v-list-item-title>
                                                </v-list-item>
                                                <v-divider />
                                                <v-list-item @click="bulkUpdateSelectedRules({ regex_enabled: true })">
                                                    <v-list-item-title>{{ tt('Use Regex Selected') }}</v-list-item-title>
                                                </v-list-item>
                                                <v-list-item @click="bulkUpdateSelectedRules({ regex_enabled: false })">
                                                    <v-list-item-title>{{ tt('Disable Regex Selected') }}</v-list-item-title>
                                                </v-list-item>
                                                <v-divider />
                                                <v-list-item class="text-error" @click="confirmBulkDelete">
                                                    <v-list-item-title>{{ tt('Delete Selected') }}</v-list-item-title>
                                                </v-list-item>
                                            </v-list>
                                        </v-menu>
                                    </div>
                                </th>
                            </tr>
                            </thead>
                            <tbody v-if="loading && groupedCategoryRuleTargets.length === 0">
                            <tr class="no-hover rule-center-empty-row">
                                <td :colspan="ruleTableColumnCount" class="rule-center-empty-cell">
                                    <div class="finance-empty-stage finance-empty-stage--table" role="status" aria-live="polite">
                                        <v-progress-circular indeterminate color="primary" size="28" width="3" class="finance-empty-stage__icon" />
                                        <div class="finance-empty-stage__title">{{ tt('Loading') }}</div>
                                    </div>
                                </td>
                            </tr>
                            </tbody>
                            <tbody v-else-if="groupedCategoryRuleTargets.length > 0">
                            <template v-for="group in groupedCategoryRuleTargets" :key="group.key">
                                <tr
                                    class="rule-center-group-row"
                                    role="button"
                                    tabindex="0"
                                    @click="toggleCategoryGroupCollapsed(group.key)"
                                    @keydown.enter.prevent="toggleCategoryGroupCollapsed(group.key)"
                                    @keydown.space.prevent="toggleCategoryGroupCollapsed(group.key)"
                                >
                                    <td :colspan="ruleTableColumnCount">
                                        <div class="d-flex align-center ga-2">
                                            <v-icon
                                                size="20"
                                                :icon="isCategoryGroupCollapsed(group.key) ? mdiChevronRight : mdiChevronDown"
                                            />
                                            <ItemIcon
                                                icon-type="category"
                                                size="22px"
                                                :icon-id="group.icon"
                                                :color="group.color"
                                            />
                                            <span class="font-weight-medium">{{ group.title }}</span>
                                            <v-chip size="x-small" variant="tonal" class="finance-tabular">{{ group.ruleCount }}</v-chip>
                                        </div>
                                    </td>
                                </tr>
                                <template v-if="!isCategoryGroupCollapsed(group.key)">
                                    <template v-for="targetGroup in group.targets" :key="targetGroup.key">
                                        <tr
                                            v-for="(item, ruleIndex) in targetGroup.rules"
                                            :key="item.id"
                                            :class="{ 'rule-center-target-row--continuation': ruleIndex > 0 }"
                                        >
                                            <td
                                                v-if="ruleIndex === 0"
                                                :rowspan="targetGroup.rules.length"
                                                class="rule-center-column-select"
                                            >
                                                <v-checkbox-btn
                                                    :model-value="isCategoryRuleTargetSelected(targetGroup)"
                                                    :indeterminate="isCategoryRuleTargetPartiallySelected(targetGroup)"
                                                    :disabled="bulkOperating"
                                                    density="compact"
                                                    hide-details
                                                    @update:model-value="setCategoryRuleTargetSelected(targetGroup, $event)"
                                                />
                                            </td>
                                            <td
                                                v-if="ruleIndex === 0"
                                                :rowspan="targetGroup.rules.length"
                                                class="rule-center-column-category"
                                            >
                                                <div class="d-flex align-center" :title="targetGroup.category_full_name">
                                                    <ItemIcon
                                                        icon-type="category"
                                                        size="24px"
                                                        :icon-id="targetGroup.category_icon"
                                                        :color="targetGroup.category_color"
                                                    />
                                                    <span class="ms-2 text-truncate">{{ targetGroup.category_display_name }}</span>
                                                </div>
                                            </td>
                                            <td class="rule-center-column-expression">
                                                <div class="rule-center-target-expression-line">
                                                    <rule-expression-display
                                                        :rule-id="item.id"
                                                        :groups="getRuleExpressionGroups(item)"
                                                        :expanded-clause-keys="expandedExpressionClauseKeys"
                                                        :max-collapsed-terms="maxCollapsedExpressionTerms"
                                                        @update:expanded-clause-keys="expandedExpressionClauseKeys = $event"
                                                    />
                                                </div>
                                            </td>
                                            <td class="rule-center-column-regex text-no-wrap">
                                                <div class="rule-center-target-expression-line rule-center-target-expression-line--center">
                                                    <v-icon
                                                        :icon="item.regex_enabled ? mdiCheckCircle : mdiCloseCircle"
                                                        :color="item.regex_enabled ? 'info' : 'grey'"
                                                        size="small"
                                                    />
                                                </div>
                                            </td>
                                            <td class="rule-center-column-enabled">
                                                <div class="rule-center-target-expression-line rule-center-target-expression-line--center">
                                                    <div class="d-inline-flex" @click.stop>
                                                        <v-switch
                                                            :model-value="item.enabled"
                                                            density="compact"
                                                            hide-details
                                                            color="success"
                                                            :disabled="isRuleToggling(item.id) || bulkOperating"
                                                            @update:model-value="toggleEnabled(item, $event)"
                                                        />
                                                    </div>
                                                </div>
                                            </td>
                                            <td class="rule-center-column-applied finance-tabular">
                                                <div class="rule-center-target-expression-line rule-center-target-expression-line--center">
                                                    {{ item.applied_count }}
                                                </div>
                                            </td>
                                            <td class="rule-center-column-actions">
                                                <div class="rule-center-target-expression-line rule-center-target-expression-line--center">
                                                    <div class="rule-center-actions-row">
                                                        <v-tooltip :text="tt('Test')" location="top">
                                                            <template #activator="{ props }">
                                                                <v-btn
                                                                    v-bind="props"
                                                                    icon
                                                                    variant="text"
                                                                    size="small"
                                                                    color="success"
                                                                    @click="openTestDialog(item)"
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
                                                                    @click="openEditDialog(item)"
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
                                                                    @click="confirmDelete(item)"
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
                                </template>
                            </template>
                            </tbody>
                            <tbody v-else>
                            <tr class="no-hover rule-center-empty-row">
                                <td :colspan="ruleTableColumnCount" class="rule-center-empty-cell">
                                    <div
                                        v-if="activeRuleFilterChips.length > 0"
                                        class="finance-empty-stage finance-empty-stage--table"
                                    >
                                        <v-icon :icon="mdiFilterVariant" size="36" class="finance-empty-stage__icon" aria-hidden="true" />
                                        <div class="finance-empty-stage__title">{{ tt('No results') }}</div>
                                        <div class="finance-empty-stage__actions">
                                            <v-btn
                                                size="small"
                                                variant="outlined"
                                                color="default"
                                                @click="clearAllRuleFilters"
                                            >
                                                {{ tt('Clear All Filters') }}
                                            </v-btn>
                                        </div>
                                    </div>
                                    <div v-else class="finance-empty-stage finance-empty-stage--table">
                                        <v-icon :icon="mdiBookCogOutline" size="36" class="finance-empty-stage__icon" aria-hidden="true" />
                                        <div class="finance-empty-stage__title">{{ tt('No category rules') }}</div>
                                        <div class="finance-empty-stage__actions">
                                            <v-btn
                                                size="small"
                                                variant="outlined"
                                                color="default"
                                                :disabled="loading"
                                                @click="openCreateDialog"
                                            >
                                                <v-icon start :icon="mdiPlus" />
                                                {{ tt('Create Rule') }}
                                            </v-btn>
                                        </div>
                                    </div>
                                </td>
                            </tr>
                            </tbody>
                        </v-table>
                        <div
                            v-if="orderedCategoryRuleTargets.length > 0"
                            class="rule-center-pagination d-flex flex-column flex-sm-row align-sm-center justify-end ga-3 px-4 py-3"
                        >
                            <div class="text-caption text-medium-emphasis finance-tabular">
                                {{ tt('Rule range', { range: rulePaginationLabel }) }}
                            </div>
                            <div class="rule-center-page-size">
                                <v-select
                                    v-model="ruleItemsPerPage"
                                    :items="rulePageSizeOptions"
                                    density="compact"
                                    variant="outlined"
                                    hide-details
                                    :label="tt('Rows per page')"
                                />
                            </div>
                            <v-pagination
                                v-model="rulePage"
                                :length="rulePageCount"
                                :total-visible="5"
                                density="comfortable"
                                size="small"
                            />
                        </div>
                    </v-tabs-window-item>

                    <!-- Learning Rules -->
                    <v-tabs-window-item v-if="hasTab('learning')" value="learning">
                        <v-data-table
                            :headers="learningHeaders"
                            :items="overview.learningRules"
                            :items-per-page="20"
                            density="compact"
                        >
                            <template #item.enabled="{ item }">
                                <v-icon
                                    :icon="item.enabled ? mdiCheckCircle : mdiCloseCircle"
                                    :color="item.enabled ? 'success' : 'grey'"
                                    size="small"
                                />
                            </template>
                        </v-data-table>
                    </v-tabs-window-item>

                </v-tabs-window>
            </v-card>
        </v-col>
    </v-row>

    <!-- Create / Edit Dialog -->
    <v-dialog
        v-model="showEditDialog"
        class="rule-center-edit-dialog"
        width="calc(100vw - 32px)"
        max-width="700"
        persistent
    >
        <v-card class="rule-center-edit-card pa-2 pa-sm-4 pa-md-8">
            <template #title>
                <div class="d-flex w-100 align-center justify-center">
                    <h4 class="text-h4">{{ editingRule ? tt('Edit Rule') : tt('Create Rule') }}</h4>
                </div>
            </template>
            <v-card-text class="rule-center-edit-dialog-content mt-md-4 pt-0">
                <v-alert v-if="editVersionError" type="error" class="mb-4">
                    {{ editVersionError }}
                </v-alert>
                <v-form ref="ruleFormRef">
                    <two-column-select
                        v-model="ruleForm.category_id"
                        density="comfortable"
                        variant="outlined"
                        primary-key-field="id"
                        primary-value-field="id"
                        primary-title-field="name"
                        primary-header-field="typeLabel"
                        primary-icon-field="icon"
                        primary-icon-type="category"
                        primary-color-field="color"
                        primary-hidden-field="hidden"
                        primary-sub-items-field="subCategories"
                        secondary-key-field="id"
                        secondary-value-field="id"
                        secondary-title-field="name"
                        secondary-icon-field="icon"
                        secondary-icon-type="category"
                        secondary-color-field="color"
                        secondary-hidden-field="hidden"
                        :show-selection-primary-text="true"
                        :custom-selection-primary-text="ruleCategorySelection.primaryText"
                        :custom-selection-secondary-text="ruleCategorySelection.secondaryText"
                        :enable-filter="true"
                        :filter-placeholder="tt('Find category')"
                        :filter-no-items-text="tt('No available category')"
                        :items="categoryPickerItems"
                        :label="tt('Category')"
                        class="mb-2"
                    />
                    <category-rule-builder-fields
                        v-model="ruleBuilderModel"
                        :auto-rule-name="autoRuleName"
                        :disabled="saving"
                        title="Canonical Category Rule"
                    />
                </v-form>
            </v-card-text>
            <v-card-text class="overflow-y-visible">
                <div class="rule-center-edit-dialog-actions w-100 d-flex justify-center mt-2 mt-sm-4 mt-md-6 gap-4">
                    <v-btn variant="tonal" :disabled="saving" @click="showEditDialog = false">
                        {{ editVersionError ? tt('Close') : tt('Cancel') }}
                    </v-btn>
                    <v-btn v-if="editVersionError" variant="outlined" :loading="loading" @click="fetchAll">
                        {{ tt('Refresh') }}
                    </v-btn>
                    <v-btn color="primary" :loading="saving" :disabled="!!editVersionError" @click="saveRule">
                        {{ tt('Save') }}
                    </v-btn>
                </div>
            </v-card-text>
        </v-card>
    </v-dialog>

    <!-- Test Dialog -->
    <v-dialog v-model="showTestDialog" max-width="640">
        <v-card class="rule-center-confirm-dialog">
            <v-card-title class="px-5 pt-4 pb-3">{{ tt('Test Rule') }}: {{ testRuleName }}</v-card-title>
            <v-divider />
            <v-card-text class="px-5 pt-4 pb-2">
                <div class="text-caption text-medium-emphasis mb-3">{{ tt('Rule Test Context Scope') }}</div>
                <v-row dense>
                    <v-col cols="12" sm="6">
                        <v-text-field
                            v-model="testContext.counterparty"
                            data-testid="category-rule-test-counterparty"
                            variant="outlined"
                            density="compact"
                            :label="tt('Counterparty')"
                            @keyup.enter="runTest"
                        />
                    </v-col>
                    <v-col cols="12" sm="6">
                        <v-text-field
                            v-model="testContext.paymentMethod"
                            data-testid="category-rule-test-payment-method"
                            variant="outlined"
                            density="compact"
                            :label="tt('Payment Method')"
                            @keyup.enter="runTest"
                        />
                    </v-col>
                    <v-col cols="12" sm="6">
                        <v-text-field
                            v-model="testContext.description"
                            data-testid="category-rule-test-description"
                            variant="outlined"
                            density="compact"
                            :label="tt('Description')"
                            @keyup.enter="runTest"
                        />
                    </v-col>
                    <v-col cols="12" sm="6">
                        <v-text-field
                            v-model="testContext.originalCategory"
                            data-testid="category-rule-test-original-category"
                            variant="outlined"
                            density="compact"
                            :label="tt('Original Category')"
                            @keyup.enter="runTest"
                        />
                    </v-col>
                    <v-col cols="12">
                        <v-select
                            v-model="testContext.transactionType"
                            data-testid="category-rule-test-transaction-type"
                            :items="testTransactionTypeOptions"
                            item-title="title"
                            item-value="value"
                            variant="outlined"
                            density="compact"
                            :label="tt('Transaction Type')"
                        />
                    </v-col>
                </v-row>
                <v-alert
                    v-if="testResult !== null"
                    data-testid="category-rule-test-result"
                    :type="testResult.matched ? 'success' : 'warning'"
                    variant="tonal"
                    class="mt-3"
                >
                    <div class="font-weight-medium">
                        {{ tt('Single-Rule Match') }}: {{ testResult.matched ? tt('Match!') : tt('No match') }}
                    </div>
                    <div v-if="typeof testResult.priority === 'number'" class="text-caption mt-1">
                        {{ tt('Priority') }}: {{ testResult.priority }}
                    </div>
                </v-alert>
                <v-alert
                    v-if="testArbitrationView"
                    data-testid="category-rule-test-arbitration"
                    :type="testArbitrationView.alertType"
                    variant="tonal"
                    class="mt-2"
                >
                    <div class="font-weight-medium">
                        {{ tt('Final Arbitration Result') }}: {{ testArbitrationView.headline }}
                    </div>
                    <div v-if="testArbitrationView.winnerLabel" class="text-caption mt-1">
                        {{ tt('Winning rule') }}: {{ testArbitrationView.winnerLabel }}
                    </div>
                    <div v-if="testArbitrationView.conflictReason" class="text-caption mt-1">
                        {{ testArbitrationView.conflictReason }}
                    </div>
                    <div v-if="testArbitrationView.matchedRulesSummary" class="text-caption mt-1">
                        {{ tt('Matched rules') }} ({{ testArbitrationView.matchedRuleCount }}): {{ testArbitrationView.matchedRulesSummary }}
                    </div>
                </v-alert>
            </v-card-text>
            <v-card-actions class="px-5 pb-4 pt-3 ga-2">
                <v-spacer />
                <v-btn variant="tonal" @click="showTestDialog = false">{{ tt('Close') }}</v-btn>
                <v-btn color="primary" variant="flat" :loading="testing" @click="runTest">{{ tt('Test') }}</v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>

    <!-- Delete Confirmation -->
    <v-dialog v-model="showDeleteDialog" max-width="440">
        <v-card class="rule-center-confirm-dialog">
            <v-card-title class="px-5 pt-4 pb-3">{{ tt('Delete Rule') }}</v-card-title>
            <v-divider />
            <v-card-text class="px-5 pt-4 pb-2 text-body-2">
                {{ tt('Are you sure you want to delete rule') }} "{{ deletingRule?.name }}"?
            </v-card-text>
            <v-card-actions class="px-5 pb-4 pt-3 ga-2">
                <v-spacer />
                <v-btn variant="tonal" :disabled="deleting" @click="showDeleteDialog = false">{{ tt('Cancel') }}</v-btn>
                <v-btn color="error" variant="flat" :loading="deleting" @click="doDelete">{{ tt('Delete') }}</v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>

    <!-- Bulk Delete Confirmation -->
    <v-dialog v-model="showBulkDeleteDialog" max-width="440">
        <v-card class="rule-center-confirm-dialog">
            <v-card-title class="px-5 pt-4 pb-3">{{ tt('Delete Selected Rules') }}</v-card-title>
            <v-divider />
            <v-card-text class="px-5 pt-4 pb-2 text-body-2">
                {{ tt('Are you sure you want to delete selected rules?') }} ({{ selectedRuleCount }})
            </v-card-text>
            <v-card-actions class="px-5 pb-4 pt-3 ga-2">
                <v-spacer />
                <v-btn variant="tonal" :disabled="bulkOperating" @click="showBulkDeleteDialog = false">{{ tt('Cancel') }}</v-btn>
                <v-btn color="error" variant="flat" :loading="bulkOperating" @click="bulkDeleteSelectedRules">
                    {{ tt('Delete') }}
                </v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>

    <snack-bar ref="snackbar" />
</template>

<script setup lang="ts">
import { ref, computed, onMounted, watch, useTemplateRef } from 'vue';
import {
    mdiBookCogOutline, mdiRefresh, mdiBrain,
    mdiCheckCircle, mdiCloseCircle, mdiPlus, mdiPencilOutline, mdiDeleteOutline,
    mdiTestTube,
    mdiChevronDown, mdiChevronRight, mdiFilterVariant, mdiViewGridOutline,
} from '@mdi/js';
import services from '@/lib/services.ts';
import {
    buildVersionedCategoryRulePatch,
    isCategoryRuleVersion,
    isCategoryRuleVersionConflict,
} from '@/lib/services/categoryRuleEdits.ts';
import type { CategoryRuleItem } from '@/lib/services/categoryRuleEdits.ts';
import { useI18n } from '@/locales/helpers.ts';
import { useTransactionCategoriesStore } from '@/stores/transactionCategory.ts';
import { CategoryType } from '@/core/category.ts';
import CategoryRuleBuilderFields from '@/components/common/CategoryRuleBuilderFields.vue';
import { normalizeRuleExpressionForEditing } from '@/components/common/keywordExpression.ts';
import ItemIcon from '@/components/desktop/ItemIcon.vue';
import SettingsJsonImportExportButton from '@/components/desktop/SettingsJsonImportExportButton.vue';
import SnackBar from '@/components/desktop/SnackBar.vue';
import TwoColumnSelect from '@/components/desktop/TwoColumnSelect.vue';
import {
    getRequestErrorMessage,
    requireApiSuccess,
} from './apiResultHelpers.ts';
import RuleExpressionDisplay from './RuleExpressionDisplay.vue';
import RuleConditionTemplates from './RuleConditionTemplates.vue';
import {
    buildRuleExpressionDisplayGroups,
} from './ruleExpressionDisplay.ts';
import type { RuleExpressionDisplayGroup } from './ruleExpressionDisplay.ts';
import {
    matchesRuleExpressionFilterText,
    parseRuleExpressionFilterQuery,
    primaryCategoryFilterTypeOrder,
} from './ruleCenterFilters.ts';
import type {
    PrimaryCategoryFilterGroup,
    RuleBooleanFilter,
    RuleFilterOption,
} from './ruleCenterFilters.ts';
import {
    buildCategoryPickerItems,
    buildCategoryRulePayload,
    buildCategoryRuleTargetGroups,
    buildCategoryRuleTestContext,
    buildDisplayCategoryRules,
    buildGroupedCategoryRuleTargets,
    buildLocalizedPresetPrimaryCategoryMap,
    compareDisplayCategoryRuleOrder,
    createDefaultCategoryRuleTestForm,
    getCategoryRuleTargetRuleIds,
    hasCategoryRuleTestContextInput,
    makePrimaryCategoryGroupKey,
    normalizeCategoryRuleItem,
    resolveRuleCategorySelection,
} from './categoryRulesModel.ts';
import type {
    CategoryPickerPrimaryItem,
    CategoryRuleForm,
    CategoryRuleGroup,
    CategoryRuleTargetGroup,
    CategoryRuleTestForm,
    CategoryRuleTestResult,
    DisplayCategoryRuleItem,
    ResolvedRuleCategorySelection,
    RuleCenterOverview,
} from './categoryRulesModel.ts';

const categoryStore = useTransactionCategoriesStore();
const { tt, getAllTransactionDefaultCategories, getCurrentLanguageTag } = useI18n();
type SnackBarType = InstanceType<typeof SnackBar>;
type RuleCenterPanelTab = 'rules' | 'learning';

const props = defineProps<{
    initTab?: string;
    tabs?: RuleCenterPanelTab[];
    title?: string;
    hideHeader?: boolean;
    headerActionsTarget?: string;
}>();

const loading = ref(false);
const saving = ref(false);
const deleting = ref(false);
const testing = ref(false);
type RuleCenterBulkItemError = { ruleId: number; ruleName: string; message: string };

const error = ref<string | null>(null);
const bulkItemErrors = ref<RuleCenterBulkItemError[]>([]);
const snackbar = useTemplateRef<SnackBarType>('snackbar');

/** 中文说明：统一设置错误提示；任何新提示或新操作都会替换批量失败明细，避免旧失败项挂到无关错误下。 */
function setErrorNotice(message: string | null, itemErrors: RuleCenterBulkItemError[] = []): void {
    error.value = message;
    bulkItemErrors.value = itemErrors;
}

function clearErrorNotice(): void {
    setErrorNotice(null);
}
const visibleTabs = computed<RuleCenterPanelTab[]>(() => props.tabs && props.tabs.length > 0
    ? props.tabs
    : ['rules', 'learning']
);
const showTabSwitcher = computed(() => visibleTabs.value.length > 1);
const title = computed(() => props.title);
const hasHeaderActionsTarget = computed(() => Boolean(props.headerActionsTarget));
const headerActionsTarget = computed(() => props.headerActionsTarget || 'body');

function hasTab(tab: RuleCenterPanelTab): boolean {
    return visibleTabs.value.includes(tab);
}

function normalizeTab(tab?: string): RuleCenterPanelTab {
    if (tab === 'learning' && hasTab(tab)) {
        return tab;
    }

    return visibleTabs.value[0] ?? 'rules';
}

const activeTab = ref<RuleCenterPanelTab>(normalizeTab(props.initTab));

const overview = ref<RuleCenterOverview>({
    learningRules: [], learningRuleCount: 0,
    categoryRuleCount: 0,
    recurringRules: [], recurringRuleCount: 0,
    totalRuleCount: 0,
});

// ── Category Rules ────────
const categoryRules = ref<CategoryRuleItem[]>([]);
const togglingRuleIds = ref<number[]>([]);
const expandedExpressionClauseKeys = ref<string[]>([]);
const collapsedCategoryGroupKeys = ref<string[]>([]);
const categoryFilterMenu = ref(false);
const expressionFilterMenu = ref(false);
const regexFilterMenu = ref(false);
const enabledFilterMenu = ref(false);
const rulePrimaryCategoryFilterKey = ref<string>('');
const ruleExpressionFilterQuery = ref('');
const ruleExpressionFilterUseRegex = ref(false);
const ruleRegexFilter = ref<RuleBooleanFilter>('all');
const ruleEnabledFilter = ref<RuleBooleanFilter>('all');
const bulkOperating = ref(false);
const selectedRuleIds = ref<number[]>([]);
const maxCollapsedExpressionTerms = 4;
const rulePageSizeOptions = [10, 20, 50, 100];
const ruleItemsPerPage = ref<number>(20);
const rulePage = ref(1);
const ruleTableColumnCount = 7;
const selectedRuleIdSet = computed(() => new Set(selectedRuleIds.value));
const selectedRuleCount = computed(() => selectedRuleIds.value.length);
const ruleExpressionFilterActive = computed(() => (
    ruleExpressionFilterQuery.value.trim().length > 0 || ruleExpressionFilterUseRegex.value
));
const parsedRuleExpressionFilter = computed(() => parseRuleExpressionFilterQuery(ruleExpressionFilterQuery.value));
const ruleBooleanFilterOptions = computed<RuleFilterOption<RuleBooleanFilter>[]>(() => [
    { title: tt('All'), value: 'all' },
    { title: tt('Yes'), value: 'yes' },
    { title: tt('No'), value: 'no' },
]);
const learningHeaders = computed(() => [
    { title: tt('Match Type'), key: 'matchType' },
    { title: tt('Match Value'), key: 'matchValue' },
    { title: tt('Learned Type'), key: 'learnedType' },
    { title: tt('Applied'), key: 'appliedCount' },
    { title: tt('Enabled'), key: 'enabled' },
]);

const displayCategoryRules = computed<DisplayCategoryRuleItem[]>(() => buildDisplayCategoryRules(
    categoryRules.value,
    {
        categoriesById: categoryStore.allTransactionCategoriesMap,
        categoryPickerItems: categoryPickerItems.value,
        localizedPresetPrimaryCategoryMap: localizedPresetPrimaryCategoryMap.value,
        unassignedLabel: tt('Unassigned Category'),
    }
));

// ── Category selector options ────────
function getCategoryTypeLabel(type: number): string {
    switch (type) {
        case CategoryType.Expense:
            return tt('Expense');
        case CategoryType.Income:
            return tt('Income');
        case CategoryType.Transfer:
            return tt('Transfer');
        case CategoryType.Investment:
            return tt('Investment');
        default:
            return tt('Category');
    }
}

const categoryPickerItems = computed<CategoryPickerPrimaryItem[]>(() => buildCategoryPickerItems(
    categoryStore.allTransactionCategories,
    getCategoryTypeLabel
));

const localizedPresetPrimaryCategoryMap = computed(() => {
    const localizedCategoryLocales = Array.from(new Set([getCurrentLanguageTag(), 'zh-Hans', 'en']));
    return buildLocalizedPresetPrimaryCategoryMap(localizedCategoryLocales, getAllTransactionDefaultCategories);
});

const primaryCategoryFilterGroups = computed<PrimaryCategoryFilterGroup[]>(() => (
    primaryCategoryFilterTypeOrder.map(type => ({
        type,
        title: getCategoryTypeLabel(type),
        options: categoryPickerItems.value
            .filter(primaryCategory => primaryCategory.type === type)
            .map(primaryCategory => ({
                title: primaryCategory.name,
                value: makePrimaryCategoryGroupKey(primaryCategory.id, primaryCategory.name),
                icon: primaryCategory.icon,
                color: primaryCategory.color,
            })),
    })).filter(group => group.options.length > 0)
));

function matchesRuleExpressionFilter(expression: string): boolean {
    return matchesRuleExpressionFilterText(
        expression,
        parsedRuleExpressionFilter.value,
        ruleExpressionFilterUseRegex.value
    );
}

function isCategoryGroupCollapsed(groupKey: string): boolean {
    return collapsedCategoryGroupKeys.value.includes(groupKey);
}

function toggleCategoryGroupCollapsed(groupKey: string): void {
    collapsedCategoryGroupKeys.value = isCategoryGroupCollapsed(groupKey)
        ? collapsedCategoryGroupKeys.value.filter(item => item !== groupKey)
        : [...collapsedCategoryGroupKeys.value, groupKey];
}

// ── Edit dialog state ────────
const showEditDialog = ref(false);
const editingRule = ref<CategoryRuleItem | null>(null);
const editVersionError = ref<string | null>(null);
const ruleFormRef = ref<unknown>(null);
const ruleForm = ref<CategoryRuleForm>({
    category_id: '',
    priority: 100,
    rule_expression: '',
    regex_enabled: false,
    enabled: true,
});
const ruleCategorySelection = computed<ResolvedRuleCategorySelection>(() => resolveRuleCategorySelection(
    ruleForm.value.category_id,
    categoryPickerItems.value
));
const autoRuleName = computed(() => {
    const selectionLabel = ruleCategorySelection.value.label || tt('Unassigned Category');
    return `${selectionLabel} · ${tt('Category Rule')}`;
});

const filteredDisplayCategoryRules = computed<DisplayCategoryRuleItem[]>(() => {
    return displayCategoryRules.value.filter(item => {
        if (rulePrimaryCategoryFilterKey.value && item.category_group_key !== rulePrimaryCategoryFilterKey.value) {
            return false;
        }

        if (!matchesRuleExpressionFilter(item.rule_expression)) {
            return false;
        }

        if (ruleRegexFilter.value === 'yes' && !item.regex_enabled) {
            return false;
        }

        if (ruleRegexFilter.value === 'no' && item.regex_enabled) {
            return false;
        }

        if (ruleEnabledFilter.value === 'yes' && !item.enabled) {
            return false;
        }

        if (ruleEnabledFilter.value === 'no' && item.enabled) {
            return false;
        }

        return true;
    });
});

const orderedFilteredDisplayCategoryRules = computed<DisplayCategoryRuleItem[]>(() => (
    [...filteredDisplayCategoryRules.value].sort(compareDisplayCategoryRuleOrder)
));
const orderedCategoryRuleTargets = computed<CategoryRuleTargetGroup[]>(() => (
    buildCategoryRuleTargetGroups(orderedFilteredDisplayCategoryRules.value)
));
const rulePageCount = computed(() => Math.max(
    1,
    Math.ceil(orderedCategoryRuleTargets.value.length / ruleItemsPerPage.value)
));
const paginatedCategoryRuleTargets = computed<CategoryRuleTargetGroup[]>(() => {
    const startIndex = (rulePage.value - 1) * ruleItemsPerPage.value;
    return orderedCategoryRuleTargets.value.slice(startIndex, startIndex + ruleItemsPerPage.value);
});
const rulePaginationStart = computed(() => (
    orderedCategoryRuleTargets.value.length === 0
        ? 0
        : (rulePage.value - 1) * ruleItemsPerPage.value + 1
));
const rulePaginationEnd = computed(() => Math.min(
    orderedCategoryRuleTargets.value.length,
    rulePage.value * ruleItemsPerPage.value
));
const rulePaginationLabel = computed(() => {
    if (orderedCategoryRuleTargets.value.length === 0) {
        return `0 / ${categoryRules.value.length}`;
    }

    return `${rulePaginationStart.value}-${rulePaginationEnd.value} / ${orderedCategoryRuleTargets.value.length}`;
});
const groupedCategoryRuleTargets = computed<CategoryRuleGroup[]>(() => (
    buildGroupedCategoryRuleTargets(paginatedCategoryRuleTargets.value)
));
const visibleRuleIds = computed(() => (
    paginatedCategoryRuleTargets.value.flatMap(targetGroup => targetGroup.rules.map(item => item.id))
));
const allVisibleRulesSelected = computed(() => (
    visibleRuleIds.value.length > 0
    && visibleRuleIds.value.every(ruleId => selectedRuleIdSet.value.has(ruleId))
));
const someVisibleRulesSelected = computed(() => (
    visibleRuleIds.value.some(ruleId => selectedRuleIdSet.value.has(ruleId))
));

function setPrimaryCategoryFilter(value: string): void {
    rulePrimaryCategoryFilterKey.value = value;
    categoryFilterMenu.value = false;
}

function setRegexFilter(value: RuleBooleanFilter): void {
    ruleRegexFilter.value = value;
    regexFilterMenu.value = false;
}

function setEnabledFilter(value: RuleBooleanFilter): void {
    ruleEnabledFilter.value = value;
    enabledFilterMenu.value = false;
}

function clearExpressionFilter(): void {
    ruleExpressionFilterQuery.value = '';
    ruleExpressionFilterUseRegex.value = false;
}

const activeRuleFilterChips = computed<Array<{ key: string; label: string; clear: () => void }>>(() => {
    const chips: Array<{ key: string; label: string; clear: () => void }> = [];

    if (rulePrimaryCategoryFilterKey.value) {
        const option = primaryCategoryFilterGroups.value
            .flatMap(group => group.options)
            .find(item => item.value === rulePrimaryCategoryFilterKey.value);
        chips.push({
            key: 'category',
            label: `${tt('Category')}: ${option?.title ?? rulePrimaryCategoryFilterKey.value}`,
            clear: () => setPrimaryCategoryFilter(''),
        });
    }

    if (ruleExpressionFilterActive.value) {
        const queryText = ruleExpressionFilterQuery.value.trim();
        const suffix = ruleExpressionFilterUseRegex.value ? ` (${tt('Use Regex')})` : '';
        chips.push({
            key: 'expression',
            label: `${tt('Rule Matching Expression')}: ${queryText || tt('Use Regex')}${queryText ? suffix : ''}`,
            clear: clearExpressionFilter,
        });
    }

    if (ruleRegexFilter.value !== 'all') {
        chips.push({
            key: 'regex',
            label: `${tt('Use Regex')}: ${ruleRegexFilter.value === 'yes' ? tt('Yes') : tt('No')}`,
            clear: () => setRegexFilter('all'),
        });
    }

    if (ruleEnabledFilter.value !== 'all') {
        chips.push({
            key: 'enabled',
            label: `${tt('Enabled')}: ${ruleEnabledFilter.value === 'yes' ? tt('Yes') : tt('No')}`,
            clear: () => setEnabledFilter('all'),
        });
    }

    return chips;
});

function clearAllRuleFilters(): void {
    rulePrimaryCategoryFilterKey.value = '';
    clearExpressionFilter();
    ruleRegexFilter.value = 'all';
    ruleEnabledFilter.value = 'all';
}

function getRuleExpressionGroups(rule: CategoryRuleItem): RuleExpressionDisplayGroup[] {
    return buildRuleExpressionDisplayGroups(rule.rule_expression, {
        empty: tt('Empty'),
        raw: tt('Raw'),
    });
}

const ruleBuilderModel = computed({
    get: () => ({
        priority: ruleForm.value.priority,
        ruleExpression: ruleForm.value.rule_expression,
        regexEnabled: ruleForm.value.regex_enabled,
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
            rule_expression: value.ruleExpression,
            regex_enabled: value.regexEnabled,
            enabled: value.enabled,
        };
    },
});

function showSuccessMessage(message: string, options?: Record<string, unknown>): void {
    snackbar.value?.showMessage(message, options);
}

function openCreateDialog() {
    editingRule.value = null;
    editVersionError.value = null;
    ruleForm.value = { category_id: '', priority: 100, rule_expression: '', regex_enabled: false, enabled: true };
    showEditDialog.value = true;
}

function openEditDialog(item: CategoryRuleItem) {
    // Use the expression the builder displays after its initial composite repair.
    const displayedExpression = normalizeRuleExpressionForEditing(item.rule_expression || '');

    // Refreshing the list cannot change the version or baseline of an open draft.
    editingRule.value = { ...item, rule_expression: displayedExpression };
    editVersionError.value = isCategoryRuleVersion(item.version)
        ? null
        : tt('Unable to read the rule version. Refresh before editing.');
    ruleForm.value = {
        category_id: item.category_id ? String(item.category_id) : '',
        priority: item.priority,
        rule_expression: displayedExpression,
        regex_enabled: !!item.regex_enabled,
        enabled: !!item.enabled,
    };
    showEditDialog.value = true;
}

/**
 * 保存分类规则创建/编辑表单，并在服务端成功后刷新规则表和 overview 汇总。
 */
async function saveRule() {
    if (saving.value || editVersionError.value) return;

    const original = editingRule.value;
    saving.value = true;
    setErrorNotice(null);
    try {
        const payload = buildCategoryRulePayload(ruleForm.value, autoRuleName.value, {
            categoryRequired: tt('Category is required'),
            expressionRequired: tt('Expression is required'),
        });
        if (original) {
            const { category_id, priority, rule_expression, regex_enabled, enabled } = payload;
            const patch = buildVersionedCategoryRulePatch(
                original.version,
                { category_id, priority, rule_expression, regex_enabled, enabled },
                {
                    category_id: original.category_id ?? undefined,
                    priority: original.priority,
                    rule_expression: original.rule_expression.trim(),
                    regex_enabled: !!original.regex_enabled,
                    enabled: !!original.enabled,
                }
            );
            if (!patch) {
                showEditDialog.value = false;
                return;
            }
            requireApiSuccess(
                await services.updateCategoryRule(original.id, patch),
                tt('Failed to save rule')
            );
            showSuccessMessage('Rule updated');
        } else {
            requireApiSuccess(
                await services.createCategoryRule(payload),
                tt('Failed to save rule')
            );
            showSuccessMessage('Rule created');
        }
        showEditDialog.value = false;
        await refreshRuleTables();
    } catch (e: unknown) {
        if (original && isCategoryRuleVersionConflict(e)) {
            editVersionError.value = tt('This rule has changed. Refresh before editing.');
        } else {
            setErrorNotice(getRequestErrorMessage(e, tt('Failed to save rule')));
        }
    } finally {
        saving.value = false;
    }
}

function isRuleToggling(ruleId: number): boolean {
    return togglingRuleIds.value.includes(ruleId);
}

function setRuleToggling(ruleId: number, enabled: boolean): void {
    togglingRuleIds.value = enabled
        ? [...new Set([...togglingRuleIds.value, ruleId])]
        : togglingRuleIds.value.filter(item => item !== ruleId);
}

function getRuleUpdateError(updateError: unknown, fallback: string): string {
    return isCategoryRuleVersionConflict(updateError)
        ? tt('This rule has changed. Refresh before editing.')
        : getRequestErrorMessage(updateError, fallback);
}

async function toggleEnabled(item: CategoryRuleItem, nextEnabled: unknown) {
    if (isRuleToggling(item.id) || bulkOperating.value || !!nextEnabled === item.enabled) return;

    const patch = buildVersionedCategoryRulePatch(item.version, { enabled: !!nextEnabled }, { enabled: item.enabled });
    if (!patch) {
        setErrorNotice(tt('Unable to read the rule version. Refresh before editing.'));
        return;
    }

    setErrorNotice(null);
    setRuleToggling(item.id, true);
    try {
        requireApiSuccess(await services.updateCategoryRule(item.id, patch), tt('Failed to toggle rule'));
        await refreshRuleTables();
    } catch (e: unknown) {
        await refreshRuleTables();
        setErrorNotice(getRuleUpdateError(e, tt('Failed to toggle rule')));
    } finally {
        setRuleToggling(item.id, false);
    }
}

function isCategoryRuleTargetSelected(targetGroup: CategoryRuleTargetGroup): boolean {
    const ruleIds = getCategoryRuleTargetRuleIds(targetGroup);
    return ruleIds.length > 0 && ruleIds.every(ruleId => selectedRuleIdSet.value.has(ruleId));
}

function isCategoryRuleTargetPartiallySelected(targetGroup: CategoryRuleTargetGroup): boolean {
    const ruleIds = getCategoryRuleTargetRuleIds(targetGroup);
    return ruleIds.some(ruleId => selectedRuleIdSet.value.has(ruleId))
        && !isCategoryRuleTargetSelected(targetGroup);
}

/**
 * 按目标分类分组批量勾选规则，保留其他分组已选中的规则。
 */
function setCategoryRuleTargetSelected(targetGroup: CategoryRuleTargetGroup, selected: unknown): void {
    const nextSelectedRuleIds = new Set(selectedRuleIds.value);
    for (const ruleId of getCategoryRuleTargetRuleIds(targetGroup)) {
        if (selected) {
            nextSelectedRuleIds.add(ruleId);
        } else {
            nextSelectedRuleIds.delete(ruleId);
        }
    }

    selectedRuleIds.value = [...nextSelectedRuleIds];
}

/**
 * 批量勾选当前筛选和分页可见规则，避免隐藏规则被意外加入本次操作。
 */
function setVisibleRulesSelected(selected: unknown): void {
    const nextSelectedRuleIds = new Set(selectedRuleIds.value);
    for (const ruleId of visibleRuleIds.value) {
        if (selected) {
            nextSelectedRuleIds.add(ruleId);
        } else {
            nextSelectedRuleIds.delete(ruleId);
        }
    }

    selectedRuleIds.value = [...nextSelectedRuleIds];
}

function clearSelectedRules(): void {
    selectedRuleIds.value = [];
}

function getSelectedRuleIds(): number[] {
    const validRuleIds = new Set(categoryRules.value.map(item => item.id));
    return selectedRuleIds.value.filter(ruleId => validRuleIds.has(ruleId));
}

function pruneSelectedRuleIds(): void {
    const validSelectedRuleIds = getSelectedRuleIds();
    if (validSelectedRuleIds.length !== selectedRuleIds.value.length) {
        selectedRuleIds.value = validSelectedRuleIds;
    }
}

async function bulkUpdateSelectedRules(patch: Partial<Pick<CategoryRuleItem, 'enabled' | 'regex_enabled'>>) {
    if (bulkOperating.value) return;

    const targetRules = categoryRules.value.filter(rule => selectedRuleIds.value.includes(rule.id));
    if (targetRules.some(rule => !isCategoryRuleVersion(rule.version))) {
        setErrorNotice(tt('Unable to read the rule version. Refresh before editing.'));
        return;
    }

    const updates = targetRules.flatMap(rule => {
        const guardedPatch = buildVersionedCategoryRulePatch(rule.version, patch, {
            enabled: rule.enabled,
            regex_enabled: rule.regex_enabled,
        });
        return guardedPatch ? [{ id: rule.id, name: rule.name, guardedPatch }] : [];
    });
    if (!updates.length) return;

    bulkOperating.value = true;
    setErrorNotice(null);
    const fallback = tt('Failed to update selected rules');
    try {
        const results = await Promise.allSettled(updates.map(async ({ id, name, guardedPatch }) => {
            requireApiSuccess(await services.updateCategoryRule(id, guardedPatch), fallback);
            return { id, name };
        }));
        // A failed write does not undo siblings that the server already committed.
        await refreshRuleTables();
        const failedItems = results.flatMap((result, index) => result.status === 'rejected'
            ? [{ ruleId: updates[index]!.id, ruleName: updates[index]!.name, reason: result.reason as unknown }]
            : []);
        const failures = failedItems.map(item => item.reason);
        const successCount = results.length - failures.length;
        if (successCount > 0) {
            showSuccessMessage('Selected rules updated: {count}', { count: successCount });
        }
        if (failedItems.length) {
            setErrorNotice(
                getRuleUpdateError(failures.find(isCategoryRuleVersionConflict) ?? failures[0], fallback),
                failedItems.map(item => ({
                    ruleId: item.ruleId,
                    ruleName: item.ruleName,
                    message: getRuleUpdateError(item.reason, fallback),
                }))
            );
        }
    } finally {
        bulkOperating.value = false;
    }
}

// ── Delete ────────
const showDeleteDialog = ref(false);
const deletingRule = ref<CategoryRuleItem | null>(null);
const showBulkDeleteDialog = ref(false);

function confirmDelete(item: CategoryRuleItem) {
    deletingRule.value = item;
    showDeleteDialog.value = true;
}

/**
 * 删除当前确认弹窗中的单条分类规则，成功后刷新规则列表和概览。
 */
async function doDelete() {
    if (!deletingRule.value) return;
    deleting.value = true;
    setErrorNotice(null);
    try {
        requireApiSuccess(
            await services.deleteCategoryRule(deletingRule.value.id),
            tt('Failed to delete rule')
        );
        showDeleteDialog.value = false;
        showSuccessMessage('Rule deleted');
        await refreshRuleTables();
    } catch (e: unknown) {
        setErrorNotice(getRequestErrorMessage(e, tt('Failed to delete rule')));
    } finally {
        deleting.value = false;
    }
}

function confirmBulkDelete(): void {
    if (selectedRuleCount.value < 1) {
        return;
    }

    showBulkDeleteDialog.value = true;
}

/**
 * 等待独立删除全部结算，保留已成功结果并刷新权威规则列表。
 */
async function bulkDeleteSelectedRules() {
    const targetRuleIds = getSelectedRuleIds();
    if (targetRuleIds.length < 1 || bulkOperating.value) {
        return;
    }

    bulkOperating.value = true;
    setErrorNotice(null);
    const fallback = tt('Failed to delete selected rules');
    try {
        const ruleNamesById = new Map(categoryRules.value.map(rule => [rule.id, rule.name]));
        const results = await Promise.allSettled(targetRuleIds.map(async ruleId => {
            requireApiSuccess(await services.deleteCategoryRule(ruleId), fallback);
            return ruleId;
        }));
        const deletedIds = new Set(results.flatMap(result => result.status === 'fulfilled' ? [result.value] : []));
        const failedItems = results.flatMap((result, index) => result.status === 'rejected'
            ? [{
                ruleId: targetRuleIds[index]!,
                ruleName: ruleNamesById.get(targetRuleIds[index]!) || `#${targetRuleIds[index]!}`,
                reason: result.reason as unknown,
            }]
            : []);
        const failure = failedItems[0];
        // A failed sibling does not undo a committed deletion, even if refreshing fails.
        if (deletedIds.size > 0) {
            categoryRules.value = categoryRules.value.filter(rule => !deletedIds.has(rule.id));
            selectedRuleIds.value = selectedRuleIds.value.filter(ruleId => !deletedIds.has(ruleId));
            showSuccessMessage('Selected rules deleted: {count}', { count: deletedIds.size });
        }
        if (!failure) {
            showBulkDeleteDialog.value = false;
        }
        await refreshRuleTables();
        if (failure) {
            setErrorNotice(
                getRequestErrorMessage(failure.reason, fallback),
                failedItems.map(item => ({
                    ruleId: item.ruleId,
                    ruleName: item.ruleName,
                    message: getRequestErrorMessage(item.reason, fallback),
                }))
            );
        }
    } finally {
        bulkOperating.value = false;
    }
}

// ── Test ────────
const showTestDialog = ref(false);
const testRuleId = ref<number>(0);
const testRuleName = ref('');
const testContext = ref<CategoryRuleTestForm>(createDefaultCategoryRuleTestForm());
const testResult = ref<CategoryRuleTestResult | null>(null);

const testTransactionTypeOptions = computed(() => [
    { value: 'all', title: tt('All non-transfer types') },
    { value: 'expense', title: tt('Expense') },
    { value: 'income', title: tt('Income') },
    { value: 'transfer', title: tt('Transfer') },
    { value: 'investment', title: tt('Investment') },
]);

function formatCategoryTargetLabel(category?: string | null, subCategory?: string | null): string {
    return [category, subCategory].filter(Boolean).join(' / ');
}

const testArbitrationView = computed(() => {
    const arbitration = testResult.value?.arbitration;
    if (!arbitration) return null;
    let alertType: 'success' | 'info' | 'warning' = 'info';
    let headline = tt('No rule matched in arbitration');
    if (arbitration.status === 'matched') {
        alertType = arbitration.isTargetWinner ? 'success' : 'info';
        headline = arbitration.isTargetWinner
            ? tt('Current rule wins arbitration')
            : tt('Overridden by another rule');
    } else if (arbitration.status === 'abstained') {
        alertType = 'warning';
        headline = tt('Rule conflict abstained');
    }
    const selectedLabel = formatCategoryTargetLabel(arbitration.selectedCategory, arbitration.selectedSubCategory);
    const winnerLabel = arbitration.selectedRuleId !== null
        ? `#${arbitration.selectedRuleId}${selectedLabel ? ` (${selectedLabel})` : ''}`
        : '';
    const matchedRulesSummary = (arbitration.matchedRules || [])
        .map(rule => {
            const target = formatCategoryTargetLabel(rule.category, rule.subCategory);
            return `#${rule.ruleId} (${target ? `${target}, ` : ''}P${rule.priority})`;
        })
        .join(', ');
    return {
        alertType,
        headline,
        winnerLabel,
        conflictReason: arbitration.conflictReason || '',
        matchedRuleCount: arbitration.matchedRuleCount,
        matchedRulesSummary,
    };
});

function openTestDialog(item: CategoryRuleItem) {
    testRuleId.value = item.id;
    testRuleName.value = item.name;
    testContext.value = createDefaultCategoryRuleTestForm();
    testResult.value = null;
    showTestDialog.value = true;
}

/**
 * 调用只读测试端点验证分类规则是否命中文本，不改变规则应用统计。
 */
async function runTest() {
    if (!hasCategoryRuleTestContextInput(testContext.value)) return;
    testing.value = true;
    setErrorNotice(null);
    try {
        const result = requireApiSuccess<CategoryRuleTestResult>(
            await services.testCategoryRule(testRuleId.value, buildCategoryRuleTestContext(testContext.value)),
            tt('Test failed')
        );
        testResult.value = { ...result, matched: !!result?.matched };
    } catch (e: unknown) {
        testResult.value = null;
        setErrorNotice(getRequestErrorMessage(e, tt('Test failed')));
    } finally {
        testing.value = false;
    }
}

// ── Data fetching ────────
/**
 * 加载分类规则列表并归一前端展示字段，默认包含禁用规则。
 */
async function fetchCategoryRules() {
    try {
        const response = await services.getCategoryRules({ enabled_only: false });
        if (!response.data?.success) {
            throw new Error(response.data?.error || tt('Failed to load category rules'));
        }
        const result = response.data.result ?? [];
        categoryRules.value = result.map(item => normalizeCategoryRuleItem(item));
    } catch (e: unknown) {
        setErrorNotice(getRequestErrorMessage(e, tt('Failed to load category rules')));
    }
}

/**
 * 加载规则中心概览数据，合并学习规则、分类规则和周期规则数量。
 */
async function fetchOverview() {
    try {
        const result = requireApiSuccess<RuleCenterOverview>(
            await services.getRulesOverview(),
            tt('Failed to load rules overview')
        );
        if (result) {
            overview.value = {
                learningRules: result.learningRules ?? [],
                learningRuleCount: result.learningRuleCount ?? 0,
                categoryRuleCount: result.categoryRuleCount ?? 0,
                recurringRules: result.recurringRules ?? [],
                recurringRuleCount: result.recurringRuleCount ?? 0,
                totalRuleCount: result.totalRuleCount ?? 0,
            };
        }
    } catch (e: unknown) {
        setErrorNotice(getRequestErrorMessage(e, tt('Failed to load rules overview')));
    }
}

/**
 * 同步刷新规则表与 overview，供创建、编辑、删除和批量操作后复用。
 */
async function refreshRuleTables() {
    await Promise.all([
        fetchCategoryRules(),
        fetchOverview(),
    ]);
}

async function fetchAll() {
    loading.value = true;
    setErrorNotice(null);
    try {
        await Promise.all([
            fetchCategoryRules(),
            fetchOverview(),
            categoryStore.loadAllCategories({ force: false }),
        ]);
    } finally {
        loading.value = false;
    }
}

watch(
    () => [props.initTab, props.tabs] as const,
    ([initTab]) => {
        activeTab.value = normalizeTab(initTab);
    },
    { immediate: true }
);

watch(
    () => [
        rulePrimaryCategoryFilterKey.value,
        ruleExpressionFilterQuery.value,
        ruleExpressionFilterUseRegex.value,
        ruleRegexFilter.value,
        ruleEnabledFilter.value,
    ] as const,
    () => {
        rulePage.value = 1;
    }
);

watch(ruleItemsPerPage, () => {
    rulePage.value = 1;
});

watch(
    () => orderedCategoryRuleTargets.value.length,
    () => {
        if (rulePage.value > rulePageCount.value) {
            rulePage.value = rulePageCount.value;
        }
    }
);

watch(categoryRules, () => {
    pruneSelectedRuleIds();
});

onMounted(() => fetchAll());

defineExpose({
    refresh: fetchAll,
});
</script>

<style scoped>
.rule-center-panel--embedded {
    background: transparent;
}

.rule-center-active-filters {
    margin-bottom: 12px;
}

.rule-center-section-actions {
    flex: 0 0 auto;
}

.rule-center-table-toolbar--external {
    padding: 0;
}

.rule-center-table-toolbar--external .rule-center-section-actions {
    min-height: 32px;
}

.rule-center-section-title {
    min-height: 38px;
}

.rule-center-page-size {
    flex: 0 0 144px;
}

.rule-center-rules-table {
    table-layout: fixed;
}

.rule-center-rules-table :deep(table) {
    table-layout: fixed;
    width: 100%;
    min-width: 620px;
}

.rule-center-rules-table :deep(th),
.rule-center-rules-table :deep(td) {
    vertical-align: middle;
}

.rule-center-rules-table :deep(th) {
    border-bottom: 1px solid rgba(var(--v-border-color), var(--v-border-opacity)) !important;
    white-space: nowrap;
    text-align: center;
    padding-block: 10px;
    text-transform: none;
}

.rule-center-group-row {
    background: rgba(var(--v-theme-on-surface), 0.022);
    cursor: pointer;
    font-size: 0.9375rem;
}

.rule-center-group-row td {
    padding-block: 12px;
}

.rule-center-group-row:hover {
    background: rgba(var(--v-theme-on-surface), 0.045);
}

.rule-center-header-cell,
.rule-center-header-button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-height: 32px;
    width: 100%;
}

.rule-center-header-cell :deep(.v-selection-control),
.rule-center-column-select :deep(.v-selection-control),
.rule-center-column-select :deep(.v-checkbox-btn) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-height: 24px;
    height: 24px;
}

.rule-center-header-cell :deep(.v-checkbox-btn),
.rule-center-column-select :deep(.v-checkbox-btn) {
    --v-selection-control-size: 24px;
    width: 24px;
    min-width: 24px;
    margin-inline: auto;
}

.rule-center-header-cell :deep(.v-selection-control__input),
.rule-center-column-select :deep(.v-selection-control__input) {
    width: 24px;
    height: 24px;
    margin: 0;
}

.rule-center-header-cell :deep(.v-icon),
.rule-center-column-select :deep(.v-icon) {
    width: 22px;
    height: 22px;
    font-size: 22px;
}

.rule-center-column-select :deep(.v-selection-control__wrapper) {
    margin-inline: auto;
}

.rule-center-header-button {
    padding-inline: 4px !important;
    min-width: 0;
    text-transform: none;
    letter-spacing: normal;
    font-size: 0.75rem;
    font-weight: 600;
    color: rgba(var(--v-theme-on-surface), 0.68);
}

.rule-center-header-menu {
    max-width: min(360px, 90vw);
}

.rule-center-category-filter-menu {
    max-height: min(500px, calc(100vh - 160px));
    overflow-y: auto;
}

.rule-center-category-filter-group {
    min-height: 28px;
    font-size: 0.875rem;
    font-weight: 600;
    color: rgb(var(--v-theme-on-surface));
}

.rule-center-column-select {
    width: 42px;
    text-align: center;
    padding-inline: 4px !important;
}

.rule-center-column-category {
    width: 130px;
    padding-inline: 10px !important;
}

.rule-center-column-expression {
    width: auto;
    min-width: 175px;
    padding-inline: 10px !important;
}

.rule-center-column-regex {
    width: 74px;
    text-align: center;
    padding-inline: 6px !important;
}

.rule-center-column-enabled {
    width: 68px;
    text-align: center;
    padding-inline: 6px !important;
}

.rule-center-column-applied {
    width: 64px;
    text-align: center;
    padding-inline: 6px !important;
}

.rule-center-column-actions {
    width: 128px;
    text-align: center;
    padding-inline: 4px !important;
}

.rule-center-actions-row {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 2px;
    flex-wrap: nowrap;
}

.rule-center-actions-row :deep(.v-btn) {
    width: 32px;
    height: 32px;
    opacity: 0.86;
    transition: opacity 140ms ease, background-color 140ms ease;
}

.rule-center-actions-row :deep(.v-btn:hover),
.rule-center-actions-row :deep(.v-btn:focus-visible) {
    opacity: 1;
}

.rule-center-edit-dialog-content {
    max-height: min(64vh, 640px);
    overflow-y: auto;
}

.rule-center-edit-dialog-actions {
    align-items: center;
}

.rule-center-target-expression-line {
    min-height: 40px;
    padding-block: 8px;
}

.rule-center-target-expression-line--center {
    display: flex;
    align-items: center;
    justify-content: center;
}

.rule-center-empty-row:hover {
    background: transparent !important;
}

.rule-center-empty-cell {
    padding: 0 !important;
    border-bottom: 0 !important;
    background: transparent !important;
}

.rule-center-pagination {
    border-top: 1px solid rgba(var(--v-theme-on-surface), 0.08);
}

@media (max-width: 1559px) {
    .rule-center-column-select {
        width: 38px;
    }

    .rule-center-column-category {
        width: 118px;
        padding-inline: 8px !important;
    }

    .rule-center-column-expression {
        min-width: 150px;
        padding-inline: 8px !important;
    }

    .rule-center-column-regex {
        width: 68px;
        padding-inline: 4px !important;
    }

    .rule-center-column-enabled {
        width: 62px;
        padding-inline: 4px !important;
    }

    .rule-center-column-applied {
        width: 58px;
        padding-inline: 4px !important;
    }

    .rule-center-column-actions {
        width: 118px;
    }
}

@media (max-width: 960px) {
    .rule-center-rules-table {
        table-layout: auto;
    }
}
</style>
