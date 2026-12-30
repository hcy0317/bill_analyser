<template>
    <v-alert
        v-if="reclassifyDiffSummary && reclassifyDiffSummary.changedRowCount > 0"
        data-testid="reclassify-diff-summary"
        type="info"
        variant="tonal"
        density="compact"
        closable
        class="mb-2"
        @click:close="reclassifyDiffSummary = null"
    >
        <div class="font-weight-medium">
            {{ tt('Reclassify Changes Summary') }} ({{ reclassifyDiffSummary.changedRowCount }}/{{ reclassifyDiffSummary.totalConfirmed }})
        </div>
        <div class="text-caption mt-1">
            <div v-for="entry in reclassifyDiffSummary.entries.slice(0, 5)" :key="entry.previewId">
                #{{ entry.previewId }}:
                <span v-if="entry.categoryChange">
                    {{ tt('Category') }} {{ entry.categoryChange.before || tt('Unassigned') }} → {{ entry.categoryChange.after || tt('Unassigned') }}
                </span>
                <span v-if="entry.sourceAccountChange" class="ms-2">
                    {{ tt('Source Account') }} {{ entry.sourceAccountChange.before || tt('Unassigned') }} → {{ entry.sourceAccountChange.after || tt('Unassigned') }}
                </span>
                <span v-if="entry.destinationAccountChange" class="ms-2">
                    {{ tt('Destination Account') }} {{ entry.destinationAccountChange.before || tt('Unassigned') }} → {{ entry.destinationAccountChange.after || tt('Unassigned') }}
                </span>
            </div>
        </div>
    </v-alert>
    <v-data-table data-testid="desktop.import.preview.table" fixed-header fixed-footer show-select
        :multi-sort="!serverPagedMode"
        density="compact" :item-value="getImportTransactionRowKey"
        :class="{ 'import-transaction-table': true, 'disabled': !!disabled }"
        :height="importTransactionsTableHeight"
        :headers="importTransactionHeaders"
        :items="tableTransactions"
        :no-data-text="tt('No data to import')"
        :items-per-page="tableItemsPerPage"
        :page="tablePage"
        :sort-by="tableSortBy"
        @update:sort-by="updatePreviewTableSort"
    >
        <template #header.data-table-select>
            <v-checkbox readonly class="always-cursor-pointer"
                        density="compact" width="28"
                        :disabled="!!disabled || selectionInteractionBusy"
                        :indeterminate="anyButNotAllTransactionSelected"
                        v-model="allTransactionSelected"
            >
                <v-menu activator="parent" location="bottom">
                    <v-list>
                        <v-list-item :prepend-icon="mdiSelectAll"
                                     :title="tt('Select All Valid Items')"
                                     :disabled="!!disabled || selectionInteractionBusy"
                                     @click="selectAllValid"></v-list-item>
                        <v-list-item :prepend-icon="mdiSelectAll"
                                     :title="tt('Select All Invalid Items')"
                                     :disabled="!!disabled || selectionInteractionBusy"
                                     @click="selectAllInvalid"></v-list-item>
                        <v-list-item :prepend-icon="mdiMessageAlertOutline"
                                     :title="getSelectAllAnnotationText()"
                                     :disabled="!!disabled || selectionInteractionBusy"
                                     @click="selectAllNeedsAnnotation"></v-list-item>
                        <v-divider class="my-2"/>
                        <v-list-item :prepend-icon="mdiSelectAll"
                                     :title="tt('Select All')"
                                     :disabled="!!disabled || selectionInteractionBusy"
                                     @click="selectAll"></v-list-item>
                        <v-list-item :prepend-icon="mdiSelect"
                                     :title="tt('Select None')"
                                     :disabled="!!disabled || selectionInteractionBusy"
                                     @click="selectNone"></v-list-item>
                        <v-list-item :prepend-icon="mdiSelectInverse"
                                     :title="tt('Invert Selection')"
                                     :disabled="!!disabled || selectionInteractionBusy"
                                     @click="selectInvert"></v-list-item>
                        <v-divider class="my-2"/>
                        <v-list-item :prepend-icon="mdiSelectAll"
                                     :title="tt('Select All in This Page')"
                                     :disabled="!!disabled || selectionInteractionBusy"
                                     @click="selectAllInThisPage"></v-list-item>
                        <v-list-item :prepend-icon="mdiSelect"
                                     :title="tt('Select None in This Page')"
                                     :disabled="!!disabled || selectionInteractionBusy"
                                     @click="selectNoneInThisPage"></v-list-item>
                        <v-list-item :prepend-icon="mdiSelectInverse"
                                     :title="tt('Invert Selection in This Page')"
                                     :disabled="!!disabled || selectionInteractionBusy"
                                     @click="selectInvertInThisPage"></v-list-item>
                    </v-list>
                </v-menu>
            </v-checkbox>
        </template>
        <template #item.data-table-select="{ item }">
            <v-checkbox density="compact"
                        :color="!item.valid ? 'error' : 'primary'"
                        :disabled="!!disabled || selectionInteractionBusy"
                        :model-value="item.selected" @update:model-value="updateTransactionSelection(item, !!$event)"></v-checkbox>
        </template>
        <template #item.valid="{ item }">
            <div class="d-flex align-center ga-1">
            <v-icon size="small" :class="{ 'text-error': !item.valid }"
                :disabled="!!disabled || isReclassifying"
                :icon="editingTransaction === item ? mdiCheck : mdiPencilOutline"
                @click="editTransaction(item)">
            </v-icon>
            <v-icon v-if="item.isManuallyAnnotated"
                size="small"
                color="info"
                :icon="mdiAccountEditOutline"
                :title="getManuallyAnnotatedText()">
            </v-icon>
            <v-icon v-if="needsAnnotation(item)"
                size="small"
                color="warning"
                :icon="mdiMessageAlertOutline"
                :title="getAnnotationSummary(item)">
            </v-icon>
            </div>
        </template>
        <template #item.time="{ item }">
            <span>{{ getDisplayDateTime(item) }}</span>
            <v-chip class="ms-1" variant="flat" color="grey" size="x-small"
                    v-if="item.utcOffset !== currentTimezoneOffsetMinutes">{{ getDisplayTimezone(item) }}</v-chip>
        </template>
        <template #item.parserId="{ item }">
            <import-preview-signal-cell
                :view-model="getImportPreviewSignalViewModel(item)"
                :disabled="!!disabled || isReclassifying"
                :has-session="!!props.sessionId"
                :row-busy="isPreviewMatchingDecisionBusy(getPreviewId(item))"
                :transfer-busy="isTransferDecisionBusy(item)"
                :learning-busy="isLearningDecisionBusy(item)"
                :llm-busy="isLLMDecisionBusy(item)"
                @review-transfer="reviewTransferSuggestion(item, $event)"
                @review-learning="reviewLearningSuggestion(item, $event)"
                @review-llm="reviewLLMRecommendation(item, $event)"
                @open-history-detail="openHistoryBillDetail"
                @open-recurring="openRecurringCandidateDialog(item)"
                @clear-recurring="clearRecurringMatch(item)"
            />
        </template>
        <!-- v6.77: 类型列 - 支持编辑模式切换 -->
        <template #item.type="{ item }">
            <!-- 非编辑状态：显示类型标签；解析器/匹配/投资/标注等信号在信号列展示 -->
            <div v-if="editingTransaction !== item" :key="`type-view-${item.index}`">
                <v-chip label color="secondary" variant="outlined" size="x-small" v-if="item.type === TransactionType.ModifyBalance">{{ tt('Modify Balance') }}</v-chip>
                <v-chip label class="text-income" variant="outlined" size="x-small" v-else-if="item.type === TransactionType.Income">{{ tt('Income') }}</v-chip>
                <v-chip label class="text-expense" variant="outlined" size="x-small" v-else-if="item.type === TransactionType.Expense">{{ tt('Expense') }}</v-chip>
                <v-chip label color="primary" variant="outlined" size="x-small" v-else-if="item.type === TransactionType.Transfer">{{ tt('Transfer') }}</v-chip>
                <v-chip label color="warning" variant="outlined" size="x-small" v-else-if="item.type === TransactionType.Investment">{{ tt('Investment') }}</v-chip>
                <v-chip label color="default" variant="outlined" size="x-small" v-else>{{ tt('Unknown') }}</v-chip>
            </div>
            <!-- 编辑状态：类型选择器（余额调整类型不可编辑） -->
            <div style="width: 120px" v-else :key="`type-edit-${item.index}`">
                <v-select
                    density="compact"
                    variant="plain"
                    hide-details
                    :disabled="!!disabled || item.type === TransactionType.ModifyBalance"
                    :items="transactionTypeOptions"
                    item-title="text"
                    item-value="value"
                    v-model="item.type"
                    @update:model-value="onTransactionTypeChange(item)"
                ></v-select>
            </div>
        </template>
        <template #item.actualCategoryName="{ item }">
            <!-- 非编辑状态或余额调整类型：显示分类名称 -->
            <!-- 使用 v-if 避免创建不必要的复杂组件实例 -->
            <div class="d-flex align-center" v-if="editingTransaction !== item || item.type === TransactionType.ModifyBalance" :key="`cat-view-${item.index}`">
                <span v-if="item.type === TransactionType.ModifyBalance">-</span>
                <ItemIcon size="24px" icon-type="category"
                          :icon-id="allCategoriesMap[item.categoryId]?.icon ?? ''"
                          :color="allCategoriesMap[item.categoryId]?.color ?? ''"
                          v-if="item.type !== TransactionType.ModifyBalance && item.categoryId && item.categoryId !== '0' && allCategoriesMap[item.categoryId]"></ItemIcon>
                <span class="ms-2" v-if="item.type !== TransactionType.ModifyBalance && item.categoryId && item.categoryId !== '0' && allCategoriesMap[item.categoryId]">
                                    {{ allCategoriesMap[item.categoryId]?.name }}
                                </span>
                <div class="text-error font-italic" v-else-if="item.type !== TransactionType.ModifyBalance && (!item.categoryId || item.categoryId === '0' || !allCategoriesMap[item.categoryId])">
                    <v-icon class="me-1" :icon="mdiAlertOutline"/>
                    <span>{{ item.originalCategoryName }}</span>
                </div>
            </div>
            <!-- 编辑状态：统一分类选择器（根据交易类型动态选择分类列表） -->
            <!-- 使用 v-if 确保只有当前编辑行才创建选择器组件，避免同时创建大量组件实例 -->
            <div style="width: 260px" v-if="editingTransaction === item && item.type !== TransactionType.ModifyBalance" :key="`cat-edit-${item.index}`">
                <two-column-select density="compact" variant="plain"
                                   primary-key-field="id" primary-value-field="id" primary-title-field="name"
                                   primary-icon-field="icon" primary-icon-type="category" primary-color-field="color"
                                   primary-hidden-field="hidden" primary-sub-items-field="subCategories"
                                   secondary-key-field="id" secondary-value-field="id" secondary-title-field="name"
                                   secondary-icon-field="icon" secondary-icon-type="category" secondary-color-field="color"
                                   secondary-hidden-field="hidden"
                                   :disabled="!!disabled || !hasAvailableCategoriesForType(item.type)"
                                   :enable-filter="true" :filter-placeholder="tt('Find category')" :filter-no-items-text="tt('No available category')"
                                   :primary-action-title="tt('Add Primary Category')"
                                   :secondary-action-title="tt('Add Secondary Category')"
                                   :secondary-action-disabled="!hasAvailableCategoriesForType(item.type)"
                                   :show-selection-primary-text="true"
                                   :custom-selection-primary-text="getCategoryPrimaryText(item)"
                                   :custom-selection-secondary-text="getCategorySecondaryText(item)"
                                   :placeholder="tt('Category')"
                                   :items="getCategoriesForType(item.type)"
                                   v-model="item.categoryId"
                                   @update:model-value="onTransactionDataDraftChange(item)"
                                   @primary-action="quickCreatePrimaryCategory(item)"
                                   @secondary-action="quickCreateSecondaryCategory(item, $event)">
                </two-column-select>
            </div>
        </template>
        <template #no-data>
            <div v-if="hasActivePreviewFilters" class="finance-empty-stage finance-empty-stage--table" data-testid="import-preview-filtered-empty">
                <div class="finance-empty-stage__title">{{ tt('No results') }}</div>
                <div class="finance-empty-stage__actions">
                    <v-btn
                        size="small"
                        variant="outlined"
                        color="default"
                        data-testid="import-preview-clear-filters"
                        :disabled="!!disabled || isReclassifying"
                        @click="clearAllPreviewFilters"
                    >
                        {{ tt('Clear All Filters') }}
                    </v-btn>
                </div>
            </div>
            <div v-else class="py-6 text-medium-emphasis">{{ tt('No data to import') }}</div>
        </template>
        <template #item.sourceAmountCents="{ item }">
            <!-- 非编辑状态：显示金额 -->
            <div class="d-flex align-center finance-tabular text-no-wrap" v-if="editingTransaction !== item" :key="`amount-view-${item.index}`">
                <span>{{ getTransactionDisplayAmount(item) }}</span>
                <v-icon class="icon-with-direction mx-1" size="13" :icon="mdiArrowRight" v-if="requiresDestinationAccount(item) && item.sourceAccountId !== item.destinationAccountId"></v-icon>
                <span v-if="requiresDestinationAccount(item) && item.sourceAccountId !== item.destinationAccountId">{{ getTransactionDisplayDestinationAmount(item) }}</span>
            </div>
            <!-- 编辑状态：金额输入框 -->
            <div class="d-flex align-center" :style="`width: ${requiresDestinationAccount(item) && item.sourceAccountId !== item.destinationAccountId ? 250 : 100}px`" v-else :key="`amount-edit-${item.index}`">
                <amount-input density="compact" variant="plain"
                              persistent-placeholder
                              :currency="item.originalSourceAccountCurrency || defaultCurrency"
                              :show-currency="true"
                              :disabled="!!disabled"
                              :placeholder="tt('Amount')"
                              v-model="item.sourceAmountCents" @update:model-value="onTransactionDataDraftChange(item)"/>
                <v-icon class="icon-with-direction mx-1" size="13" :icon="mdiArrowRight" v-if="requiresDestinationAccount(item) && item.sourceAccountId !== item.destinationAccountId"></v-icon>
                <amount-input density="compact" variant="plain"
                              persistent-placeholder
                              :currency="item.originalDestinationAccountCurrency || defaultCurrency"
                              :show-currency="true"
                              :disabled="!!disabled"
                              :placeholder="tt('Destination Amount')"
                              v-model="item.destinationAmountCents" @update:model-value="onTransactionDataDraftChange(item)"
                              v-if="requiresDestinationAccount(item) && item.sourceAccountId !== item.destinationAccountId"/>
            </div>
        </template>
        <template #item.actualSourceAccountName="{ item }">
            <!-- 非编辑状态：显示账户名称 -->
            <div class="d-flex align-center" v-if="editingTransaction !== item" :key="`account-view-${item.index}`">
                <span v-if="item.sourceAccountId && item.sourceAccountId !== '0' && allAccountsMap[item.sourceAccountId]">{{ allAccountsMap[item.sourceAccountId]?.name }}</span>
                <div class="text-error font-italic" v-else>
                    <v-icon class="me-1" :icon="mdiAlertOutline"/>
                    <span>{{ item.originalSourceAccountName }}</span>
                </div>
                <v-icon class="icon-with-direction mx-1" size="13" :icon="mdiArrowRight" v-if="requiresDestinationAccount(item)"></v-icon>
                <span v-if="requiresDestinationAccount(item) && item.destinationAccountId && item.destinationAccountId !== '0' && allAccountsMap[item.destinationAccountId]">{{allAccountsMap[item.destinationAccountId]?.name }}</span>
                <div class="text-error font-italic" v-else-if="requiresDestinationAccount(item) && (!item.destinationAccountId || item.destinationAccountId === '0' || !allAccountsMap[item.destinationAccountId])">
                    <v-icon class="me-1" :icon="mdiAlertOutline"/>
                    <span>{{ item.originalDestinationAccountName }}</span>
                </div>
            </div>
            <!-- 编辑状态：账户选择器 -->
            <div class="d-flex align-center" :style="`width: ${requiresDestinationAccount(item) ? 450 : 200}px`" v-else :key="`account-edit-${item.index}`">
                <two-column-select density="compact" variant="plain"
                                   primary-key-field="id" primary-value-field="category"
                                   primary-title-field="name" primary-footer-field="displayBalance"
                                   primary-icon-field="icon" primary-icon-type="account"
                                   primary-sub-items-field="accounts"
                                   :primary-title-i18n="true"
                                   secondary-key-field="id" secondary-value-field="id"
                                   secondary-title-field="name" secondary-footer-field="displayBalance"
                                   secondary-icon-field="icon" secondary-icon-type="account" secondary-color-field="color"
                                   :disabled="!!disabled || !allVisibleAccounts.length"
                                   :enable-filter="true" :filter-placeholder="tt('Find account')" :filter-no-items-text="tt('No available account')"
                                   :secondary-action-title="tt('Add Account')"
                                   :custom-selection-primary-text="getSourceAccountDisplayName(item)"
                                   :placeholder="getSourceAccountTitle(item)"
                                   :items="allVisibleCategorizedAccounts"
                                   v-model="item.sourceAccountId"
                                   @update:model-value="onTransactionDataDraftChange(item)"
                                   @secondary-action="quickCreateAccount(item, 'source', $event)">
                </two-column-select>
                <v-icon class="icon-with-direction mx-1" size="13" :icon="mdiArrowRight" v-if="requiresDestinationAccount(item)"></v-icon>
                <two-column-select density="compact" variant="plain"
                                   primary-key-field="id" primary-value-field="category"
                                   primary-title-field="name" primary-footer-field="displayBalance"
                                   primary-icon-field="icon" primary-icon-type="account"
                                   primary-sub-items-field="accounts"
                                   :primary-title-i18n="true"
                                   secondary-key-field="id" secondary-value-field="id"
                                   secondary-title-field="name" secondary-footer-field="displayBalance"
                                   secondary-icon-field="icon" secondary-icon-type="account" secondary-color-field="color"
                                   :disabled="!!disabled || !allVisibleAccounts.length"
                                   :enable-filter="true" :filter-placeholder="tt('Find account')" :filter-no-items-text="tt('No available account')"
                                   :secondary-action-title="tt('Add Account')"
                                   :custom-selection-primary-text="getDestinationAccountDisplayName(item)"
                                   :placeholder="getDestinationAccountTitle(item)"
                                   :items="allVisibleCategorizedAccounts"
                                   v-model="item.destinationAccountId"
                                   @update:model-value="onTransactionDataDraftChange(item)"
                                   @secondary-action="quickCreateAccount(item, 'destination', $event)"
                                   v-if="requiresDestinationAccount(item)">
                </two-column-select>
            </div>
        </template>
        <template #item.geoLocation="{ item }">
            <span v-if="item.geoLocation">{{ `(${formatCoordinate(item.geoLocation, coordinateDisplayType)})` }}</span>
            <span v-else-if="!item.geoLocation">{{ tt('None') }}</span>
        </template>
        <template #item.tagIds="{ item }">
            <!-- 非编辑状态：显示标签 -->
            <div v-if="editingTransaction !== item" :key="`tags-view-${item.index}`">
                <v-chip class="transaction-tag" size="small"
                        :class="{ 'font-italic': !tagId || tagId === '0' || !allTagsMap[tagId] }"
                        :prepend-icon="tagId && tagId !== '0' && allTagsMap[tagId] ? mdiPound : mdiAlertOutline"
                        :color="tagId && tagId !== '0' && allTagsMap[tagId] ? 'default' : 'error'"
                        :text="tagId && tagId !== '0' && allTagsMap[tagId] ? allTagsMap[tagId].name : item.originalTagNames[index]" :title="tagId && tagId !== '0' && allTagsMap[tagId] ? allTagsMap[tagId].name : item.originalTagNames[index]" :aria-label="tagId && tagId !== '0' && allTagsMap[tagId] ? allTagsMap[tagId].name : item.originalTagNames[index]"
                        :key="tagId"
                        v-for="(tagId, index) in item.tagIds"/>
                <v-chip class="transaction-tag" size="small"
                        :text="tt('None')" :title="tt('None')" :aria-label="tt('None')"
                        v-if="!item.tagIds || !item.tagIds.length"/>
            </div>
            <!-- 编辑状态：标签选择器 -->
            <div style="width: 200px" v-else :key="`tags-edit-${item.index}`">
                <v-autocomplete
                    item-title="name"
                    item-value="id"
                    auto-select-first
                    persistent-placeholder
                    multiple
                    chips
                    closable-chips
                    density="compact" variant="plain"
                    :disabled="!!disabled"
                    :placeholder="tt('None')"
                    :items="allTags"
                    :no-data-text="tt('No available tag')"
                    v-model="editingTags" @update:model-value="cacheEditingTagsDraft(item)"
                >
                    <template #chip="{ props, index }">
                        <v-chip class="transaction-tag" :class="{ 'font-italic': !isTagValid(editingTags, index) }"
                                :prepend-icon="isTagValid(editingTags, index) ? mdiPound : mdiAlertOutline"
                                :color="isTagValid(editingTags, index) ? 'default' : 'error'" :text="isTagValid(editingTags, index) ? allTagsMap[editingTags[index] as string]?.name : item.originalTagNames[index]" :title="isTagValid(editingTags, index) ? allTagsMap[editingTags[index] as string]?.name : item.originalTagNames[index]" :aria-label="isTagValid(editingTags, index) ? allTagsMap[editingTags[index] as string]?.name : item.originalTagNames[index]"
                                v-bind="props"/>
                    </template>
                    <template #item="{ props, item }">
                        <v-list-item :value="item.value" v-bind="props" v-if="!item.raw.hidden">
                            <template #title>
                                <v-list-item-title>
                                    <div class="d-flex align-center">
                                        <v-icon size="20" start :icon="mdiPound"/>
                                        <span>{{ item.title }}</span>
                                    </div>
                                </v-list-item-title>
                            </template>
                        </v-list-item>
                    </template>
                </v-autocomplete>
            </div>
        </template>
        <!-- v6.32新增: 交易对方列 -->
        <template #item.counterparty="{ item }">
            <span v-if="editingTransaction !== item" :key="`counterparty-view-${item.index}`" class="import-preview-cell-text import-preview-cell-text--counterparty" :title="item.counterparty || undefined">{{ item.counterparty || '-' }}</span>
            <div v-else :key="`counterparty-edit-${item.index}`">
                <v-text-field style="width: 150px" type="text"
                              density="compact" variant="plain"
                              persistent-placeholder
                              :placeholder="tt('Counterparty')"
                              :disabled="!!disabled"
                              v-model="item.counterparty" @update:model-value="onTransactionDataDraftChange(item)" />
            </div>
        </template>
        <!-- v6.32新增: 支付方式列 -->
        <template #item.paymentMethod="{ item }">
            <span v-if="editingTransaction !== item" :key="`paymentMethod-view-${item.index}`" class="import-preview-cell-text import-preview-cell-text--payment" :title="item.paymentMethod || undefined">{{ item.paymentMethod || '-' }}</span>
            <div v-else :key="`paymentMethod-edit-${item.index}`">
                <v-text-field style="width: 150px" type="text"
                              density="compact" variant="plain"
                              persistent-placeholder
                              :placeholder="tt('Payment Method')"
                              :disabled="!!disabled"
                              v-model="item.paymentMethod" @update:model-value="onTransactionDataDraftChange(item)" />
            </div>
        </template>
        <template #item.comment="{ item }">
            <span v-if="editingTransaction !== item" :key="`comment-view-${item.index}`" class="import-preview-cell-text import-preview-cell-text--comment" :title="item.comment || undefined">{{ item.comment || '' }}</span>
            <div v-else :key="`comment-edit-${item.index}`">
                <v-text-field style="width: 200px" type="text"
                              density="compact" variant="plain"
                              persistent-placeholder
                              :placeholder="tt('Description')"
                              :disabled="!!disabled"
                              v-model="item.comment" @update:model-value="onTransactionDataDraftChange(item)" />
            </div>
            <div class="text-caption text-medium-emphasis" v-if="item.matching?.transfer_review?.read_only === true">{{ tt(item.matching.transfer_review.reason) }}</div>
        </template>
        <template #bottom>
            <div v-if="importTransactions">
                <div class="title-and-toolbar d-flex align-center text-no-wrap mt-2">
                    <span class="finance-tabular" :class="{ 'text-error': selectedInvalidTransactionCount > 0 }">
                        {{ tt('format.misc.selectedCount', { count: getDisplayCount(selectedImportTransactionCount), totalCount: getDisplayCount(totalImportTransactionCount) }) }}
                    </span>
                    <v-chip class="ms-3"
                            color="warning"
                            variant="tonal"
                            size="small"
                            v-if="annotationTransactionCount > 0">
                        {{ getNeedsAnnotationText() }} {{ getDisplayCount(annotationTransactionCount) }}
                    </v-chip>
                    <v-chip class="ms-3"
                            color="warning"
                            variant="tonal"
                            size="small"
                            :prepend-icon="mdiAlertOutline"
                            v-if="selectedVisibleHistoryRewriteOperationCount > 0">
                        {{ tt('History Rewrite') }} {{ getDisplayCount(selectedVisibleHistoryRewriteOperationCount) }}
                    </v-chip>
                    <v-btn class="ms-2"
                           v-if="aiAnnotationEnabled"
                           density="compact"
                           variant="tonal"
                           color="warning"
                           :disabled="!!disabled || isReclassifying || selectedAnnotationTransactionCount < 1"
                           :prepend-icon="mdiMessageAlertOutline"
                           @click="openAnnotationDialog">
                        {{ getAnnotationActionText() }}
                    </v-btn>

                    <!-- 导入会话主操作 -->
                    <v-btn-group class="ms-4" density="compact" variant="outlined" color="primary">
                        <!-- v6.56: 移除选择限制，重新分类按钮始终可点击 -->
                        <v-btn :disabled="!!disabled || isReclassifying"
                               :prepend-icon="mdiAutoFix"
                               @click="reclassifySelected">
                            {{ tt('Reclassify') }}
                        </v-btn>
                        <v-btn :disabled="!!disabled || isReclassifying || llmPreviewRecommending || totalImportTransactionCount < 1 || !props.sessionId"
                               :prepend-icon="mdiStar"
                               @click="applyLLMPreviewRecommendations">
                            {{ tt('Apply LLM Suggestions') }}
                        </v-btn>
                        <v-btn :disabled="!!disabled || isReclassifying || llmSessionAnalyzing || totalImportTransactionCount < 1 || !props.sessionId"
                               :prepend-icon="mdiAutoFix"
                               @click="analyzeSelectedPreviewWithLLM">
                            {{ tt('Generate LLM Rule Candidates') }}
                        </v-btn>
                        <v-btn :disabled="!!disabled || isReclassifying || totalImportTransactionCount < 1 || !props.sessionId"
                               :prepend-icon="mdiSchoolOutline"
                               @click="promoteSelectedToLongTermLearning">
                            {{ tt('Save as Long-term Learning') }}
                        </v-btn>
                    </v-btn-group>
                    <v-btn class="ms-2"
                           density="compact"
                           variant="text"
                           color="secondary"
                           :disabled="!!disabled || isReclassifying"
                           :prepend-icon="mdiTagMultiple"
                           @click="openCategoryManagement">
                        {{ tt('Manage Categories') }}
                    </v-btn>
                    <v-btn class="ms-1"
                           density="compact"
                           variant="text"
                           color="secondary"
                           :disabled="!!disabled || isReclassifying"
                           :prepend-icon="mdiWallet"
                           @click="openAccountManagement">
                        {{ tt('Manage Accounts') }}
                    </v-btn>

                    <v-spacer v-if="totalImportTransactionCount > 10"/>
                    <span v-if="totalImportTransactionCount > 10">{{ tt('Transactions Per Page') }}</span>
                    <v-select class="ms-2" density="compact" max-width="100"
                              item-title="name"
                              item-value="value"
                              :disabled="!!disabled || isReclassifying"
                              :items="importTransactionsTablePageOptions"
                              :model-value="countPerPage"
                              @update:model-value="updatePreviewTablePageSize"
                              v-if="totalImportTransactionCount > 10"
                    />
                    <pagination-buttons density="compact"
                                        :disabled="!!disabled || isReclassifying"
                                        :totalPageCount="totalPageCount"
                                        :model-value="currentPage"
                                        @update:model-value="updatePreviewTablePage"
                                        v-if="totalImportTransactionCount > 10"></pagination-buttons>
                </div>
            </div>
        </template>
    </v-data-table>

    <!-- 批量编辑分类对话框 -->
    <v-dialog width="640" v-model="showBatchCategoryDialog">
        <v-card class="pa-4">
            <v-card-title class="text-center">
                <h4 class="text-h5">{{ tt('Edit Category for Selected') }}</h4>
            </v-card-title>
            <v-card-text>
                <p class="text-body-2 text-medium-emphasis mb-4">
                    {{ tt('format.misc.selectedCount', { count: selectedImportTransactionCount, totalCount: totalImportTransactionCount }) }}
                </p>
                <!-- 分类类型选择 -->
                <v-select
                    :label="tt('Transaction Type')"
                    :items="batchCategoryTypeOptions"
                    item-title="name"
                    item-value="value"
                    v-model="batchCategoryType"
                    class="mb-4"
                />
                <!-- 分类选择器 -->
                <two-column-select
                    :label="tt('Category')"
                    :placeholder="tt('Select Category')"
                    :items="getBatchCategoryItems()"
                    primary-key-field="id"
                    primary-value-field="id"
                    primary-title-field="name"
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
                    :enable-filter="true"
                    :filter-placeholder="tt('Find category')"
                    v-model="batchCategoryId"
                />
            </v-card-text>
            <v-card-actions class="justify-center gap-4">
                <v-btn color="primary" :disabled="!batchCategoryId" @click="applyBatchCategory">
                    {{ tt('Apply') }}
                </v-btn>
                <v-btn color="secondary" variant="tonal" @click="showBatchCategoryDialog = false">
                    {{ tt('Cancel') }}
                </v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>

    <!-- 批量编辑账户对话框 -->
    <v-dialog width="640" v-model="showBatchAccountDialog">
        <v-card class="pa-4">
            <v-card-title class="text-center">
                <h4 class="text-h5">{{ tt('Edit Account for Selected') }}</h4>
            </v-card-title>
            <v-card-text>
                <p class="text-body-2 text-medium-emphasis mb-4">
                    {{ tt('format.misc.selectedCount', { count: selectedImportTransactionCount, totalCount: totalImportTransactionCount }) }}
                </p>
                <!-- 账户选择器 -->
                <icon-select
                    :label="tt('Account')"
                    :placeholder="tt('Select Account')"
                    :items="availableAccounts"
                    item-value-field="id"
                    item-title-field="name"
                    item-icon-field="icon"
                    item-icon-type="account"
                    item-color-field="color"
                    item-hidden-field="hidden"
                    :enable-filter="true"
                    :filter-placeholder="tt('Find account')"
                    v-model="batchAccountId"
                />
            </v-card-text>
            <v-card-actions class="justify-center gap-4">
                <v-btn color="primary" :disabled="!batchAccountId" @click="applyBatchAccount">
                    {{ tt('Apply') }}
                </v-btn>
                <v-btn color="secondary" variant="tonal" @click="showBatchAccountDialog = false">
                    {{ tt('Cancel') }}
                </v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>

    <v-dialog width="640" v-model="showCustomDescriptionDialog">
        <v-card class="pa-2 pa-sm-4 pa-md-4">
            <template #title>
                <div class="d-flex align-center justify-center">
                    <h4 class="text-h4">{{ tt('Filter Description') }}</h4>
                </div>
            </template>
            <v-card-text class="mb-md-4 w-100 d-flex justify-center">
                <v-text-field
                    type="text"
                    persistent-placeholder
                    :label="tt('Description')"
                    :placeholder="tt('Description')"
                    v-model="currentDescriptionFilterValue"
                />
            </v-card-text>
            <v-card-text class="overflow-y-visible">
                <div class="w-100 d-flex justify-center gap-4">
                    <v-btn :disabled="!currentDescriptionFilterValue || isReclassifying" @click="showCustomDescriptionDialog = false; filters.description = currentDescriptionFilterValue">{{ tt('OK') }}</v-btn>
                    <v-btn color="secondary" variant="tonal" @click="showCustomDescriptionDialog = false; currentDescriptionFilterValue = ''">{{ tt('Cancel') }}</v-btn>
                </div>
            </v-card-text>
        </v-card>
    </v-dialog>

    <date-range-selection-dialog :title="tt('Custom Date Range')"
                                 :min-time="filters.minDatetime"
                                 :max-time="filters.maxDatetime"
                                 v-model:show="showCustomDateRangeDialog"
                                 @dateRange:change="changeCustomDateFilter"
                                 @error="onShowDateRangeError" />
    <batch-replace-dialog ref="batchReplaceDialog" />
    <batch-replace-all-types-dialog ref="batchReplaceAllTypesDialog" />
    <batch-create-dialog ref="batchCreateDialog" />
    <import-learning-suggestion-dialog ref="importLearningSuggestionDialog" />
    <snack-bar ref="snackbar" />

    <!-- v6.34: 分类管理选择对话框 -->
    <v-dialog width="700" v-model="showCategorySelectDialog">
        <v-card class="pa-4">
            <v-card-title class="text-center">
                <h4 class="text-h5">{{ tt('Select Category to Edit') }}</h4>
            </v-card-title>
            <v-card-text>
                <v-tabs v-model="manageCategoryType" class="mb-4">
                    <v-tab :value="CategoryType.Expense">{{ tt('Expense') }}</v-tab>
                    <v-tab :value="CategoryType.Income">{{ tt('Income') }}</v-tab>
                    <v-tab :value="CategoryType.Transfer">{{ tt('Transfer') }}</v-tab>
                    <v-tab :value="CategoryType.Investment">{{ tt('Investment') }}</v-tab>
                </v-tabs>
                <two-column-select
                    :label="tt('Category')"
                    :placeholder="tt('Select Category')"
                    :items="getManageCategoryItems()"
                    primary-key-field="id"
                    primary-value-field="id"
                    primary-title-field="name"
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
                    :enable-filter="true"
                    :filter-placeholder="tt('Find category')"
                    v-model="manageCategoryId"
                />
            </v-card-text>
            <v-card-actions class="justify-center gap-4">
                <v-btn color="default" variant="outlined" @click="openManagedPrimaryCategoryCreateDialog">
                    {{ tt('Add Primary Category') }}
                </v-btn>
                <v-btn color="default" variant="outlined" :disabled="!getSelectedManagePrimaryCategory()" @click="openManagedSecondaryCategoryCreateDialog">
                    {{ tt('Add Secondary Category') }}
                </v-btn>
                <v-btn color="primary" :disabled="!manageCategoryId" @click="openSelectedCategoryEditDialog">
                    {{ tt('Edit') }}
                </v-btn>
                <v-btn color="secondary" variant="tonal" @click="showCategorySelectDialog = false">
                    {{ tt('Cancel') }}
                </v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>

    <!-- v6.34: 分类编辑对话框 -->
    <category-edit-dialog ref="categoryEditDialog" />

    <!-- v6.34: 账户管理选择对话框 -->
    <v-dialog width="600" v-model="showAccountSelectDialog">
        <v-card class="pa-4">
            <v-card-title class="text-center">
                <h4 class="text-h5">{{ tt('Select Account to Edit') }}</h4>
            </v-card-title>
            <v-card-text>
                <two-column-select
                    :label="tt('Account')"
                    :placeholder="tt('Select Account')"
                    :items="allManageCategorizedAccounts"
                    primary-key-field="id"
                    primary-value-field="category"
                    primary-title-field="name"
                    primary-footer-field="displayBalance"
                    primary-icon-field="icon"
                    primary-icon-type="account"
                    primary-sub-items-field="accounts"
                    :primary-title-i18n="true"
                    secondary-key-field="id"
                    secondary-value-field="id"
                    secondary-title-field="name"
                    secondary-footer-field="displayBalance"
                    secondary-icon-field="icon"
                    secondary-icon-type="account"
                    secondary-color-field="color"
                    :enable-filter="true"
                    :filter-placeholder="tt('Find account')"
                    :filter-no-items-text="tt('No available account')"
                    v-model="manageAccountId"
                />
            </v-card-text>
            <v-card-actions class="justify-center gap-4">
                <v-btn color="default" variant="outlined" @click="openManagedAccountCreateDialog">
                    {{ tt('Add Account') }}
                </v-btn>
                <v-btn color="primary" :disabled="!manageAccountId" @click="openSelectedAccountEditDialog">
                    {{ tt('Edit') }}
                </v-btn>
                <v-btn color="secondary" variant="tonal" @click="showAccountSelectDialog = false">
                    {{ tt('Cancel') }}
                </v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>

    <!-- v6.34: 账户编辑对话框 -->
    <account-edit-dialog ref="accountEditDialog" />
    <transaction-edit-dialog
        ref="historyBillDetailDialog"
        :type="TransactionEditPageType.Transaction"
        persistent />

    <v-dialog width="760" v-model="showRecurringCandidateDialog">
        <v-card class="pa-4">
            <v-card-title class="text-center">
                <h4 class="text-h5">{{ tt('Choose Scheduled Match') }}</h4>
            </v-card-title>
            <v-card-text>
                <p class="text-body-2 text-medium-emphasis mb-4">
                    {{ tt('Pick a scheduled transaction to link with this imported bill') }}
                </p>
                <div class="text-body-2 mb-4" v-if="recurringCandidateTarget">
                    {{ getAnnotationListTitle(recurringCandidateTarget) }}
                </div>
                <div class="d-flex justify-center py-8" v-if="recurringCandidateLoading">
                    <v-progress-circular indeterminate color="primary" />
                </div>
                <v-list class="border rounded" lines="three" max-height="360" v-else-if="recurringCandidates.length > 0">
                    <v-list-item
                        v-for="candidate in recurringCandidates"
                        :key="String(candidate.id)"
                        :active="selectedRecurringCandidateId === String(candidate.id)"
                        @click="selectedRecurringCandidateId = String(candidate.id)">
                        <template #prepend>
                            <v-icon :icon="selectedRecurringCandidateId === String(candidate.id) ? mdiCheck : mdiPencilOutline" />
                        </template>
                        <v-list-item-title>
                            <div class="d-flex align-center ga-2 flex-wrap">
                                <span>{{ candidate.name || tt('Unnamed Template') }}</span>
                                <v-chip v-if="isBestRecurringCandidate(candidate)"
                                        color="amber"
                                        variant="tonal"
                                        size="x-small"
                                        :prepend-icon="mdiStar">
                                    {{ tt('Best Candidate') }}
                                </v-chip>
                                <v-chip color="success" variant="tonal" size="x-small">
                                    {{ tt('Match Score') }} {{ candidate.matchScore || 0 }}
                                </v-chip>
                            </div>
                        </v-list-item-title>
                        <v-list-item-subtitle>
                            {{ formatRecurringCandidateSubtitle(candidate) }}
                        </v-list-item-subtitle>
                        <div class="text-caption text-medium-emphasis mt-1"
                             v-if="isBestRecurringCandidate(candidate) && getRecurringCandidatePrimaryReason(candidate)">
                            {{ tt('Best Candidate Reason') }}: {{ getRecurringCandidatePrimaryReason(candidate) }}
                        </div>
                    </v-list-item>
                </v-list>
                <v-alert type="info" variant="tonal" v-else>
                    {{ tt('No Scheduled Candidates') }}
                </v-alert>
            </v-card-text>
            <v-card-actions class="justify-center gap-4 flex-wrap">
                <v-btn color="primary"
                       :disabled="!selectedRecurringCandidateId || isEditing || isMatchingDecisionBusy || isReclassifying"
                       @click="applySelectedRecurringCandidate">
                    {{ tt('Apply') }}
                </v-btn>
                <v-btn color="warning"
                       variant="tonal"
                       :disabled="!recurringCandidateTarget || isEditing || !recurringCandidateTarget.hasRecurringMatch() || isMatchingDecisionBusy || isReclassifying"
                       @click="clearRecurringMatchFromDialog">
                    {{ tt('Clear Scheduled Match') }}
                </v-btn>
                <v-btn color="secondary" variant="tonal" :disabled="isMatchingDecisionBusy" @click="closeRecurringCandidateDialog">
                    {{ tt('Cancel') }}
                </v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>

    <!-- v6.89: 待标注人工处理弹窗 -->
    <v-dialog width="760" v-model="showAnnotationDialog">
        <v-card class="pa-4">
            <v-card-title class="text-center">
                <h4 class="text-h5">{{ getAnnotationDialogTitle() }}</h4>
            </v-card-title>
            <v-card-text>
                <p class="text-body-2 text-medium-emphasis mb-4">
                    {{ getAnnotationDialogDescription() }}
                </p>
                <div class="d-flex flex-wrap ga-2 mb-4" v-if="annotationReasonSummaries.length > 0">
                    <v-chip v-for="reason in annotationReasonSummaries"
                            :key="reason.key"
                            color="warning"
                            variant="outlined"
                            size="small">
                        {{ reason.label }} × {{ getDisplayCount(reason.count) }}
                    </v-chip>
                </div>
                <v-list class="border rounded" lines="two" max-height="360">
                    <v-list-item v-for="transaction in selectedAnnotationTransactions"
                                 :key="transaction.index"
                                 :title="getAnnotationListTitle(transaction)"
                                 :subtitle="getAnnotationSummary(transaction)">
                        <template #prepend>
                            <v-icon color="warning" :icon="mdiMessageAlertOutline" />
                        </template>
                    </v-list-item>
                </v-list>
            </v-card-text>
            <v-card-actions class="justify-center gap-4 flex-wrap">
                <v-btn color="warning" variant="tonal" @click="openBatchCategoryDialogFromAnnotation">
                    {{ tt('Open Batch Category Editor') }}
                </v-btn>
                <v-btn color="warning" variant="tonal" @click="openBatchAccountDialogFromAnnotation">
                    {{ tt('Open Batch Account Editor') }}
                </v-btn>
                <v-btn color="primary" @click="editFirstAnnotationTransaction">
                    {{ tt('Edit First Transaction') }}
                </v-btn>
                <v-btn color="secondary" variant="tonal" @click="showAnnotationDialog = false">
                    {{ tt('Close') }}
                </v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>
</template>

<script setup lang="ts">
import PaginationButtons from '@/components/desktop/PaginationButtons.vue';
import SnackBar from '@/components/desktop/SnackBar.vue';
import ImportPreviewSignalCell from './ImportPreviewSignalCell.vue';
import BatchReplaceDialog from '../dialogs/BatchReplaceDialog.vue';
import BatchReplaceAllTypesDialog from '../dialogs/BatchReplaceAllTypesDialog.vue';
import BatchCreateDialog from '../dialogs/BatchCreateDialog.vue';
import ImportLearningSuggestionDialog from '../dialogs/ImportLearningSuggestionDialog.vue';
import type {
    ImportPreviewCandidateActionPayload,
    ImportPreviewExpectedState
} from '@/models/import_preview.ts';
import {
    type ImportPreviewLLMMatchingPayload,
    resolveImportPreviewCategoryPath,
    resolveImportPreviewCategoryId,
    resolveImportPreviewDefaultTransferCategoryId,
    type ImportPreviewRecord
} from '../importPreview.ts';
import {
    getImportPreviewTransactionTypeNumber
} from '../importPreviewTransaction.ts';
import {
    applyImportPreviewStateSnapshot,
    buildImportPreviewUpdateFromTransaction,
    getPreviewRowVersionFromImportTransaction,
    getPreviewUpdateId,
    rebaseImportPreviewTextSyncConflict,
    syncPreviewRowVersionToImportTransaction,
    type ImportPreviewUpdatePayload
} from '../importPreviewUpdates.ts';
import {
    clearResolvedImportPreviewReviewState
} from '../importPreviewReviewState.ts';
import {
    buildReclassifyDiffSummary,
    buildReclassifyPreviewUpdates,
    reconcileReclassifyPreviewResponse,
    resolveReclassifyAccountLabel,
    resolveReclassifyCategoryLabel,
    type ReclassifyDiffSummary,
    type ReclassifyIdentityBaseline,
    type ReclassifyRowSnapshot
} from '../reclassifyPreviewUpdates.ts';
import {
    buildImportPreviewActionScope,
    hashImportPreviewSelectionIds,
    type ImportPreviewActionScope
} from '../actionScope.ts';
import { buildSelectionPatch } from '../selectionActionCoordinator.ts';
import { buildCanonicalPreviewPageRequestKey } from '../import-dialog/previewPageQuery.ts';
import {
    buildImportPreviewServerQueryFilters,
    groupImportPreviewAccountFilterLabels,
    groupImportPreviewCategoryFilterLabels,
    isImportPreviewServerPagedSortableColumn,
    normalizePreviewPage,
    normalizePreviewPageSize,
    normalizePreviewTableSortDirection,
    normalizePreviewTableSortItems,
    normalizeServerPagedSortKey,
    resolveServerPagedSelectionCount,
    type ImportPreviewFacetEntry,
    type ImportPreviewMetadata,
    type ImportPreviewServerQueryFilters,
    type PreviewPageRequestOptions,
    type PreviewTableSortDirection,
    type PreviewTableSortInputItem,
    type PreviewTableSortItem
} from '../importPreviewIndex.ts';
import {
    collectTrackedImportTransactionsForSelection,
    type AnnotationReasonSummary
} from '../checkDataSelection.ts';
import {
    type ImportTransactionCheckDataFilter,
    type ImportTransactionCheckDataMenu,
    type ImportTransactionCheckDataMenuGroup,
    type ImportTransactionWithPreviewState,
    type MatchingSessionCandidateItem,
    type TransferDecisionPreviewBaseline
} from '../checkDataTypes.ts';
// v6.34: 导入分类和账户编辑对话框
import CategoryEditDialog from '@/views/desktop/categories/list/dialogs/EditDialog.vue';
import AccountEditDialog from '@/views/desktop/accounts/list/dialogs/EditDialog.vue';
import TransactionEditDialog from '@/views/desktop/transactions/list/dialogs/EditDialog.vue';
import { resolveDecisionPreviewReplacement } from '../decisionPreviewReplacement';
import { TransactionEditPageType } from '@/views/base/transactions/TransactionEditPageBase.ts';

import { ref, computed, unref, useTemplateRef, watch } from 'vue';

import { useI18n } from '@/locales/helpers.ts';
import {
    IMPORT_PREVIEW_VISIBLE_SIGNAL_FILTERS,
    matchesImportPreviewSnapshotSignal,
    type ImportPreviewHistoryRewriteAcknowledgementOperation,
    type ImportPreviewSignalStatus
} from '../checkDataMatching.ts';
import {
    getImportCheckVisibleTransactions,
    matchesImportTransactionCheckDataFilters,
    resolveImportCheckDatePresetType
} from '../checkDataFilters.ts';
import {
    buildImportCheckLearningPreviewTextSyncPayload,
    hasImportCheckLearningExpectedStateDrift,
    hasImportCheckLearningTextDrift,
    normalizeImportPreviewAmountCents,
    type ImportCheckLearningDecisionBaseline
} from '../checkDataLearning.ts';
import {
    buildImportCheckDecisionExpectedState,
    buildImportCheckLearningDecisionExpectedState
} from '../checkDataCandidateReview.ts';
import {
    buildLLMSignalMemoryMap,
    type LLMMemoryEventItem,
    type LLMSignalMemoryState
} from '../llmSignalMemory.ts';
import { useImportCheckDataMenus } from '../check-data-tab/useImportCheckDataMenus.ts';
import { useImportCheckDataBatchActions } from '../check-data-tab/useImportCheckDataBatchActions.ts';
import { useImportCheckDataAnnotations } from '../check-data-tab/useImportCheckDataAnnotations.ts';
import {
    resolveSignalStatusAuthority,
    useImportCheckDataSignals
} from '../check-data-tab/useImportCheckDataSignals.ts';
import {
    applyImportPreviewEditableDraftOverlay,
    cacheServerPagedDraftState,
    captureImportPreviewEditableDraftState as captureImportPreviewEditableDraftStateValue,
    cloneImportTransaction as cloneImportTransactionValue,
    dropAcknowledgedServerPagedDraftState,
    hasServerPagedValidityDraftChanges as hasServerPagedValidityDraftStateChanges,
    importPreviewEditableDraftKeys,
    isImportPreviewEditableDraftStateEqual,
    isImportPreviewEditableDraftValueEqual,
    mergeImportPreviewEditableDraftBaseline,
    reconcileServerPagedDraftStateAfterSelection,
    resolveServerPagedEditingTransaction,
    shouldPersistValidityDraftsForSelection,
    type ImportPreviewEditableDraftState,
    type ServerPagedSelectionAction
} from '../check-data-tab/serverPagedDraftState.ts';
import { createImportPreviewActionPreflushConflictRebaser } from '../check-data-tab/actionPreflushConflict.ts';

import { useSettingsStore } from '@/stores/setting.ts';
import { useUserStore } from '@/stores/user.ts';
import { useAccountsStore } from '@/stores/account.ts';
import { useTransactionCategoriesStore } from '@/stores/transactionCategory.ts';
import { useTransactionTagsStore } from '@/stores/transactionTag.ts';

import { type NameValue, type NameNumeralValue, itemAndIndex, keys } from '@/core/base.ts';
import { type NumeralSystem } from '@/core/numeral.ts';
import { CategoryType } from '@/core/category.ts';
import { AccountCategory } from '@/core/account.ts';
import { TransactionType } from '@/core/transaction.ts';

import { Account, type CategorizedAccountWithDisplayBalance } from '@/models/account.ts';
import type { TransactionCategory } from '@/models/transaction_category.ts';
import type { TransactionTag } from '@/models/transaction_tag.ts';
import { ImportTransaction } from '@/models/imported_transaction.ts';

import {
    isString,
    objectFieldToArrayItem
} from '@/lib/common.ts';
import {
    getUtcOffsetByUtcOffsetMinutes,
    getTimezoneOffsetMinutes
} from '@/lib/datetime.ts';
import { formatCoordinate } from '@/lib/coordinate.ts';
import {
    getAccountMapByName
} from '@/lib/account.ts';
import {
    getFirstAvailableCategoryId,
    transactionTypeToCategoryType,
    getTransactionPrimaryCategoryName,
    getTransactionSecondaryCategoryName
} from '@/lib/category.ts';
import services from '@/lib/services.ts';
import type { ImportPreviewRecurringCandidate } from '@/lib/services/importPreviewRecurring.ts';
import { formatImportLlmSuccess, formatImportLlmError } from '@/lib/importLlmFeedback.ts';
import { isTransactionFromAIImageRecognitionEnabled } from '@/lib/server_settings.ts';
import logger from '@/lib/logger.ts';

import {
    mdiCheck,
    mdiAccountEditOutline,
    mdiArrowRight,
    mdiSelectAll,
    mdiSelect,
    mdiSelectInverse,
    mdiPencilOutline,
    mdiAlertOutline,
    mdiPound,
    mdiAutoFix,
    mdiSchoolOutline,
    mdiTagMultiple,
    mdiWallet,
    mdiMessageAlertOutline,
    mdiStar
} from '@mdi/js';

type SnackBarType = InstanceType<typeof SnackBar>;
type BatchReplaceDialogType = InstanceType<typeof BatchReplaceDialog>;
type BatchReplaceAllTypesDialogType = InstanceType<typeof BatchReplaceAllTypesDialog>;
type BatchCreateDialogType = InstanceType<typeof BatchCreateDialog>;
type ImportLearningSuggestionDialogType = InstanceType<typeof ImportLearningSuggestionDialog>;
// v6.34: 分类和账户编辑对话框类型
type CategoryEditDialogType = InstanceType<typeof CategoryEditDialog>;
type AccountEditDialogType = InstanceType<typeof AccountEditDialog>;
type TransactionEditDialogType = InstanceType<typeof TransactionEditDialog>;

const props = defineProps<{
    importTransactions?: ImportTransaction[]
    disabled?: boolean;
    sessionId?: string;  // v6.55: 导入会话ID，用于调用重新分类API
    serverPaged?: boolean;
    totalImportTransactionCount?: number;
    previewMetadata?: ImportPreviewMetadata | null;
}>();

// v6.55: 定义事件，用于通知父组件数据刷新
const emit = defineEmits<{
    (e: 'reclassified', data: ImportPreviewRecord[], removedPreviewIds?: number[]): void;
    (e: 'invalidatePageRequest'): void;
    (
        e: 'requestPage',
        page: number,
        pageSize: number,
        sortOptions?: {
            sortBy?: string | null;
            sortDirection?: PreviewTableSortDirection | null;
            filters?: ImportPreviewServerQueryFilters;
            replaceActive?: boolean;
        }
    ): void;
}>();

const {
    tt,
    getCurrentNumeralSystemType,
    formatUnixTimeToLongDateTime,
    formatAmountToLocalizedNumeralsWithCurrency,
    getCategorizedAccountsWithDisplayBalance
} = useI18n();

const settingsStore = useSettingsStore();
const userStore = useUserStore();
const accountsStore = useAccountsStore();
const transactionCategoriesStore = useTransactionCategoriesStore();
const transactionTagsStore = useTransactionTagsStore();

const snackbar = useTemplateRef<SnackBarType>('snackbar');
const batchReplaceDialog = useTemplateRef<BatchReplaceDialogType>('batchReplaceDialog');
const batchReplaceAllTypesDialog = useTemplateRef<BatchReplaceAllTypesDialogType>('batchReplaceAllTypesDialog');
const batchCreateDialog = useTemplateRef<BatchCreateDialogType>('batchCreateDialog');
const importLearningSuggestionDialog = useTemplateRef<ImportLearningSuggestionDialogType>('importLearningSuggestionDialog');
// v6.34: 分类和账户编辑对话框引用
const categoryEditDialog = useTemplateRef<CategoryEditDialogType>('categoryEditDialog');
const accountEditDialog = useTemplateRef<AccountEditDialogType>('accountEditDialog');
const historyBillDetailDialog = useTemplateRef<TransactionEditDialogType>('historyBillDetailDialog');

// v6.34: 分类管理选择对话框状态
const showCategorySelectDialog = ref<boolean>(false);
const manageCategoryType = ref<CategoryType>(CategoryType.Expense);
const manageCategoryId = ref<string>('');

// v6.34: 账户管理选择对话框状态
const showAccountSelectDialog = ref<boolean>(false);
const manageAccountId = ref<string>('');

const editingTransaction = ref<ImportTransaction | null>(null);
const editingTags = ref<string[]>([]);
const filters = ref<ImportTransactionCheckDataFilter>({
    minDatetime: null,
    maxDatetime: null,
    transactionType: null,
    category: null,
    account: null,
    tag: null,
    signal: null,
    annotation: null,
    description: null
});

const currentPage = ref<number>(1);
const countPerPage = ref<number>(10);
const tableSortBy = ref<PreviewTableSortItem[]>([]);
const currentSortKey = ref<string>('');
const currentSortDirection = ref<PreviewTableSortDirection>('asc');
const serverPagedDrafts = ref<Map<number, ImportTransaction>>(new Map());
const serverPagedDraftBaselines = ref<Map<number, ImportPreviewEditableDraftState>>(new Map());
const serverPagedSelectionBaselines = ref<Map<number, {
    selected: boolean;
    invalid: boolean;
}>>(new Map());
const serverPagedSelectionBusy = ref<boolean>(false);
const selectionPreflushInFlight = ref<boolean>(false);
// 重新分类请求在途期间锁定行内编辑、选择、分页与重复触发，避免本地编辑与回执替换竞争。
const isReclassifying = ref(false);
const selectionInteractionBusy = computed(() => serverPagedSelectionBusy.value || selectionPreflushInFlight.value || isReclassifying.value);
const sourceBindingAcknowledgedVersions = ref(new Map<number, number>());
const pendingSourceBindingInvalidity = new Map<number, boolean>();
const otherPreviewActionsInFlight = ref(0);
const serverPagedSelectionMetadataOverride = ref<ImportPreviewMetadata | null>(null);
const showCustomDateRangeDialog = ref<boolean>(false);
const showCustomDescriptionDialog = ref<boolean>(false);
const currentDescriptionFilterValue = ref<string | null>(null);
const showAnnotationDialog = ref<boolean>(false);
const showRecurringCandidateDialog = ref<boolean>(false);
let recurringCandidateGeneration = 0;
const recurringCandidateLoading = ref<boolean>(false);
const recurringCandidateTarget = ref<ImportTransaction | null>(null);
const recurringCandidates = ref<ImportPreviewRecurringCandidate[]>([]);
const selectedRecurringCandidateId = ref<string>('');
const transferDecisionLoadingIds = ref<number[]>([]);
const learningDecisionLoadingIds = ref<number[]>([]);
const llmDecisionLoadingIds = ref<number[]>([]);
const recurringDecisionLoadingIds = ref<number[]>([]);
const llmPreviewRecommending = ref<boolean>(false);
const llmSessionAnalyzing = ref<boolean>(false);
const isMatchingDecisionBusy = computed<boolean>(() => transferDecisionLoadingIds.value.length > 0
    || learningDecisionLoadingIds.value.length > 0
    || llmDecisionLoadingIds.value.length > 0
    || recurringDecisionLoadingIds.value.length > 0);
const llmSessionSignalMemory = ref<Map<number, LLMSignalMemoryState>>(new Map());
const localLLMSignalTombstonePreviewIds = new Set<number>();
const serverAuthoritativeLLMPreviewIds = new Set<number>();
const llmMemoryAppliedPreviewIds = new Set<number>();
const observedLLMTransactionByPreviewId = new Map<number, ImportTransaction>();
const serverPagedMode = computed<boolean>(() => !!props.serverPaged && !!props.sessionId);
const importTransactions = computed<ImportTransaction[]>(() => props.importTransactions || []);
const sourceBindingBusy = computed(() => serverPagedSelectionBusy.value || isMatchingDecisionBusy.value
    || showRecurringCandidateDialog.value || llmPreviewRecommending.value || llmSessionAnalyzing.value
    || otherPreviewActionsInFlight.value > 0);

function hasCurrentV2PreviewSignalProtocol(metadata: ImportPreviewMetadata | null | undefined): boolean {
    const signalCounts = metadata?.counts?.signals;
    if (!signalCounts) {
        return false;
    }

    for (const family of IMPORT_PREVIEW_VISIBLE_SIGNAL_FILTERS) {
        if (!Object.prototype.hasOwnProperty.call(signalCounts, family)) {
            return false;
        }
    }
    return true;
}

function recordCurrentV2ServerLLMAuthority(
    transactions: ImportTransaction[],
    metadata: ImportPreviewMetadata | null | undefined
): void {
    if (!hasCurrentV2PreviewSignalProtocol(metadata)) {
        return;
    }

    for (const transaction of transactions) {
        const previewId = getPreviewId(transaction);
        if (previewId !== null) {
            if (llmMemoryAppliedPreviewIds.has(previewId)) {
                clearLLMRecommendationState(transaction, false);
                llmMemoryAppliedPreviewIds.delete(previewId);
            }
            serverAuthoritativeLLMPreviewIds.add(previewId);
        }
    }
}

const totalImportTransactionCount = computed<number>(() => serverPagedMode.value
    ? Math.max(props.totalImportTransactionCount || 0, 0)
    : importTransactions.value.length);
const tablePage = computed<number>(() => serverPagedMode.value ? 1 : currentPage.value);
const tableItemsPerPage = computed<number>(() => serverPagedMode.value
    ? Math.max(countPerPage.value || 1, 1)
    : countPerPage.value);

// 批量编辑对话框状态和数据
const showBatchCategoryDialog = ref<boolean>(false);
const showBatchAccountDialog = ref<boolean>(false);
const batchCategoryType = ref<number>(TransactionType.Expense);
const batchCategoryId = ref<string>('');
const batchAccountId = ref<string>('');

const numeralSystem = computed<NumeralSystem>(() => getCurrentNumeralSystemType());
const showAccountBalance = computed<boolean>(() => settingsStore.appSettings.showAccountBalance);
const currentTimezoneOffsetMinutes = computed<number>(() => getTimezoneOffsetMinutes(settingsStore.appSettings.timeZone));
const firstDayOfWeek = computed(() => userStore.currentUserFirstDayOfWeek);
const fiscalYearStartValue = computed<number>(() => userStore.currentUserFiscalYearStart);

const defaultCurrency = computed<string>(() => userStore.currentUserDefaultCurrency);
const coordinateDisplayType = computed<number>(() => userStore.currentUserCoordinateDisplayType);

const allAccounts = computed<Account[]>(() => accountsStore.allPlainAccounts);
const allVisibleAccounts = computed<Account[]>(() => accountsStore.allVisiblePlainAccounts);
const allVisibleCategorizedAccounts = computed<CategorizedAccountWithDisplayBalance[]>(() => getCategorizedAccountsWithDisplayBalance(allVisibleAccounts.value, showAccountBalance.value));
const allAccountsMap = computed<Record<string, Account>>(() => accountsStore.allAccountsMap);
const allAccountsMapByName = computed<Record<string, Account>>(() => getAccountMapByName(accountsStore.allAccounts));
const allCategories = computed<Record<number, TransactionCategory[]>>(() => transactionCategoriesStore.allTransactionCategories);
const allCategoriesMap = computed<Record<string, TransactionCategory>>(() => transactionCategoriesStore.allTransactionCategoriesMap);
const allTags = computed<TransactionTag[]>(() => transactionTagsStore.allTransactionTags);
const allTagsMap = computed<Record<string, TransactionTag>>(() => transactionTagsStore.allTransactionTagsMap);
const aiAnnotationEnabled = computed<boolean>(() => isTransactionFromAIImageRecognitionEnabled());

function getAnnotationTextKey(baseKey: string, aiKey: string): string {
    return aiAnnotationEnabled.value ? aiKey : baseKey;
}

function getNeedsAnnotationText(): string {
    return tt(getAnnotationTextKey('Needs Annotation', 'Needs AI Annotation'));
}

function getSelectAllAnnotationText(): string {
    return tt(getAnnotationTextKey('Select All Needs Annotation', 'Select All Needs AI Annotation'));
}

function getAnnotationActionText(): string {
    return tt(getAnnotationTextKey('Request Annotation', 'AI Annotation'));
}

function getAnnotationFilterTitle(): string {
    return tt('Annotation');
}

function getNeedsReviewOrAnnotatedText(): string {
    return tt('Needs Review or Manually Annotated');
}

function getNoAnnotationIssuesText(): string {
    return tt('No Annotation Issues');
}

function getManuallyAnnotatedText(): string {
    return tt('Manually Annotated');
}

function getAnnotationDialogTitle(): string {
    return tt(getAnnotationTextKey('Review Annotation Queue', 'Review AI Annotation Queue'));
}

function getAnnotationDialogDescription(): string {
    return tt(getAnnotationTextKey(
        'Selected transactions need manual review before import',
        'Selected transactions need AI-assisted review before import'
    ));
}

function getNoSelectedAnnotationText(): string {
    return tt(getAnnotationTextKey(
        'No selected transactions require annotation',
        'No selected transactions require AI annotation'
    ));
}

// 根据交易类型获取对应的分类列表（统一函数，避免多个 v-if 分支导致的 Vue 渲染问题）
function getCategoriesForType(type: number): TransactionCategory[] {
    const typeToCategory: Record<number, number> = {
        [TransactionType.Expense]: CategoryType.Expense,
        [TransactionType.Income]: CategoryType.Income,
        [TransactionType.Transfer]: CategoryType.Transfer,
        [TransactionType.Investment]: CategoryType.Investment
    };
    const categoryType = typeToCategory[type];
    return categoryType !== undefined ? (allCategories.value[categoryType] || []) : [];
}

function getAcceptedCategoryPathForTransaction(transaction: ImportTransaction): ReturnType<typeof resolveImportPreviewCategoryPath> {
    const categoryPath = resolveImportPreviewCategoryPath(transaction.categoryId, allCategoriesMap.value);
    if (!categoryPath) {
        return null;
    }
    const normalizedCategoryId = String(transaction.categoryId || '').trim();
    const category = allCategoriesMap.value[normalizedCategoryId];
    if (!category || category.hidden) {
        return null;
    }
    const parentId = category.parentId || '';
    if (parentId && parentId !== '0' && allCategoriesMap.value[parentId]?.hidden) {
        return null;
    }

    return categoryPath;
}

function isTransactionCategoryAccepted(transaction: ImportTransaction): boolean {
    if (transaction.type === TransactionType.ModifyBalance) {
        return true;
    }

    return !!getAcceptedCategoryPathForTransaction(transaction);
}

function setTransactionCategoryFromId(transaction: ImportTransaction, categoryId: string): void {
    transaction.categoryId = categoryId;
    const categoryPath = getAcceptedCategoryPathForTransaction(transaction);
    if (categoryPath) {
        transaction.originalCategoryName = categoryPath.displayCategory;
        transaction.actualCategoryName = categoryPath.displayCategory;
    } else {
        transaction.categoryId = '';
        transaction.originalCategoryName = '';
        transaction.actualCategoryName = '';
    }
}

function getDefaultCategoryIdForTransactionType(transactionType: number): string {
    if (transactionType === TransactionType.Transfer) {
        return resolveImportPreviewDefaultTransferCategoryId(
            allCategoriesMap.value,
            allCategories.value[CategoryType.Transfer],
            userStore.currentUserCashTransferCategoryId
        );
    }

    return getFirstAvailableCategoryId(getCategoriesForType(transactionType));
}

// 检查指定交易类型是否有可用的分类
function hasAvailableCategoriesForType(type: number): boolean {
    const categories = getCategoriesForType(type);
    return categories.some(cat => !cat.hidden);
}

// 获取分类主文本（处理空 categoryId 的情况，避免触发大量警告日志）
function getCategoryPrimaryText(item: ImportTransaction): string {
    // 如果 categoryId 为空或 '0'，返回空字符串避免触发查找
    if (!item.categoryId || item.categoryId === '0') {
        return '';
    }
    return getTransactionPrimaryCategoryName(item.categoryId, getCategoriesForType(item.type));
}

// 获取分类次要文本（处理空 categoryId 的情况）
function getCategorySecondaryText(item: ImportTransaction): string {
    if (!item.categoryId || item.categoryId === '0') {
        return '';
    }
    return getTransactionSecondaryCategoryName(item.categoryId, getCategoriesForType(item.type));
}

/**
 * 判断交易是否需要双账户（转账或投资类型）
 * 转账：资金从一个账户转到另一个账户
 * 投资：资金从一个账户投入到投资账户（如余额宝、股票账户等）
 */
function requiresDestinationAccount(item: ImportTransaction): boolean {
    return item.type === TransactionType.Transfer || item.type === TransactionType.Investment;
}

/**
 * 获取目标账户标题（根据交易类型返回不同文案）
 */
function getDestinationAccountTitle(item: ImportTransaction): string {
    if (item.type === TransactionType.Investment) {
        return tt('Investment Account');
    }
    return tt('Destination Account');
}

// 批量编辑分类：交易类型选项
const batchCategoryTypeOptions = computed<NameNumeralValue[]>(() => [
    { name: tt('Expense'), value: TransactionType.Expense },
    { name: tt('Income'), value: TransactionType.Income },
    { name: tt('Transfer'), value: TransactionType.Transfer },
    { name: tt('Investment'), value: TransactionType.Investment }
]);

// v6.77: 单行编辑交易类型选项（用于预览表格中的类型编辑）
const transactionTypeOptions = computed<{ text: string; value: number }[]>(() => [
    { text: tt('Expense'), value: TransactionType.Expense },
    { text: tt('Income'), value: TransactionType.Income },
    { text: tt('Transfer'), value: TransactionType.Transfer },
    { text: tt('Investment'), value: TransactionType.Investment }
]);

/**
 * v6.77: 当交易类型改变时的处理函数
 * 重置分类ID（因为不同类型对应不同的分类）
 * @param item 被编辑的交易
 */
function onTransactionTypeChange(item: ImportTransaction): void {
    logger.info(`[类型变更] 交易类型变更为 ${item.type}，重置分类选择`);
    // 清空分类ID，因为不同交易类型对应不同的分类列表
    item.categoryId = '';
    if (item.hasRecurringMatch()) {
        item.clearRecurringMatch();
    }
    updateTransactionData(item);
    syncActionableSuggestionDraftState(item);
    cacheServerPagedDraft(item);
}

function onTransactionDataDraftChange(item: ImportTransaction): void {
    updateTransactionData(item);
    syncActionableSuggestionDraftState(item);
    cacheServerPagedDraft(item);
}

function cacheEditingTagsDraft(item: ImportTransaction): void {
    item.tagIds = [...editingTags.value];
    onTransactionDataDraftChange(item);
}

function getRecurringDecisionMessageKey(cleared: boolean): string {
    return cleared ? 'Clear Scheduled Match' : 'Scheduled Match';
}

async function updatePreviewRecurringMatch(
    item: ImportTransaction,
    recurringId: string | number | null
): Promise<boolean> {
    const previewId = getPreviewId(item);
    if (!props.sessionId || previewId === null) {
        snackbar.value?.showMessage('No session ID available');
        return false;
    }

    if (isEditing.value) {
        snackbar.value?.showMessage('Please sync manual preview edits before updating scheduled matches');
        return false;
    }

    if (isPreviewMatchingDecisionBusy(previewId)) {
        return false;
    }

    addDecisionLoadingId(recurringDecisionLoadingIds, previewId);

    try {
        const normalizedRecurringId = recurringId === null || recurringId === ''
            ? null
            : parseInt(String(recurringId), 10);
        const response = await services.updateImportPreviewRecurringMatch({
            previewId,
            recurringId: normalizedRecurringId,
            expectedState: getTransferDecisionExpectedState(item)
        });
        const result = response.data.result;

        if ((result?.sessionId || '') !== props.sessionId) {
            throw new Error('Recurring match response is out of date');
        }

        const refreshedPreview = resolvePreviewDecisionItem(result, previewId);
        if (!refreshedPreview) {
            throw new Error('Recurring match response missing preview item');
        }

        syncTransactionFromPreviewDecision(item, refreshedPreview);
        snackbar.value?.showMessage(tt(getRecurringDecisionMessageKey(normalizedRecurringId === null)));
        return true;
    } catch (error) {
        const conflict = services.getImportPreviewRowVersionConflict(error);
        if (conflict && Number(conflict.previewItem.id) === previewId) {
            commitEditingTransactionDraft();
            syncTransactionFromPreviewDecision(item, conflict.previewItem);
            rebaseImportPreviewTextSyncConflict(item, conflict.previewItem);
        }
        logger.error(`[定时匹配决策] 失败: ${error}`);
        snackbar.value?.showMessage(getRecurringDecisionErrorMessage(error));
        return false;
    } finally {
        removeDecisionLoadingId(recurringDecisionLoadingIds, previewId);
    }
}

async function clearRecurringMatch(item: ImportTransaction): Promise<void> {
    const success = await updatePreviewRecurringMatch(item, null);
    if (!success) {
        return;
    }

    logger.info(`[定时匹配] 已清除自动匹配 index=${item.index}`);
}

// Escape/backdrop dismissal changes the v-model without calling the close button.
watch(showRecurringCandidateDialog, open => {
    if (!open) {
        ++recurringCandidateGeneration;
        recurringCandidateLoading.value = false;
        recurringCandidateTarget.value = null;
        recurringCandidates.value = [];
        selectedRecurringCandidateId.value = '';
    }
}, { flush: 'sync' });

function closeRecurringCandidateDialog(): void {
    showRecurringCandidateDialog.value = false;
}

function openHistoryBillDetail(historyBillId: number): void {
    if (historyBillId <= 0) {
        return;
    }
    void historyBillDetailDialog.value?.open({ id: String(historyBillId) });
}

async function openRecurringCandidateDialog(item: ImportTransaction): Promise<void> {
    const previewId = (item as { _previewId?: number })._previewId;
    if (!previewId) {
        snackbar.value?.showMessage(tt('No preview ID available'));
        return;
    }

    if (isEditing.value) {
        snackbar.value?.showMessage('Please sync manual preview edits before updating scheduled matches');
        return;
    }

    if (isPreviewMatchingDecisionBusy(previewId)) {
        return;
    }

    const generation = ++recurringCandidateGeneration;
    recurringCandidateTarget.value = item;
    recurringCandidates.value = [];
    selectedRecurringCandidateId.value = item.recurringTemplateId || '';
    showRecurringCandidateDialog.value = true;
    recurringCandidateLoading.value = true;

    try {
        const response = await services.getImportPreviewRecurringCandidates({ previewId });
        if (generation !== recurringCandidateGeneration) {
            return;
        }

        const { candidates, linkedRecurringId } = response.data.result;
        recurringCandidates.value = candidates;
        selectedRecurringCandidateId.value = item.recurringTemplateId
            || String(linkedRecurringId || '')
            || (candidates[0] ? String(candidates[0].id) : '');
    } catch (error) {
        if (generation !== recurringCandidateGeneration) {
            return;
        }
        logger.error(`[定时候选] 加载失败: ${error}`);
        snackbar.value?.showMessage(tt('Load Scheduled Candidates Failed'));
        closeRecurringCandidateDialog();
    } finally {
        if (generation === recurringCandidateGeneration) {
            recurringCandidateLoading.value = false;
        }
    }
}

function formatRecurringCandidateSubtitle(candidate: ImportPreviewRecurringCandidate): string {
    const reasons = Array.isArray(candidate.matchReasons)
        ? candidate.matchReasons.join(' | ')
        : '';
    return [
        candidate.matchedOccurrenceDate ? `${tt('Matched Date')}: ${candidate.matchedOccurrenceDate}` : '',
        reasons ? `${tt('Match Reasons')}: ${reasons}` : ''
    ].filter(text => !!text).join(' · ');
}

function isBestRecurringCandidate(candidate: ImportPreviewRecurringCandidate): boolean {
    const bestCandidate = recurringCandidates.value[0];
    if (!bestCandidate) {
        return false;
    }

    return String(bestCandidate.id) === String(candidate.id);
}

function getRecurringCandidatePrimaryReason(candidate: ImportPreviewRecurringCandidate): string {
    if (!Array.isArray(candidate.matchReasons) || candidate.matchReasons.length < 1) {
        return '';
    }

    return String(candidate.matchReasons[0] || '');
}

function getPrimaryRecurringReason(item: ImportTransaction): string {
    if (!item.recurringMatchReasons) {
        return '';
    }

    return item.recurringMatchReasons.split('|').map(text => text.trim()).filter(text => !!text)[0] || '';
}

async function applySelectedRecurringCandidate(): Promise<void> {
    const target = recurringCandidateTarget.value;
    if (!target || !selectedRecurringCandidateId.value) {
        return;
    }

    const matchedCandidate = recurringCandidates.value.find(
        candidate => String(candidate.id) === selectedRecurringCandidateId.value
    );
    if (!matchedCandidate) {
        return;
    }

    const success = await updatePreviewRecurringMatch(target, matchedCandidate.id);
    if (!success) {
        return;
    }

    logger.info(`[定时候选] 已切换定时匹配 index=${target.index}, recurringId=${matchedCandidate.id}`);
    closeRecurringCandidateDialog();
}

async function clearRecurringMatchFromDialog(): Promise<void> {
    if (!recurringCandidateTarget.value) {
        return;
    }

    const success = await updatePreviewRecurringMatch(recurringCandidateTarget.value, null);
    if (!success) {
        return;
    }

    closeRecurringCandidateDialog();
}

function getRecurringMatchSummary(item: ImportTransaction): string {
    return [
        item.recurringTemplateName,
        item.recurringMatchedDate,
        item.recurringMatchReasons,
        item.recurringMatchScore ? `score=${item.recurringMatchScore}` : ''
    ].filter(text => !!text).join(' | ');
}

function getPreviewState(item: ImportTransaction): ImportTransactionWithPreviewState {
    return item as ImportTransactionWithPreviewState;
}

function buildTransferDecisionBaseline(item: ImportTransaction): TransferDecisionPreviewBaseline {
    return {
        type: item.type,
        categoryId: item.categoryId || '',
        sourceAccountId: item.sourceAccountId || '',
        destinationAccountId: item.destinationAccountId || '',
        recurringTemplateId: item.recurringTemplateId || '',
        recurringTemplateName: item.recurringTemplateName || '',
        recurringCandidateCount: Number(item.recurringCandidateCount || 0),
        recurringMatchScore: Number(item.recurringMatchScore || 0),
        recurringMatchReasons: item.recurringMatchReasons || '',
        recurringMatchedDate: item.recurringMatchedDate || '',
        reviewStatus: item.getTransferSuggestionReviewStatus(),
        reviewedType: item.matching?.transfer?.reviewed_type || '',
        suppressed: !!item.matching?.transfer?.suppressed
    };
}

function syncTransferDecisionBaseline(item: ImportTransaction): void {
    const previewState = getPreviewState(item);
    previewState._previewDecisionBaseline = buildTransferDecisionBaseline(item);
    previewState._shouldClearTransferDecision = false;
}

function buildLearningDecisionBaseline(item: ImportTransaction): ImportCheckLearningDecisionBaseline {
    return {
        inputFingerprint: item.getLearningRecommendationInputFingerprint(),
        type: item.type,
        categoryId: item.categoryId || '',
        recurringTemplateId: item.recurringTemplateId || '',
        sourceAccountId: item.sourceAccountId || '',
        destinationAccountId: item.destinationAccountId || ''
    };
}

function getLearningDecisionBaseline(item: ImportTransaction): ImportCheckLearningDecisionBaseline {
    const previewState = getPreviewState(item);
    if (!previewState._learningDecisionBaseline) {
        previewState._learningDecisionBaseline = buildLearningDecisionBaseline(item);
    }

    return previewState._learningDecisionBaseline;
}

function syncLearningDecisionBaseline(item: ImportTransaction): void {
    const previewState = getPreviewState(item);
    previewState._learningDecisionBaseline = buildLearningDecisionBaseline(item);
    previewState._shouldClearLearningDecision = false;
}

function hasLearningDecisionTextDraftChanges(item: ImportTransaction): boolean {
    const baseline = getLearningDecisionBaseline(item);
    return hasImportCheckLearningTextDrift(baseline, buildLearningDecisionBaseline(item));
}

function shouldBlockLearningDecisionOnSync(item: ImportTransaction): boolean {
    const baseline = getLearningDecisionBaseline(item);
    return hasImportCheckLearningExpectedStateDrift(baseline, buildLearningDecisionBaseline(item));
}

function clearLearningRecommendationState(item: ImportTransaction): void {
    item.learningRecommendationScore = 0;
    item.learningRecommendationLevel = '';
    item.learningRecommendationReason = '';
    item.learningRecommendationType = '';
    item.learningRecommendationSummary = '';

    if (item.matching?.learning) {
        item.matching.learning.rule_id = null;
        item.matching.learning.score = 0;
        item.matching.learning.level = '';
        item.matching.learning.reason = '';
        item.matching.learning.recommended_type = '';
        item.matching.learning.summary = '';
        item.matching.learning.review_status = '';
        item.matching.learning.suppressed = false;
        item.matching.learning.source = '';
        item.matching.learning.mode = '';
        item.matching.learning.auto_apply = false;
        item.matching.learning.model_version = '';
        item.matching.learning.recommendation_key = '';
        item.matching.learning.lifecycle_status = '';
        item.matching.learning.signal_state = '';
        item.matching.learning.accepted_count = 0;
        item.matching.learning.rejected_count = 0;
        item.matching.learning.auto_applied_count = 0;
    }

    updateTransactionData(item);
    syncLearningDecisionBaseline(item);
}

function clearLLMRecommendationState(item: ImportTransaction, rememberTombstone: boolean = true): void {
    const llmPayload = ensureLLMMatchingPayload(item);
    llmPayload.suggested_type = '';
    llmPayload.suggested_category_id = undefined;
    llmPayload.suggested_main_category = '';
    llmPayload.suggested_sub_category = '';
    llmPayload.suggested_source_account = '';
    llmPayload.suggested_destination_account = '';
    llmPayload.confidence = 0;
    llmPayload.reason = '';
    llmPayload.review_status = '';
    llmPayload.suppressed = false;
    const previewId = getPreviewId(item);
    if (previewId !== null && rememberTombstone) {
        localLLMSignalTombstonePreviewIds.add(previewId);
        const nextMemory = new Map(llmSessionSignalMemory.value);
        nextMemory.set(previewId, createLLMSignalMemoryTombstone());
        llmSessionSignalMemory.value = nextMemory;
    }
    if (previewId !== null) {
        llmMemoryAppliedPreviewIds.delete(previewId);
    }
    updateTransactionData(item);
}

function createLLMSignalMemoryTombstone(): LLMSignalMemoryState {
    return {
        reviewStatus: '',
        suppressed: false,
        tombstone: true,
        suggestedMainCategory: '',
        suggestedSubCategory: '',
        suggestedSourceAccount: '',
        suggestedDestinationAccount: '',
        confidence: 0,
        reason: ''
    };
}

function syncLearningCandidateFromSessionCandidate(item: ImportTransaction, candidate: MatchingSessionCandidateItem): void {
    const details = candidate.details || {};

    item.learningRecommendationScore = Number(details.score || 0);
    item.learningRecommendationLevel = details.level || '';
    item.learningRecommendationReason = details.reason || '';
    item.learningRecommendationType = details.recommended_type || '';
    item.learningRecommendationSummary = details.summary || '';

    if (item.matching?.learning) {
        item.matching.learning.rule_id = typeof details.rule_id === 'number' ? details.rule_id : null;
        item.matching.learning.score = Number(details.score || 0);
        item.matching.learning.level = details.level || '';
        item.matching.learning.reason = details.reason || '';
        item.matching.learning.recommended_type = details.recommended_type || '';
        item.matching.learning.summary = details.summary || '';
        item.matching.learning.review_status = details.review_status || '';
        item.matching.learning.suppressed = !!details.suppressed;
        item.matching.learning.source = details.source || '';
        item.matching.learning.mode = details.mode || '';
        item.matching.learning.auto_apply = !!details.auto_apply;
        item.matching.learning.model_version = details.model_version || '';
        item.matching.learning.recommendation_key = details.recommendation_key || '';
        item.matching.learning.lifecycle_status = details.lifecycle_status || '';
        item.matching.learning.signal_state = details.signal_state || '';
        item.matching.learning.accepted_count = Number(details.accepted_count || 0);
        item.matching.learning.rejected_count = Number(details.rejected_count || 0);
        item.matching.learning.auto_applied_count = Number(details.auto_applied_count || 0);
    }

    updateTransactionData(item);
    syncLearningDecisionBaseline(item);
}

function getLLMMatchingPayload(item: ImportTransaction): ImportPreviewLLMMatchingPayload {
    return (((item.matching as unknown as { llm?: ImportPreviewLLMMatchingPayload }) || {}).llm || {}) as ImportPreviewLLMMatchingPayload;
}

function ensureLLMMatchingPayload(item: ImportTransaction): ImportPreviewLLMMatchingPayload {
    const nextMatching = {
        ...((item.matching as unknown as Record<string, unknown> | undefined) || {})
    };
    const llmPayload = {
        ...((nextMatching['llm'] as ImportPreviewLLMMatchingPayload | undefined) || {})
    };
    nextMatching['llm'] = llmPayload;
    item.matching = nextMatching as unknown as typeof item.matching;
    return llmPayload;
}

function getLLMSignalType(llmPayload: ImportPreviewLLMMatchingPayload): string {
    return String(llmPayload.suggested_type || '').trim();
}

function getLLMSignalCategoryPath(llmPayload: ImportPreviewLLMMatchingPayload): string {
    return [llmPayload.suggested_main_category || '', llmPayload.suggested_sub_category || '']
        .filter(part => !!part)
        .join('/');
}

function getLLMSignalAccountRoute(llmPayload: ImportPreviewLLMMatchingPayload): string {
    return [llmPayload.suggested_source_account || '', llmPayload.suggested_destination_account || '']
        .filter(part => !!part)
        .join('→');
}

function getLLMSignalStatus(item: ImportTransaction): ImportPreviewSignalStatus | null {
    const llmPayload = getLLMMatchingPayload(item);
    const reviewStatus = String(llmPayload.review_status || '').trim().toLowerCase();
    if (reviewStatus === 'accepted' || reviewStatus === 'rejected') {
        return reviewStatus;
    }

    const hasPendingSignal = !!getLLMSignalCategoryPath(llmPayload)
        || !!getLLMSignalType(llmPayload)
        || !!getLLMSignalAccountRoute(llmPayload)
        || Number(llmPayload.confidence || 0) > 0
        || !!String(llmPayload.reason || '').trim();
    return hasPendingSignal && !llmPayload.suppressed ? 'pending' : null;
}

function buildLLMSignalSummary(llmPayload: ImportPreviewLLMMatchingPayload): string {
    return [
        getLLMSignalType(llmPayload),
        getLLMSignalCategoryPath(llmPayload),
        getLLMSignalAccountRoute(llmPayload)
    ].filter(part => !!part).join(' | ');
}

function mergePreviewMatchingPayload(
    currentMatching: ImportPreviewRecord['matching'] | ImportTransaction['matching'] | undefined,
    incomingMatching: ImportPreviewRecord['matching'] | undefined
): ImportPreviewRecord['matching'] | ImportTransaction['matching'] | undefined {
    if (!incomingMatching) {
        return currentMatching;
    }

    const currentRecord = ((currentMatching as unknown as Record<string, unknown>) || {});
    const incomingRecord = (incomingMatching as unknown as Record<string, unknown>);
    const incomingLLM = incomingRecord['llm'] as ImportPreviewLLMMatchingPayload | undefined;

    const {
        annotation: _currentAnnotation,
        identity_validation: _currentIdentityValidation,
        ...currentWithoutClearableReviewState
    } = currentRecord;
    const nextMatching = {
        ...currentWithoutClearableReviewState,
        ...incomingRecord
    } as Record<string, unknown>;

    if (Object.prototype.hasOwnProperty.call(incomingRecord, 'llm')) {
        nextMatching['llm'] = incomingLLM;
    } else {
        delete nextMatching['llm'];
    }

    if (!Object.prototype.hasOwnProperty.call(incomingRecord, 'annotation')) {
        delete nextMatching['annotation'];
    }
    if (!Object.prototype.hasOwnProperty.call(incomingRecord, 'identity_validation')) {
        delete nextMatching['identity_validation'];
    }

    return nextMatching as unknown as ImportPreviewRecord['matching'];
}

function mergeLLMMatchingFromPayload(item: ImportTransaction, llmPayload: ImportPreviewLLMMatchingPayload | undefined): void {
    if (!llmPayload) {
        return;
    }

    const nextLLM = ensureLLMMatchingPayload(item);
    nextLLM.suggested_type = llmPayload.suggested_type || '';
    nextLLM.suggested_category_id = llmPayload.suggested_category_id;
    nextLLM.suggested_main_category = llmPayload.suggested_main_category || '';
    nextLLM.suggested_sub_category = llmPayload.suggested_sub_category || '';
    nextLLM.suggested_source_account = llmPayload.suggested_source_account || '';
    nextLLM.suggested_destination_account = llmPayload.suggested_destination_account || '';
    nextLLM.confidence = Number(llmPayload.confidence || 0);
    nextLLM.reason = llmPayload.reason || '';
    nextLLM.review_status = llmPayload.review_status || '';
    nextLLM.suppressed = !!llmPayload.suppressed;
}

function syncTransactionFromLLMPreviewPayload(
    item: ImportTransaction,
    payload: {
        preview?: ImportPreviewRecord | null;
        matching?: { llm?: ImportPreviewLLMMatchingPayload } | null;
        applied_fields?: string[];
    }
): void {
    const previewData = payload.preview;
    if (previewData) {
        const nextType = getImportPreviewTransactionTypeNumber(previewData.preview_type);
        if (nextType !== undefined) {
            item.type = nextType;
        }
        setTransactionCategoryFromId(
            item,
            resolveImportPreviewCategoryId(previewData, allCategoriesMap.value)
        );
        item.sourceAccountId = previewData.preview_source_account_id ? String(previewData.preview_source_account_id) : '';
        item.destinationAccountId = previewData.preview_destination_account_id ? String(previewData.preview_destination_account_id) : '';
        item.comment = previewData.preview_description || item.comment;
        item.counterparty = previewData.preview_counterparty || item.counterparty;
        item.paymentMethod = previewData.preview_payment_method || item.paymentMethod;
        item.parserId = previewData.preview_parser_id || item.parserId;
        item.parserTags = Array.isArray(previewData.preview_parser_tags)
            ? previewData.preview_parser_tags
            : item.parserTags;
        syncPreviewRowVersionToImportTransaction(item, previewData);
        // 决策/自动推荐响应携带的 preview_state 是信号状态的唯一权威，必须与标量字段一起回写。
        applyImportPreviewStateSnapshot(item, previewData);
    }

    mergeLLMMatchingFromPayload(item, payload.matching?.llm);
    const previewId = getPreviewId(item);
    if (previewId !== null) {
        serverAuthoritativeLLMPreviewIds.add(previewId);
        localLLMSignalTombstonePreviewIds.delete(previewId);
        llmMemoryAppliedPreviewIds.delete(previewId);
    }

    updateTransactionData(item);
    syncTransferDecisionBaseline(item);
    syncLearningDecisionBaseline(item);
    getPreviewState(item)._shouldClearLlmDecision = false;
}

function applyLLMSignalMemoryToTransactions(transactions: ImportTransaction[] = []): void {
    for (const transaction of transactions) {
        const previewId = getPreviewId(transaction);
        if (previewId === null) {
            continue;
        }

        const memorySignal = llmSessionSignalMemory.value.get(previewId);
        if (!memorySignal) {
            continue;
        }

        const llmPayload = getLLMMatchingPayload(transaction);
        const statusAuthority = resolveSignalStatusAuthority(
            llmPayload.review_status,
            llmPayload.status,
            llmPayload.lifecycle_status,
            llmPayload.signal_state
        );
        if (serverAuthoritativeLLMPreviewIds.has(previewId) || statusAuthority.authoritative) {
            continue;
        }

        if (memorySignal.tombstone) {
            clearLLMRecommendationState(transaction);
            continue;
        }

        mergeLLMMatchingFromPayload(transaction, {
            suggested_type: memorySignal.suggestedType,
            suggested_category_id: memorySignal.suggestedCategoryId,
            suggested_main_category: memorySignal.suggestedMainCategory,
            suggested_sub_category: memorySignal.suggestedSubCategory,
            suggested_source_account: memorySignal.suggestedSourceAccount,
            suggested_destination_account: memorySignal.suggestedDestinationAccount,
            confidence: memorySignal.confidence,
            reason: memorySignal.reason,
            review_status: memorySignal.reviewStatus,
            suppressed: memorySignal.suppressed,
        });
        llmMemoryAppliedPreviewIds.add(previewId);
        updateTransactionData(transaction);
    }
}

async function refreshLLMSessionSignalMemory(force: boolean = false): Promise<void> {
    if (!props.sessionId) {
        llmSessionSignalMemory.value = new Map();
        return;
    }

    if (!force && llmSessionSignalMemory.value.size > 0) {
        applyLLMSignalMemoryToTransactions(importTransactions.value);
        return;
    }

    try {
        const response = await services.getLLMMemoryEvents({
            session_id: props.sessionId,
            limit: 500
        });
        const events = Array.isArray(response.data?.result?.events)
            ? response.data.result.events as LLMMemoryEventItem[]
            : [];
        const nextMemoryMap = buildLLMSignalMemoryMap(events);
        for (const previewId of localLLMSignalTombstonePreviewIds) {
            nextMemoryMap.set(previewId, createLLMSignalMemoryTombstone());
        }
        llmSessionSignalMemory.value = nextMemoryMap;
        applyLLMSignalMemoryToTransactions(importTransactions.value);
    } catch (error) {
        logger.error('[LLM Memory] 加载失败:', error);
    }
}

function hasTransferDecisionRelevantDraftChanges(item: ImportTransaction): boolean {
    const baseline = getPreviewState(item)._previewDecisionBaseline;
    if (!baseline) {
        return false;
    }

    return baseline.type !== item.type
        || baseline.categoryId !== (item.categoryId || '')
        || baseline.sourceAccountId !== (item.sourceAccountId || '')
        || baseline.destinationAccountId !== (item.destinationAccountId || '')
        || baseline.recurringTemplateId !== (item.recurringTemplateId || '')
        || baseline.recurringTemplateName !== (item.recurringTemplateName || '')
        || baseline.recurringCandidateCount !== Number(item.recurringCandidateCount || 0)
        || baseline.recurringMatchScore !== Number(item.recurringMatchScore || 0)
        || baseline.recurringMatchReasons !== (item.recurringMatchReasons || '')
        || baseline.recurringMatchedDate !== (item.recurringMatchedDate || '');
}

function restoreTransferSuggestionDecisionState(item: ImportTransaction, baseline: TransferDecisionPreviewBaseline): void {
    if (!item.matching?.transfer) {
        return;
    }

    item.matching.transfer.review_status = baseline.reviewStatus;
    item.matching.transfer.reviewed_type = baseline.reviewedType;
    item.matching.transfer.suppressed = baseline.suppressed;
}

function clearTransferSuggestionState(item: ImportTransaction): void {
    item.suggestedType = undefined;
    item.transferSuggestionScore = 0;
    item.transferSuggestionReason = '';
    if (item.matching?.transfer) {
        item.matching.transfer.review_status = '';
        item.matching.transfer.reviewed_type = '';
        item.matching.transfer.suppressed = false;
        item.matching.transfer.candidate_type = '';
        item.matching.transfer.score = 0;
        item.matching.transfer.level = '';
        item.matching.transfer.reason = '';
        item.matching.transfer.source_chain = [];
    }
    updateTransactionData(item);
}

function syncTransferDecisionDraftState(item: ImportTransaction): void {
    const previewState = getPreviewState(item);
    const baseline = previewState._previewDecisionBaseline;
    if (!baseline) {
        syncTransferDecisionBaseline(item);
        return;
    }

    if (!hasTransferDecisionRelevantDraftChanges(item)) {
        previewState._shouldClearTransferDecision = false;
        restoreTransferSuggestionDecisionState(item, baseline);
        return;
    }

    const shouldClearTransferDecision = baseline.reviewStatus === 'pending';
    previewState._shouldClearTransferDecision = shouldClearTransferDecision;

    if (shouldClearTransferDecision) {
        clearTransferSuggestionState(item);
    }
}

function syncLearningDecisionDraftState(item: ImportTransaction): void {
    const previewState = getPreviewState(item);
    if (previewState._shouldClearLearningDecision) {
        return;
    }

    if (!item.hasPendingLearningRecommendation()) {
        previewState._shouldClearLearningDecision = false;
        return;
    }

    if (!hasLearningDecisionTextDraftChanges(item) && !shouldBlockLearningDecisionOnSync(item)) {
        previewState._shouldClearLearningDecision = false;
        return;
    }

    previewState._shouldClearLearningDecision = true;
    clearLearningRecommendationState(item);
    previewState._shouldClearLearningDecision = true;
}

function syncLLMDecisionDraftState(item: ImportTransaction): void {
    const previewState = getPreviewState(item);
    if (previewState._shouldClearLlmDecision) {
        return;
    }

    if (getLLMSignalStatus(item) !== 'pending') {
        previewState._shouldClearLlmDecision = false;
        return;
    }

    if (!hasLearningDecisionTextDraftChanges(item) && !shouldBlockLearningDecisionOnSync(item)) {
        previewState._shouldClearLlmDecision = false;
        return;
    }

    previewState._shouldClearLlmDecision = true;
    clearLLMRecommendationState(item);
}

function syncActionableSuggestionDraftState(item: ImportTransaction): void {
    syncTransferDecisionDraftState(item);
    syncLearningDecisionDraftState(item);
    syncLLMDecisionDraftState(item);
}

function commitEditingTransactionDraft(): void {
    if (!editingTransaction.value) {
        return;
    }

    editingTransaction.value.tagIds = editingTags.value;
    updateTransactionData(editingTransaction.value);
    syncActionableSuggestionDraftState(editingTransaction.value);
    cacheServerPagedDraft(editingTransaction.value);
    editingTags.value = [];
    editingTransaction.value = null;
}

function shouldClearTransferDecisionOnSync(item: ImportTransaction): boolean {
    return !!getPreviewState(item)._shouldClearTransferDecision;
}

function shouldClearLearningDecisionOnSync(item: ImportTransaction): boolean {
    return !!getPreviewState(item)._shouldClearLearningDecision;
}

function shouldClearLlmDecisionOnSync(item: ImportTransaction): boolean {
    return !!getPreviewState(item)._shouldClearLlmDecision;
}

function getPreviewId(item: ImportTransaction): number | null {
    const previewId = getPreviewState(item)._previewId;
    return typeof previewId === 'number' ? previewId : null;
}

function hasDecisionLoadingId(loadingIds: number[], previewId: number): boolean {
    return loadingIds.includes(previewId);
}

function addDecisionLoadingId(target: typeof transferDecisionLoadingIds, previewId: number): void {
    if (!hasDecisionLoadingId(target.value, previewId)) {
        target.value = [...target.value, previewId];
    }
}

function removeDecisionLoadingId(target: typeof transferDecisionLoadingIds, previewId: number): void {
    if (hasDecisionLoadingId(target.value, previewId)) {
        target.value = target.value.filter(id => id !== previewId);
    }
}

function isPreviewMatchingDecisionBusy(previewId: number | null): boolean {
    if (isReclassifying.value) {
        return true;
    }

    if (previewId === null) {
        return false;
    }

    return hasDecisionLoadingId(transferDecisionLoadingIds.value, previewId)
        || hasDecisionLoadingId(learningDecisionLoadingIds.value, previewId)
        || hasDecisionLoadingId(llmDecisionLoadingIds.value, previewId)
        || hasDecisionLoadingId(recurringDecisionLoadingIds.value, previewId);
}

function isTransferDecisionBusy(item: ImportTransaction): boolean {
    const previewId = getPreviewId(item);
    return previewId !== null && hasDecisionLoadingId(transferDecisionLoadingIds.value, previewId);
}

function isLearningDecisionBusy(item: ImportTransaction): boolean {
    const previewId = getPreviewId(item);
    return previewId !== null && hasDecisionLoadingId(learningDecisionLoadingIds.value, previewId);
}

function isLLMDecisionBusy(item: ImportTransaction): boolean {
    const previewId = getPreviewId(item);
    return previewId !== null && hasDecisionLoadingId(llmDecisionLoadingIds.value, previewId);
}

function getTransferDecisionExpectedState(item: ImportTransaction): ImportPreviewExpectedState {
    return buildImportCheckDecisionExpectedState({
        sessionId: props.sessionId || '',
        rowVersion: getPreviewRowVersionFromImportTransaction(item),
        reviewStatus: item.getTransferSuggestionReviewStatus(),
        type: item.type,
        categoryId: item.categoryId,
        recurringTemplateId: item.recurringTemplateId,
        sourceAccountId: item.sourceAccountId,
        destinationAccountId: item.destinationAccountId
    });
}

function getLearningDecisionExpectedState(item: ImportTransaction): ImportPreviewExpectedState {
    return buildImportCheckLearningDecisionExpectedState({
        sessionId: props.sessionId || '',
        rowVersion: getPreviewRowVersionFromImportTransaction(item),
        reviewStatus: item.getLearningRecommendationReviewStatus(),
        type: item.type,
        categoryId: item.categoryId,
        recurringTemplateId: item.recurringTemplateId,
        sourceAccountId: item.sourceAccountId,
        destinationAccountId: item.destinationAccountId
    });
}

function getLLMDecisionExpectedState(item: ImportTransaction): ImportPreviewExpectedState {
    return buildImportCheckDecisionExpectedState({
        sessionId: props.sessionId || '',
        rowVersion: getPreviewRowVersionFromImportTransaction(item),
        reviewStatus: item.matching?.llm?.review_status || '',
        type: item.type,
        categoryId: item.categoryId,
        recurringTemplateId: item.recurringTemplateId,
        sourceAccountId: item.sourceAccountId,
        destinationAccountId: item.destinationAccountId
    });
}

function getActionErrorMessage(error: unknown, fallbackMessage: string): string {
    const responseError = (error as { response?: { data?: { error?: string } } })?.response?.data?.error;
    if (typeof responseError === 'string' && responseError.trim()) {
        return responseError.trim();
    }

    if (error instanceof Error && error.message.trim()) {
        return error.message.trim();
    }

    return fallbackMessage;
}

interface LLMAnalysisErrorDetails {
    code: string;
    status?: number;
}

function getLLMAnalysisErrorDetails(error: unknown): LLMAnalysisErrorDetails {
    const response = (error as {
        response?: {
            status?: number;
            data?: Record<string, unknown>;
        };
    })?.response;
    const data = response?.data;
    const code = data?.['code'] || data?.['error_code'] || data?.['error'];

    return {
        code: typeof code === 'string' ? code : '',
        status: response?.status
    };
}

function getLLMAnalysisErrorMessageKey(details: LLMAnalysisErrorDetails): string {
    if (details.code === 'LLM_DISABLED') {
        return 'LLM is disabled. Enable LLM config before generating rule candidates.';
    }

    if (details.code === 'IMPORT_SESSION_NOT_FOUND' || details.status === 404) {
        return 'LLM session analysis cannot run because the import session is missing.';
    }

    if (
        details.code === 'PREVIEW_SELECTION_EMPTY'
        || details.code === 'PREVIEW_SELECTION_INSUFFICIENT'
        || details.status === 422
    ) {
        return 'Selected preview rows are insufficient for LLM rule induction. Select more rows with category and transaction details.';
    }

    if (details.code === 'PREVIEW_SELECTION_TOO_LARGE') {
        return 'Too many preview rows selected for LLM session analysis.';
    }

    if (
        details.code === 'LLM_PROVIDER_UNAVAILABLE'
        || details.status === 503
    ) {
        return 'LLM connection failed. Check LLM config and provider availability.';
    }

    return 'LLM session analysis failed. Please check your LLM config and selected preview rows.';
}

function resolvePreviewCategoryId(previewData: ImportPreviewRecord): string {
    return resolveImportPreviewCategoryId(previewData, allCategoriesMap.value);
}

function resolvePreviewDecisionItem(
    payload: { previewItem?: unknown, preview?: unknown } | null | undefined,
    previewId: number
): ImportPreviewRecord | null {
    if (payload && typeof payload.previewItem === 'object' && payload.previewItem !== null) {
        const previewItem = payload.previewItem as ImportPreviewRecord;
        if (Number(previewItem.id) === previewId) {
            return previewItem;
        }
    }

    const previewData = Array.isArray(payload?.preview)
        ? payload.preview as ImportPreviewRecord[]
        : [];
    return previewData.find(preview => Number(preview.id) === previewId) || null;
}

function getImportDecisionErrorMessage(error: unknown, fallbackMessage: string): string {
    const responseError = (error as { response?: { data?: { error?: unknown } } })
        ?.response?.data?.error;
    if (typeof responseError === 'string' && responseError.trim()) {
        return responseError.trim();
    }
    if (error instanceof Error && error.message.trim()) {
        return error.message.trim();
    }
    if (typeof error === 'string' && error.trim()) {
        return error.trim();
    }
    return fallbackMessage;
}

function getRecurringDecisionErrorMessage(error: unknown): string {
    const response = (error as { response?: { status?: unknown; data?: { error?: unknown } } })
        ?.response;
    const responseError = response?.data?.error;
    if (typeof responseError === 'string' && responseError.trim()) {
        return responseError.trim();
    }
    if (typeof response?.status === 'number') {
        return response.status >= 500
            ? 'Internal Server Error'
            : `Recurring match request failed (${response.status})`;
    }
    return error instanceof Error && error.message.trim()
        ? error.message.trim()
        : 'Recurring match failed';
}

function syncTransactionFromPreviewDecision(item: ImportTransaction, previewData: ImportPreviewRecord): void {
    const previousType = item.type;
    const nextType = getImportPreviewTransactionTypeNumber(previewData.preview_type);
    if (nextType !== undefined) {
        item.type = nextType;
    }

    const resolvedCategoryId = resolvePreviewCategoryId(previewData)
        || (item.type === TransactionType.Transfer ? getDefaultCategoryIdForTransactionType(item.type) : '');
    setTransactionCategoryFromId(item, resolvedCategoryId);
    if (!resolvedCategoryId && nextType === undefined && previousType === item.type) {
        item.originalCategoryName = previewData.preview_sub_category || previewData.preview_main_category || '';
        item.actualCategoryName = item.originalCategoryName;
    }
    item.sourceAccountId = previewData.preview_source_account_id ? String(previewData.preview_source_account_id) : '';
    item.destinationAccountId = previewData.preview_destination_account_id ? String(previewData.preview_destination_account_id) : '';
    item.sourceAmountCents = normalizeImportPreviewAmountCents(
        previewData.preview_amount_cents,
        item.sourceAmountCents || 0
    );
    item.destinationAmountCents = normalizeImportPreviewAmountCents(
        previewData.preview_destination_amount_cents,
        item.destinationAmountCents || 0
    );

    item.suggestedType = getImportPreviewTransactionTypeNumber(previewData.suggested_preview_type);
    item.transferSuggestionScore = Number(previewData.transfer_suggestion_score || 0);
    item.transferSuggestionLevel = previewData.transfer_suggestion_level || '';
    item.transferSuggestionReason = previewData.transfer_suggestion_reason || '';
    item.investmentSignalScore = Number(previewData.investment_signal_score || 0);
    item.investmentSignalLevel = previewData.investment_signal_level || '';
    item.investmentSignalReason = previewData.investment_signal_reason || '';
    item.learningRecommendationScore = Number(previewData.learning_recommendation_score || 0);
    item.learningRecommendationLevel = previewData.learning_recommendation_level || '';
    item.learningRecommendationReason = previewData.learning_recommendation_reason || '';
    item.learningRecommendationType = previewData.learning_recommendation_type || '';
    item.learningRecommendationSummary = previewData.learning_recommendation_summary || '';
    item.investmentPlatform = previewData.investment_platform || '';
    item.investmentProduct = previewData.investment_product || '';
    item.parserId = previewData.preview_parser_id || '';
    item.parserTags = Array.isArray(previewData.preview_parser_tags) ? previewData.preview_parser_tags : [];
    item.dedupType = previewData.dedup_type || '';
    item.dedupSourceIds = Array.isArray(previewData.dedup_source_ids)
        ? previewData.dedup_source_ids
        : item.dedupSourceIds;
    item.matching = mergePreviewMatchingPayload(item.matching, previewData.matching) as unknown as typeof item.matching;
    const previewId = getPreviewId(item);
    if (previewId !== null) {
        serverAuthoritativeLLMPreviewIds.add(previewId);
        if (!previewData.matching?.llm) {
            localLLMSignalTombstonePreviewIds.add(previewId);
        }
    }
    item.isManuallyAnnotated = !!previewData.preview_is_manually_annotated || !!previewData.matching?.annotation?.is_manually_annotated;

    item.recurringTemplateId = previewData.preview_recurring_id ? String(previewData.preview_recurring_id) : '';
    item.recurringTemplateName = previewData.preview_recurring_name || '';
    item.recurringCandidateCount = Number(previewData.preview_recurring_candidate_count || 0);
    item.recurringMatchScore = Number(previewData.preview_recurring_match_score || 0);
    item.recurringMatchReasons = previewData.preview_recurring_match_reasons || '';
    item.recurringMatchedDate = previewData.preview_recurring_matched_date || '';
    syncPreviewRowVersionToImportTransaction(item, previewData);
    // 审核/冲突回读返回的 preview_state 必须回写，否则 transfer、learning、llm 信号状态保持旧快照。
    applyImportPreviewStateSnapshot(item, previewData);

    updateTransactionData(item);
    syncTransferDecisionBaseline(item);
    syncLearningDecisionBaseline(item);
    getPreviewState(item)._shouldClearLlmDecision = false;
}

function getTransferDecisionMessageKey(decision: 'accept' | 'reject' | 'clear'): string {
    if (decision === 'accept') {
        return 'Transfer Suggestion Accepted';
    }

    if (decision === 'reject') {
        return 'Transfer Suggestion Rejected';
    }

    return 'Clear Transfer Decision';
}

function getLearningDecisionMessageKey(decision: 'accept' | 'reject' | 'clear'): string {
    if (decision === 'accept') {
        return 'Learning Suggestion Accepted';
    }

    if (decision === 'reject') {
        return 'Learning Suggestion Rejected';
    }

    return 'Clear Learning Decision';
}

function shouldBlockSignalActionWhileEditing(message: string): boolean {
    if (!isEditing.value) {
        return false;
    }

    snackbar.value?.showMessage(message);
    return true;
}

async function reviewTransferSuggestion(
    item: ImportTransaction,
    decision: 'accept' | 'reject' | 'clear'
): Promise<void> {
    const previewId = getPreviewId(item);
    if (!props.sessionId || previewId === null) {
        snackbar.value?.showMessage('No session ID available');
        return;
    }

    if (shouldBlockSignalActionWhileEditing('Please sync manual preview edits before reviewing transfer suggestions')) {
        return;
    }

    if (isPreviewMatchingDecisionBusy(previewId)) {
        return;
    }

    if (shouldClearTransferDecisionOnSync(item)) {
        snackbar.value?.showMessage('Please sync manual preview edits before reviewing transfer suggestions');
        return;
    }

    addDecisionLoadingId(transferDecisionLoadingIds, previewId);
    logger.info(`[转账建议决策] 开始: preview_id=${previewId}, decision=${decision}`);

    try {
        const response = await services.reviewImportTransferDecision({
            previewId,
            decision,
            payload: {
                expectedState: getTransferDecisionExpectedState(item),
                responseMode: 'preview-item'
            }
        });
        const result = response.data.result;

        const replacement = resolveDecisionPreviewReplacement(result);
        if (replacement) {
            commitEditingTransactionDraft();
            emit('reclassified', replacement.upsertedPreviewItems, replacement.removedPreviewIds);
            logger.info(`[转账建议决策] 原子替换: removed=${replacement.removedPreviewIds.length}, upserted=${replacement.upsertedPreviewItems.length}`);
            snackbar.value?.showMessage(tt(getTransferDecisionMessageKey(decision)));
            return;
        }

        if ((result?.sessionId || result?.session_id || '') !== props.sessionId) {
            throw new Error('Transfer decision response is out of date');
        }

        commitEditingTransactionDraft();

        const refreshedPreview = resolvePreviewDecisionItem(result, previewId);
        if (!refreshedPreview) {
            throw new Error('Transfer decision response missing preview item');
        }

        syncTransactionFromPreviewDecision(item, refreshedPreview);
        logger.info(`[转账建议决策] 完成: preview_id=${previewId}, decision=${decision}`);

        snackbar.value?.showMessage(tt(getTransferDecisionMessageKey(decision)));
    } catch (error) {
        const conflict = services.getImportPreviewRowVersionConflict(error);
        if (conflict && Number(conflict.previewItem.id) === previewId) {
            commitEditingTransactionDraft();
            syncTransactionFromPreviewDecision(item, conflict.previewItem);
            rebaseImportPreviewTextSyncConflict(item, conflict.previewItem);
        }
        logger.error(`[转账建议决策] 失败: ${error}`);
        snackbar.value?.showMessage(getImportDecisionErrorMessage(error, 'Transfer decision failed'));
    } finally {
        removeDecisionLoadingId(transferDecisionLoadingIds, previewId);
    }
}

async function reviewLearningSuggestion(
    item: ImportTransaction,
    decision: 'accept' | 'reject' | 'clear'
): Promise<void> {
    const previewId = getPreviewId(item);
    if (!props.sessionId || previewId === null) {
        snackbar.value?.showMessage('No session ID available');
        return;
    }

    if (shouldBlockSignalActionWhileEditing(tt('Please sync manual preview edits before reviewing learning suggestions'))) {
        return;
    }

    if (isPreviewMatchingDecisionBusy(previewId)) {
        return;
    }

    const candidateId = `preview:${previewId}:learning`;

    addDecisionLoadingId(learningDecisionLoadingIds, previewId);
    logger.info(`[学习建议决策] 开始: preview_id=${previewId}, decision=${decision}`);

    if (shouldBlockLearningDecisionOnSync(item)) {
        snackbar.value?.showMessage(tt('Please sync manual preview edits before reviewing learning suggestions'));
        removeDecisionLoadingId(learningDecisionLoadingIds, previewId);
        return;
    }

    if (hasLearningDecisionTextDraftChanges(item)) {
        const synced = await syncLearningDecisionDraftToPreview(item, candidateId);
        if (!synced) {
            removeDecisionLoadingId(learningDecisionLoadingIds, previewId);
            return;
        }
    }

    const payload: ImportPreviewCandidateActionPayload = {
        expectedState: getLearningDecisionExpectedState(item),
        responseMode: 'preview-item'
    };
    const learningCandidate = item.matching?.learning;
    const isModelCandidate = (learningCandidate?.source || '').trim().toLowerCase() === 'model';
    if (isModelCandidate) {
        payload['modelVersion'] = learningCandidate?.model_version || '';
    }

    if (decision === 'accept') {
        const ruleId = learningCandidate?.rule_id;
        if (!isModelCandidate && (typeof ruleId !== 'number' || ruleId <= 0)) {
            snackbar.value?.showMessage('Learning candidate not available');
            removeDecisionLoadingId(learningDecisionLoadingIds, previewId);
            return;
        }

        if (typeof ruleId === 'number' && ruleId > 0) {
            payload['ruleId'] = ruleId;
        }
    }
    try {
        let response;
        if (decision === 'accept') {
            response = await services.acceptMatchingCandidate({ candidateId, payload });
        } else if (decision === 'reject') {
            response = await services.rejectMatchingCandidate({ candidateId, payload });
        } else {
            response = await services.clearMatchingCandidate({ candidateId, payload });
        }

        const result = response.data?.result;
        if (!result || (result.sessionId || '') !== props.sessionId) {
            throw new Error('Learning decision response is out of date');
        }

        commitEditingTransactionDraft();

        const refreshedPreview = resolvePreviewDecisionItem(
            result as { previewItem?: unknown, preview?: unknown },
            previewId
        );
        if (!refreshedPreview) {
            throw new Error('Learning decision response missing preview item');
        }

        syncTransactionFromPreviewDecision(item, refreshedPreview);
        logger.info(`[学习建议决策] 完成: preview_id=${previewId}, decision=${decision}`);
        snackbar.value?.showMessage(tt(getLearningDecisionMessageKey(decision)));
    } catch (error) {
        const conflict = services.getImportPreviewRowVersionConflict(error);
        if (conflict && Number(conflict.previewItem.id) === previewId) {
            syncTransactionFromPreviewDecision(item, conflict.previewItem);
            rebaseImportPreviewTextSyncConflict(item, conflict.previewItem);
        } else {
            try {
                const refreshedCandidate = await fetchMatchingSessionCandidate(candidateId);
                if (refreshedCandidate) {
                    syncLearningCandidateFromSessionCandidate(item, refreshedCandidate);
                }
            } catch (refreshError) {
                logger.error('[学习建议决策] 服务端状态回读失败:', refreshError);
            }
        }
        const actionErrorText = getActionErrorMessage(error, 'Learning decision failed');
        logger.error(`[学习建议决策] 失败: ${actionErrorText}`, error);
        snackbar.value?.showMessage(actionErrorText);
    } finally {
        removeDecisionLoadingId(learningDecisionLoadingIds, previewId);
    }
}

async function reviewLLMRecommendation(
    item: ImportTransaction,
    decision: 'accept' | 'reject'
): Promise<void> {
    const previewId = getPreviewId(item);
    if (!props.sessionId || previewId === null) {
        snackbar.value?.showMessage('No session ID available');
        return;
    }

    if (shouldBlockSignalActionWhileEditing(tt('Please sync manual preview edits before reviewing LLM suggestions'))) {
        return;
    }

    if (isPreviewMatchingDecisionBusy(previewId)) {
        return;
    }

    addDecisionLoadingId(llmDecisionLoadingIds, previewId);
    logger.info(`[LLM 建议决策] 开始: preview_id=${previewId}, decision=${decision}`);

    try {
        const suggestion = {
            ...getLLMMatchingPayload(item)
        };
        const response = decision === 'accept'
            ? await services.llmPreviewRecommendAccept({
                sessionId: props.sessionId,
                previewId,
                suggestion,
                expectedState: getLLMDecisionExpectedState(item)
            })
            : await services.llmPreviewRecommendReject({
                sessionId: props.sessionId,
                previewId,
                suggestion,
                expectedState: getLLMDecisionExpectedState(item)
            });

        const result = response.data?.result;
        const responseSessionId = result?.session_id || result?.sessionId || '';
        if (!result || responseSessionId !== props.sessionId) {
            throw new Error('LLM recommendation response is out of date');
        }

        syncTransactionFromLLMPreviewPayload(item, result);
        await refreshLLMSessionSignalMemory(true);
        logger.info(`[LLM 建议决策] 完成: preview_id=${previewId}, decision=${decision}`);
        snackbar.value?.showMessage(tt(decision === 'accept' ? 'LLM Suggestion Accepted' : 'LLM Suggestion Rejected'));
    } catch (error) {
        const conflict = services.getImportPreviewRowVersionConflict(error);
        if (conflict && Number(conflict.previewItem.id) === previewId) {
            syncTransactionFromPreviewDecision(item, conflict.previewItem);
            rebaseImportPreviewTextSyncConflict(item, conflict.previewItem);
        } else {
            await refreshLLMSessionSignalMemory(true);
        }
        const actionErrorText = getActionErrorMessage(error, 'LLM recommendation decision failed');
        logger.error(`[LLM 建议决策] 失败: ${actionErrorText}`, error);
        snackbar.value?.showMessage(actionErrorText);
    } finally {
        removeDecisionLoadingId(llmDecisionLoadingIds, previewId);
    }
}

async function fetchMatchingSessionCandidate(candidateId: string): Promise<MatchingSessionCandidateItem | null> {
    if (!props.sessionId) {
        return null;
    }

    const response = await services.getMatchingSessionCandidates({
        sessionId: props.sessionId
    });
    const candidates = response.data?.result?.candidates || [];
    return candidates.find(candidate => candidate.candidate_id === candidateId) || null;
}

async function syncLearningDecisionDraftToPreview(item: ImportTransaction, candidateId: string): Promise<boolean> {
    const previewId = getPreviewId(item);
    if (!props.sessionId || !previewId) {
        snackbar.value?.showMessage('No session ID available');
        return false;
    }

    const payload = buildImportCheckLearningPreviewTextSyncPayload({
        previewId,
        counterparty: item.counterparty,
        paymentMethod: item.paymentMethod,
        comment: item.comment,
        selected: item.selected
    });
    if (!payload) {
        snackbar.value?.showMessage('Preview text sync failed');
        return false;
    }

    try {
        const response = await services.updateImportPreviewItem({
            sessionId: props.sessionId,
            payload: {
                ...payload,
                expectedRowVersion: getPreviewRowVersionFromImportTransaction(item),
                responseMode: 'preview-item'
            }
        });

        if (!response.data?.result?.updated) {
            throw new Error('Preview text sync failed');
        }

        const refreshedPreview = resolvePreviewDecisionItem(
            { previewItem: response.data.result.previewItem },
            previewId
        );
        if (refreshedPreview) {
            syncTransactionFromPreviewDecision(item, refreshedPreview);
            return true;
        }

        const refreshedCandidate = await fetchMatchingSessionCandidate(candidateId);
        if (!refreshedCandidate) {
            clearLearningRecommendationState(item);
            snackbar.value?.showMessage('Learning candidate not available');
            return false;
        }

        syncLearningCandidateFromSessionCandidate(item, refreshedCandidate);
        return true;
    } catch (error) {
        const conflict = services.getImportPreviewRowVersionConflict(error);
        if (conflict) {
            syncTransactionFromPreviewDecision(item, conflict.previewItem);
            rebaseImportPreviewTextSyncConflict(item, conflict.previewItem);
        }
        const actionErrorText = getActionErrorMessage(error, 'Failed to sync preview text edits before reviewing learning suggestions');
        logger.error(`[学习建议预览同步] 失败: ${actionErrorText}`, error);
        snackbar.value?.showMessage(actionErrorText);
        return false;
    }
}

const {
    getImportPreviewHistoryRewriteOperation,
    getImportPreviewSignalViewModel,
    getImportTransactionRowKey
} = useImportCheckDataSignals({
    importTransactions,
    translate: tt,
    getPreviewId,
    getLLMMatchingPayload,
    getLLMSignalStatus,
    getLLMSignalCategoryPath,
    buildLLMSignalSummary,
    getRecurringMatchSummary,
    getPrimaryRecurringReason,
    formatAmountWithCurrency: formatAmountToLocalizedNumeralsWithCurrency
});
const {
    getAnnotationListTitle,
    getAnnotationIssues,
    getAnnotationSummary,
    hasBaselineAnnotationIssue,
    hasCurrentAnnotationIssue,
    hasMissingCategoryIssue,
    hasMissingDestinationAccountIssue,
    hasMissingSourceAccountIssue,
    hasTransferAccountReviewIssue,
    importTransactionSelectionSummary,
    needsAnnotation
} = useImportCheckDataAnnotations({
    translate: tt,
    isTransactionCategoryAccepted,
    isKnownAccountId,
    requiresDestinationAccount,
    getTrackedTransactionsForSelection,
    getDisplayDateTime
});

// 批量编辑分类：根据选中的交易类型获取分类列表
function getBatchCategoryItems(): TransactionCategory[] {
    return getCategoriesForType(batchCategoryType.value);
}

// 批量编辑账户：可用账户列表
const availableAccounts = computed<Account[]>(() => allVisibleAccounts.value);
const reclassifyDiffSummary = ref<ReclassifyDiffSummary | null>(null);

function captureReclassifyBeforeSnapshots(): Map<number, ReclassifyRowSnapshot> {
    const snapshots = new Map<number, ReclassifyRowSnapshot>();
    for (const transaction of getTrackedTransactionsForSelection()) {
        const previewId = getPreviewId(transaction);
        if (previewId === null) continue;
        const categoryPath = getAcceptedCategoryPathForTransaction(transaction);
        snapshots.set(previewId, {
            previewId,
            categoryLabel: resolveReclassifyCategoryLabel({
                displayCategory: categoryPath?.displayCategory,
                actualCategoryName: transaction.actualCategoryName,
                originalCategoryName: transaction.originalCategoryName
            }),
            sourceAccountLabel: resolveReclassifyAccountLabel(
                transaction.sourceAccountId,
                allAccountsMap.value,
                transaction.originalSourceAccountName || ''
            ),
            destinationAccountLabel: resolveReclassifyAccountLabel(
                transaction.destinationAccountId,
                allAccountsMap.value,
                transaction.originalDestinationAccountName || ''
            )
        });
    }
    return snapshots;
}

function captureReclassifyIdentityBaselines(): Map<number, ReclassifyIdentityBaseline> {
    const baselines = new Map<number, ReclassifyIdentityBaseline>();
    for (const transaction of getTrackedTransactionsForSelection()) {
        const previewId = getPreviewId(transaction);
        if (previewId === null) continue;
        const serverBaseline = serverPagedMode.value ? serverPagedDraftBaselines.value.get(previewId) : undefined;
        const decisionBaseline = getPreviewState(transaction)._previewDecisionBaseline;
        const source = serverBaseline || decisionBaseline;
        if (source) {
            baselines.set(previewId, {
                categoryId: String(source.categoryId || ''),
                sourceAccountId: String(source.sourceAccountId || ''),
                destinationAccountId: String(source.destinationAccountId || ''),
            });
        }
    }
    return baselines;
}

function resolveReclassifyPreviewSnapshot(preview: ImportPreviewRecord, previewId: number): ReclassifyRowSnapshot {
    const resolvedCategoryId = resolvePreviewCategoryId(preview);
    const categoryPath = resolvedCategoryId ? resolveImportPreviewCategoryPath(resolvedCategoryId, allCategoriesMap.value) : null;
    return {
        previewId,
        categoryLabel: resolveReclassifyCategoryLabel({
            displayCategory: categoryPath?.displayCategory,
            previewMainCategory: preview.preview_main_category,
            previewSubCategory: preview.preview_sub_category,
            rawCategoryId: preview.category_id ?? preview.categoryId
        }),
        sourceAccountLabel: resolveReclassifyAccountLabel(preview.preview_source_account_id, allAccountsMap.value),
        destinationAccountLabel: resolveReclassifyAccountLabel(preview.preview_destination_account_id, allAccountsMap.value)
    };
}

function captureReclassifyDispatchedDraftStates(): Map<number, ImportPreviewEditableDraftState> {
    const states = new Map<number, ImportPreviewEditableDraftState>();
    for (const transaction of getTrackedTransactionsForSelection()) {
        const previewId = getPreviewId(transaction);
        if (previewId !== null) {
            states.set(previewId, captureImportPreviewEditableDraftState(transaction));
        }
    }
    return states;
}

/** 中文说明：若行在重分类请求发出后又被本地编辑，则不得丢弃或覆盖该草稿，保留给后续保存走 CAS 冲突处理。 */
function hasReclassifyDraftChangedSinceDispatch(
    previewId: number,
    dispatchedDraftStates: ReadonlyMap<number, ImportPreviewEditableDraftState>
): boolean {
    const current = getTrackedTransactionByPreviewId(previewId);
    const reference = dispatchedDraftStates.get(previewId) ?? serverPagedDraftBaselines.value.get(previewId);
    return !!current && !!reference
        && !isImportPreviewEditableDraftStateEqual(captureImportPreviewEditableDraftState(current), reference);
}

/**
 * v6.55: 重新分类所有预览账单
 * 调用后端 /api/bills/import/v2/reclassify/{session_id} 端点
 * 后端会：
 * 1. 刷新分类规则
 * 2. 按照 dedup_type 分离账单
 * 3. 对不同类型使用不同的分类规则
 * 4. 更新预览表中的分类和账户信息
 * 5. 非空 preview_updates 只返回目标预览行；空数组仍返回完整预览数据
 */
async function reclassifySelected(): Promise<void> {
    if (isReclassifying.value) {
        return;
    }
    commitEditingTransactionDraft();

    // 检查 session_id 是否存在
    if (!props.sessionId) {
        logger.error('[重新分类] 缺少 sessionId');
        snackbar.value?.showMessage('No session ID available');
        return;
    }

    logger.info(`[重新分类] 开始重新分类，session_id=${props.sessionId}`);

    isReclassifying.value = true;
    otherPreviewActionsInFlight.value++;
    reclassifyDiffSummary.value = null;
    try {
        const beforeSnapshots = captureReclassifyBeforeSnapshots();
        const identityBaselines = captureReclassifyIdentityBaselines();
        const trackedUpdates = buildTrackedPreviewUpdates();
        const dispatchedDraftStates = captureReclassifyDispatchedDraftStates();
        const unvisitedBaselines = new Map<number, ImportPreviewRecord>();
        const previewUpdates = await buildReclassifyPreviewUpdates(
            props.sessionId,
            serverPagedMode.value,
            totalImportTransactionCount.value,
            trackedUpdates,
            identityBaselines,
            unvisitedBaselines
        );
        // 未浏览分页行以服务端当前分类/账户作为变更摘要的前值。
        for (const [previewId, preview] of unvisitedBaselines) {
            beforeSnapshots.set(previewId, resolveReclassifyPreviewSnapshot(preview, previewId));
        }
        const response = await services.reclassifyImportPreview({
            sessionId: props.sessionId,
            previewUpdates
        });
        const result = response.data.result;

        logger.info(`[重新分类] 后端返回成功，preview数量: ${result.preview?.length || 0}, ` +
            `session_samples_saved=${result.session_samples_saved || 0}, annotation_applied=${result.annotation_applied || 0}`);

        // 通知父组件使用新数据
        // 父组件 ImportDialog.vue 监听 @reclassified 事件并更新 importTransactions
        const reconciled = reconcileReclassifyPreviewResponse(previewUpdates, result.preview || []);
        // 所有被服务端确认的行均同步最新 _rowVersion；在途期间被继续编辑的行保留本地草稿，不随回执丢弃或替换。
        for (const [index, previewId] of reconciled.confirmedPreviewIds.entries()) {
            const tracked = getTrackedTransactionByPreviewId(previewId);
            if (tracked) {
                syncPreviewRowVersionToImportTransaction(tracked, reconciled.confirmedPreview[index]!);
                cacheServerPagedDraft(tracked);
            }
        }
        const settled = reconciled.confirmedPreviewIds
            .map((previewId, index) => ({ previewId, preview: reconciled.confirmedPreview[index]! }))
            .filter(({ previewId }) => !hasReclassifyDraftChangedSinceDispatch(previewId, dispatchedDraftStates));
        const settledPreview = settled.map(item => item.preview);
        const settledPreviewIds = settled.map(item => item.previewId);
        if (settled.length > 0) {
            [
                serverPagedDrafts.value,
                serverPagedDraftBaselines.value,
                serverPagedSelectionBaselines.value
            ] = dropAcknowledgedServerPagedDraftState(
                serverPagedMode.value,
                settledPreviewIds,
                serverPagedDrafts.value,
                serverPagedDraftBaselines.value,
                serverPagedSelectionBaselines.value
            );
            reclassifyDiffSummary.value = buildReclassifyDiffSummary(
                beforeSnapshots,
                settledPreview,
                resolveReclassifyPreviewSnapshot
            );
            emit('reclassified', settledPreview, settledPreviewIds);
            snackbar.value?.showMessage('format.misc.youHaveUpdatedTransactions', {
                count: getDisplayCount(settledPreview.length)
            });
        } else {
            if (reconciled.confirmedPreview.length > 0 && serverPagedMode.value) {
                emitServerPagedRequest(currentPage.value, countPerPage.value, { force: true, replaceActive: true });
            }
            snackbar.value?.showMessage('No transactions updated');
        }

        logger.info('[重新分类] 完成');

    } catch (error) {
        const conflict = services.getImportPreviewRowVersionConflict(error);
        if (conflict) {
            // 409 冲突时保留用户未落库的本地编辑与草稿，刷新冲突行版本令牌并在分页模式下重拉权威页重基。
            commitEditingTransactionDraft();
            const conflictPreviewId = getPreviewUpdateId(conflict.previewItem as unknown as Record<string, unknown>);
            const tracked = conflictPreviewId !== null ? getTrackedTransactionByPreviewId(conflictPreviewId) : null;
            if (tracked) {
                syncPreviewRowVersionToImportTransaction(tracked, conflict.previewItem);
                cacheServerPagedDraft(tracked);
            }
            if (serverPagedMode.value) {
                emitServerPagedRequest(currentPage.value, countPerPage.value, { force: true, replaceActive: true });
            }
        }
        logger.error(`[重新分类] 失败: ${error}`);
        snackbar.value?.showMessage(getImportDecisionErrorMessage(error, 'Reclassify failed'));
    } finally {
        otherPreviewActionsInFlight.value--;
        isReclassifying.value = false;
    }
}

function buildPreviewUpdatesForTransactions(
    transactions: ImportTransaction[]
): ImportPreviewUpdatePayload[] {
    const validAccountIds = new Set(allVisibleAccounts.value.map(account => String(account.id)));

    return transactions.map(transaction => {
        const previewId = getPreviewId(transaction);
        const categoryPath = getAcceptedCategoryPathForTransaction(transaction);
        const clearTransferDecision = shouldClearTransferDecisionOnSync(transaction);
        const clearLearningDecision = shouldClearLearningDecisionOnSync(transaction);
        const clearLlmDecision = shouldClearLlmDecisionOnSync(transaction);

        return buildImportPreviewUpdateFromTransaction(transaction, {
            categoryPath,
            baseline: serverPagedMode.value && previewId !== null
                ? serverPagedDraftBaselines.value.get(previewId)
                : undefined,
            validAccountIds,
            clearTransferDecision,
            clearLearningDecision,
            clearLlmDecision,
            includeSuggestionDecisionClears: true
        });
    }).filter(item => !!item.id);
}

function captureImportPreviewEditableDraftState(
    transaction: ImportTransaction
): ImportPreviewEditableDraftState {
    return captureImportPreviewEditableDraftStateValue(transaction);
}

function buildPreviewUpdates(options: {
    selectedOnly: boolean;
}): ImportPreviewUpdatePayload[] {
    cacheCurrentPageDrafts();
    const transactions = getTrackedTransactionsForSelection().filter(transaction => (
        !options.selectedOnly || transaction.selected
    ));
    return buildPreviewUpdatesForTransactions(transactions);
}

function buildSelectedPreviewUpdates(): ImportPreviewUpdatePayload[] {
    return buildPreviewUpdates({ selectedOnly: true });
}

function buildTrackedPreviewUpdates(): ImportPreviewUpdatePayload[] {
    return buildPreviewUpdates({ selectedOnly: false });
}

function hasServerPagedValidityDraftChanges(transaction: ImportTransaction): boolean {
    return hasServerPagedValidityDraftStateChanges(
        transaction,
        serverPagedDraftBaselines.value,
        getPreviewId
    );
}

function buildConditionalSelectionPreviewUpdates(
    action: ServerPagedSelectionAction
): ImportPreviewUpdatePayload[] {
    if (!shouldPersistValidityDraftsForSelection(action)) {
        return [];
    }
    return buildPreviewUpdatesForTransactions(
        getTrackedTransactionsForSelection().filter(hasServerPagedValidityDraftChanges)
    );
}

function reconcileServerPagedDraftsAfterSelection(
    persistedPreviewUpdates: ImportPreviewUpdatePayload[]
): void {
    const state = reconcileServerPagedDraftStateAfterSelection({
        persistedPreviewUpdates,
        drafts: serverPagedDrafts.value,
        transactions: importTransactions.value,
        baselines: serverPagedDraftBaselines.value,
        getPreviewId
    });
    serverPagedDrafts.value = state.drafts;
    serverPagedDraftBaselines.value = state.baselines;
    serverPagedSelectionBaselines.value = new Map();
    recordServerPagedSelectionBaselines(Array.from(state.drafts.values()));
}

function getTrackedTransactionByPreviewId(previewId: number): ImportTransaction | null {
    for (const transaction of importTransactions.value) {
        if (getPreviewId(transaction) === previewId) {
            return transaction;
        }
    }

    return serverPagedDrafts.value.get(previewId) || null;
}

function hasSourceBindingDraftChanges(transaction: ImportTransaction): boolean {
    const id = getPreviewId(transaction);
    const baseline = id === null ? undefined : serverPagedDraftBaselines.value.get(id);
    if (!baseline) return true;

    const current = captureImportPreviewEditableDraftState(transaction);
    // Checkbox selection is independent of row changes and the bind preserves it.
    return importPreviewEditableDraftKeys.some(key => key !== 'selected'
        && !isImportPreviewEditableDraftValueEqual(current[key], baseline[key]))
        || shouldClearTransferDecisionOnSync(transaction) || shouldClearLearningDecisionOnSync(transaction)
        || shouldClearLlmDecisionOnSync(transaction);
}

const hasPendingSourceBindingDrafts = computed(() => serverPagedMode.value
    && getTrackedTransactionsForSelection().some(hasSourceBindingDraftChanges));
const hasStaleSourceBindingRows = computed(() => [...sourceBindingAcknowledgedVersions.value]
    .some(([id, version]) => {
        const transaction = getTrackedTransactionByPreviewId(id);
        return !!transaction && (getPreviewState(transaction)._rowVersion ?? 0) < version;
    }));

function reconcileSourceBinding(
    row: ImportPreviewRecord,
    expectedRowVersion: number,
    authoritativeTransaction: ImportTransaction
): boolean {
    const transaction = getTrackedTransactionByPreviewId(row.id);
    if (!transaction) return false;
    const version = getPreviewState(transaction)._rowVersion ?? 0;
    if (version >= row.row_version) return true;
    if (row.row_version < (sourceBindingAcknowledgedVersions.value.get(row.id) ?? 0)) return false;

    if (!importTransactions.value.includes(transaction) || version !== expectedRowVersion
        || isEditing.value || hasSourceBindingDraftChanges(transaction)) {
        sourceBindingAcknowledgedVersions.value.set(row.id, row.row_version);
        return false;
    }

    transaction.sourceAccountId = authoritativeTransaction.sourceAccountId;
    transaction.originalSourceAccountName = authoritativeTransaction.originalSourceAccountName;
    transaction.isManuallyAnnotated = authoritativeTransaction.isManuallyAnnotated
        || !!row.matching?.annotation?.is_manually_annotated;
    transaction.matching = mergePreviewMatchingPayload(transaction.matching, row.matching) as typeof transaction.matching;
    syncPreviewRowVersionToImportTransaction(transaction, row);
    applyImportPreviewStateSnapshot(transaction, row);
    updateTransactionData(transaction);
    syncTransferDecisionBaseline(transaction);
    syncLearningDecisionBaseline(transaction);

    const baseline = serverPagedDraftBaselines.value.get(row.id)!;
    serverPagedDraftBaselines.value.set(row.id, {
        ...baseline,
        sourceAccountId: transaction.sourceAccountId,
        isManuallyAnnotated: transaction.isManuallyAnnotated
    });
    cacheServerPagedDraft(transaction);
    pendingSourceBindingInvalidity.set(row.id, hasBaselineAnnotationIssue(transaction));
    return true;
}

const rebaseImportPreviewActionPreflushConflict = createImportPreviewActionPreflushConflictRebaser({
    isServerPaged: () => serverPagedMode.value,
    getTransaction: getTrackedTransactionByPreviewId,
    setSelectionMetadata: metadata => { serverPagedSelectionMetadataOverride.value = metadata; },
    rebaseTransaction: (transaction, previewItem) => {
        syncTransactionFromPreviewDecision(transaction, previewItem);
        rebaseImportPreviewTextSyncConflict(transaction, previewItem);
    },
    reconcileDrafts: reconcileServerPagedDraftsAfterSelection
});

function buildPreviewActionScope(): ImportPreviewActionScope {
    const selectedPreviewIds = getTrackedTransactionsForSelection()
        .filter(transaction => transaction.selected)
        .map(transaction => getPreviewId(transaction))
        .filter((previewId): previewId is number => previewId !== null);
    const serverSelectionHash = String(previewMetadata.value.selection_hash || '').trim();
    const selectedTotal = Number(previewMetadata.value.counts?.selected_total);
    const selectedCountForScope = serverPagedMode.value
        ? (Number.isSafeInteger(selectedTotal) && selectedTotal >= 0 ? selectedTotal : 0)
        : selectedPreviewIds.length;
    return buildImportPreviewActionScope({
        selectedCount: selectedCountForScope,
        selectionHash: serverSelectionHash
            || hashImportPreviewSelectionIds(selectedPreviewIds),
        filters: buildServerPreviewQueryFilters()
    });
}

async function flushPreviewSelectionAndBuildActionScope(): Promise<ImportPreviewActionScope> {
    if (!serverPagedMode.value || !props.sessionId) {
        return buildPreviewActionScope();
    }
    const initialSessionId = props.sessionId;
    const initialFiltersKey = JSON.stringify(buildServerPreviewQueryFilters());
    const rows = getUniqueTrackedServerPagedTransactions().flatMap(transaction => {
        const id = getPreviewId(transaction);
        if (id === null) return [];
        const baseline = serverPagedSelectionBaselines.value.get(id);
        return [{ id, baselineSelected: baseline?.selected ?? !!transaction.selected, selected: !!transaction.selected }];
    });
    const patch = buildSelectionPatch(rows);
    if (patch.selectedIds.length || patch.deselectedIds.length) {
        selectionPreflushInFlight.value = true;
        try {
            emit('invalidatePageRequest');
            const response = await services.patchImportPreviewSelection({
                sessionId: initialSessionId,
                expectedSelectionHash: String(previewMetadata.value.selection_hash || '').trim() || undefined,
                selectedIds: patch.selectedIds,
                deselectedIds: patch.deselectedIds
            });
            if (props.sessionId !== initialSessionId) {
                throw new Error('Preview selection changed, please review before retrying');
            }
            serverPagedSelectionMetadataOverride.value = response.data.result.metadata
                ? response.data.result.metadata as ImportPreviewMetadata
                : null;
            serverPagedSelectionBaselines.value = new Map();
            recordServerPagedSelectionBaselines(getUniqueTrackedServerPagedTransactions());
        } catch (error) {
            if (props.sessionId !== initialSessionId) {
                throw new Error('Preview selection changed, please review before retrying');
            }
            const conflict = services.getImportPreviewSelectionConflict(error);
            if (conflict) {
                serverPagedSelectionMetadataOverride.value = conflict.metadata as ImportPreviewMetadata;
                for (const previewItem of conflict.previewItems) {
                    const target = getTrackedTransactionByPreviewId(Number(previewItem.id));
                    if (!target) {
                        continue;
                    }
                    target.selected = typeof previewItem.preview_selected === 'boolean'
                        ? previewItem.preview_selected
                        : !!previewItem.selected;
                }
                serverPagedSelectionBaselines.value = new Map();
                recordServerPagedSelectionBaselines(getUniqueTrackedServerPagedTransactions());
                throw new Error('Preview selection changed, please review before retrying');
            }
            throw error;
        } finally {
            selectionPreflushInFlight.value = false;
        }
    }
    if (JSON.stringify(buildServerPreviewQueryFilters()) !== initialFiltersKey) {
        throw new Error('Preview selection changed, please review before retrying');
    }
    return buildPreviewActionScope();
}

async function applyLLMPreviewRecommendations(): Promise<void> {
    if (selectionInteractionBusy.value) {
        return;
    }
    commitEditingTransactionDraft();

    if (!props.sessionId) {
        snackbar.value?.showMessage('No session ID available');
        return;
    }

    if (totalImportTransactionCount.value < 1) {
        snackbar.value?.showMessage('No preview rows available for LLM recommendation');
        return;
    }

    if (llmPreviewRecommending.value) {
        return;
    }

    const previewUpdates = buildSelectedPreviewUpdates();
    llmPreviewRecommending.value = true;
    try {
        const response = await services.llmPreviewRecommend({
            sessionId: props.sessionId,
            previewUpdates,
            actionScope: await flushPreviewSelectionAndBuildActionScope()
        });
        const suggestions = Array.isArray(response.data?.result?.suggestions)
            ? response.data.result.suggestions as Array<{
                preview_id?: number;
                preview?: ImportPreviewRecord | null;
                matching?: { llm?: ImportPreviewLLMMatchingPayload } | null;
                applied_fields?: string[];
            }>
            : [];

        for (const suggestion of suggestions) {
            const previewId = Number(suggestion.preview_id || 0);
            if (!previewId) {
                continue;
            }

            const target = getTrackedTransactionByPreviewId(previewId);
            if (!target) {
                continue;
            }

            syncTransactionFromLLMPreviewPayload(target, suggestion);
        }

        await refreshLLMSessionSignalMemory(true);

        snackbar.value?.showMessage(formatImportLlmSuccess('recommend', response.data?.result, suggestions.length, tt));
    } catch (error) {
        rebaseImportPreviewActionPreflushConflict(error, previewUpdates);
        const actionErrorText = formatImportLlmError(error, tt) || getActionErrorMessage(error, 'LLM preview recommendation failed');
        logger.error(`[LLM 黄色建议] 失败: ${actionErrorText}`, error);
        snackbar.value?.showMessage(actionErrorText);
    } finally {
        llmPreviewRecommending.value = false;
    }
}

async function analyzeSelectedPreviewWithLLM(): Promise<void> {
    if (selectionInteractionBusy.value) {
        return;
    }
    commitEditingTransactionDraft();

    if (!props.sessionId) {
        snackbar.value?.showMessage('No session ID available');
        return;
    }

    if (totalImportTransactionCount.value < 1) {
        snackbar.value?.showMessage('No preview rows available for LLM analysis');
        return;
    }

    if (llmSessionAnalyzing.value) {
        return;
    }

    const previewUpdates = buildSelectedPreviewUpdates();
    llmSessionAnalyzing.value = true;
    try {
        const response = await services.analyzeLLMTransactions({
            sessionId: props.sessionId,
            previewUpdates,
            actionScope: await flushPreviewSelectionAndBuildActionScope()
        });
        const created = Number(response.data?.result?.candidates_created || 0);
        snackbar.value?.showMessage(formatImportLlmSuccess('analyze', response.data?.result, created, tt));
    } catch (error) {
        rebaseImportPreviewActionPreflushConflict(error, previewUpdates);
        const details = getLLMAnalysisErrorDetails(error);
        logger.error(
            `[LLM 会话分析] 失败 code=${details.code || 'unknown'} `
            + `status=${details.status || 'unknown'}: ${getActionErrorMessage(error, '')}`
        );
        snackbar.value?.showMessage(
            formatImportLlmError(error, tt) || tt(getLLMAnalysisErrorMessageKey(details))
        );
    } finally {
        llmSessionAnalyzing.value = false;
    }
}

async function promoteSelectedToLongTermLearning(): Promise<void> {
    if (selectionInteractionBusy.value) {
        return;
    }
    commitEditingTransactionDraft();

    if (!props.sessionId) {
        snackbar.value?.showMessage('No session ID available');
        return;
    }

    if (totalImportTransactionCount.value < 1) {
        snackbar.value?.showMessage('No preview rows available for learning');
        return;
    }

    const previewUpdates = buildSelectedPreviewUpdates();
    otherPreviewActionsInFlight.value++;
    try {
        const suggestionsResponse = await services.getImportLearningSuggestions({
            sessionId: props.sessionId,
            previewUpdates,
            actionScope: await flushPreviewSelectionAndBuildActionScope()
        });
        const suggestions = suggestionsResponse.data?.result?.suggestions || [];

        if (!suggestions.length) {
            snackbar.value?.showMessage(tt('No learning suggestions available for the selected preview rows'));
            return;
        }

        let dialogResult;
        try {
            dialogResult = await importLearningSuggestionDialog.value?.open({ suggestions });
        } catch {
            return;
        }

        const previewIds = dialogResult?.previewIds || [];
        if (!previewIds.length) {
            return;
        }

        const promoteResponse = await services.promoteImportLearning({
            sessionId: props.sessionId,
            actionScope: { kind: 'explicit_selected', preview_ids: previewIds }
        });

        snackbar.value?.showMessage(
            tt('Long-term learning saved: {count} rules', {
                count: promoteResponse.data?.result?.rules_total || 0
            })
        );
    } catch (error) {
        rebaseImportPreviewActionPreflushConflict(error, previewUpdates);
        logger.error(`[长期学习提升] 失败: ${error}`);
        snackbar.value?.showMessage(`Promote failed: ${error}`);
    } finally {
        otherPreviewActionsInFlight.value--;
    }
}

// v6.34: 打开分类选择对话框
function openCategoryManagement(): void {
    if (isReclassifying.value) {
        return;
    }
    manageCategoryId.value = '';
    manageCategoryType.value = CategoryType.Expense;
    showCategorySelectDialog.value = true;
}

// v6.34: 打开账户选择对话框
function openAccountManagement(): void {
    if (isReclassifying.value) {
        return;
    }
    manageAccountId.value = '';
    showAccountSelectDialog.value = true;
}

function applyCreatedCategoryToTransaction(importTransaction: ImportTransaction, category: TransactionCategory | undefined): void {
    if (!category) {
        return;
    }

    if (!assignCategoryIdIfKnown(importTransaction, category.id)) {
        return;
    }
    importTransaction.actualCategoryName = category.name;
    importTransaction.originalCategoryName = category.name;
    importTransaction.isManuallyAnnotated = true;
    updateTransactionData(importTransaction);
    syncActionableSuggestionDraftState(importTransaction);
}

function applyCreatedAccountToTransaction(
    importTransaction: ImportTransaction,
    target: 'source' | 'destination',
    account: Account | undefined
): void {
    if (!account) {
        return;
    }

    if (target === 'source') {
        if (!assignSourceAccountIdIfKnown(importTransaction, account.id)) {
            return;
        }
        importTransaction.actualSourceAccountName = account.name;
        importTransaction.originalSourceAccountName = account.name;
    } else {
        if (!assignDestinationAccountIdIfKnown(importTransaction, account.id)) {
            return;
        }
        importTransaction.actualDestinationAccountName = account.name;
        importTransaction.originalDestinationAccountName = account.name;
    }

    importTransaction.isManuallyAnnotated = true;
    updateTransactionData(importTransaction);
    syncActionableSuggestionDraftState(importTransaction);
}

async function quickCreatePrimaryCategory(importTransaction: ImportTransaction): Promise<void> {
    const categoryType = transactionTypeToCategoryType(importTransaction.type);
    if (categoryType === null) {
        return;
    }

    try {
        const result = await categoryEditDialog.value?.open({
            parentId: '0',
            type: categoryType
        });

        applyCreatedCategoryToTransaction(importTransaction, result?.category);
    } catch (error: unknown) {
        if (error && typeof error === 'object' && 'processed' in error && !(error as { processed: boolean }).processed) {
            logger.error(`[快捷新建分类] 失败: ${error}`);
        }
    }
}

async function quickCreateSecondaryCategory(importTransaction: ImportTransaction, selectedPrimaryItem: unknown): Promise<void> {
    const parentCategory = selectedPrimaryItem as TransactionCategory | undefined;
    if (!parentCategory?.id) {
        return;
    }

    const categoryType = transactionTypeToCategoryType(importTransaction.type);
    if (categoryType === null) {
        return;
    }

    try {
        const result = await categoryEditDialog.value?.open({
            parentId: parentCategory.id,
            type: categoryType,
            color: parentCategory.color,
            icon: parentCategory.icon
        });

        applyCreatedCategoryToTransaction(importTransaction, result?.category);
    } catch (error: unknown) {
        if (error && typeof error === 'object' && 'processed' in error && !(error as { processed: boolean }).processed) {
            logger.error(`[快捷新建子分类] 失败: ${error}`);
        }
    }
}

async function quickCreateAccount(
    importTransaction: ImportTransaction,
    target: 'source' | 'destination',
    selectedPrimaryItem: unknown
): Promise<void> {
    const accountGroup = selectedPrimaryItem as Record<string, unknown> | undefined;
    const categoryValue = Number(accountGroup?.['category'] ?? NaN);
    const category = Number.isFinite(categoryValue) ? categoryValue : undefined;

    try {
        const result = await accountEditDialog.value?.open(
            category !== undefined ? { category } : undefined
        );

        applyCreatedAccountToTransaction(importTransaction, target, result?.account);
    } catch (error: unknown) {
        if (error && typeof error === 'object' && 'processed' in error && !(error as { processed: boolean }).processed) {
            logger.error(`[快捷新建账户] 失败: ${error}`);
        }
    }
}

// v6.34: 获取当前选中类型的分类列表
function getManageCategoryItems(): TransactionCategory[] {
    return allCategories.value[manageCategoryType.value] || [];
}

// v6.34: 获取所有显示账户（用于选择器）
const allDisplayAccounts = computed<Account[]>(() => {
    const allAccounts: Account[] = [];
    const categorizedAccounts = getCategorizedAccountsWithDisplayBalance(
        accountsStore.allAccounts,
        false  // 不显示余额
    );

    for (const category of categorizedAccounts) {
        for (const account of category.accounts) {
            allAccounts.push(account);
        }
    }

    return allAccounts;
});

const allManageCategorizedAccounts = computed<CategorizedAccountWithDisplayBalance[]>(() => getCategorizedAccountsWithDisplayBalance(
    accountsStore.allAccounts,
    false
));

function getSelectedManagePrimaryCategory(): TransactionCategory | undefined {
    if (!manageCategoryId.value) {
        return undefined;
    }

    const selectedCategory = allCategoriesMap.value[manageCategoryId.value];
    if (!selectedCategory) {
        return undefined;
    }

    if (!selectedCategory.parentId || selectedCategory.parentId === '0') {
        return selectedCategory;
    }

    return allCategoriesMap.value[selectedCategory.parentId];
}

function openManagedPrimaryCategoryCreateDialog(): void {
    categoryEditDialog.value?.open({
        parentId: '0',
        type: manageCategoryType.value
    }).then(result => {
        if (result?.category?.id) {
            manageCategoryId.value = result.category.id;
        }
        transactionCategoriesStore.loadAllCategories({ force: true });
    }).catch((error: unknown) => {
        if (error && typeof error === 'object' && 'processed' in error && !(error as { processed: boolean }).processed) {
            logger.error(`[分类新增] 失败: ${error}`);
        }
    });
}

function openManagedSecondaryCategoryCreateDialog(): void {
    const primaryCategory = getSelectedManagePrimaryCategory();
    if (!primaryCategory) {
        return;
    }

    categoryEditDialog.value?.open({
        parentId: primaryCategory.id,
        type: manageCategoryType.value,
        color: primaryCategory.color,
        icon: primaryCategory.icon
    }).then(result => {
        if (result?.category?.id) {
            manageCategoryId.value = result.category.id;
        }
        transactionCategoriesStore.loadAllCategories({ force: true });
    }).catch((error: unknown) => {
        if (error && typeof error === 'object' && 'processed' in error && !(error as { processed: boolean }).processed) {
            logger.error(`[子分类新增] 失败: ${error}`);
        }
    });
}

function openManagedAccountCreateDialog(): void {
    accountEditDialog.value?.open({
        category: allDisplayAccounts.value.find(account => account.id === manageAccountId.value)?.category
            ?? AccountCategory.Default.type
    }).then(result => {
        if (result?.account?.id) {
            manageAccountId.value = result.account.id;
        }
        accountsStore.loadAllAccounts({ force: true });
    }).catch((error: unknown) => {
        if (error && typeof error === 'object' && 'processed' in error && !(error as { processed: boolean }).processed) {
            logger.error(`[账户新增] 失败: ${error}`);
        }
    });
}

// v6.34: 打开选中分类的编辑对话框
function openSelectedCategoryEditDialog(): void {
    if (!manageCategoryId.value) return;

    showCategorySelectDialog.value = false;

    // 查找选中的分类
    const category = allCategoriesMap.value[manageCategoryId.value];
    if (category) {
        categoryEditDialog.value?.open({
            id: manageCategoryId.value,
            type: manageCategoryType.value,
            currentCategory: category
        }).then(() => {
            // 编辑完成后刷新分类数据
            transactionCategoriesStore.loadAllCategories({ force: true });
        }).catch((error: unknown) => {
            if (error && typeof error === 'object' && 'processed' in error && !(error as { processed: boolean }).processed) {
                logger.error(`[分类编辑] 失败: ${error}`);
            }
        });
    }
}

// v6.34: 打开选中账户的编辑对话框
function openSelectedAccountEditDialog(): void {
    if (!manageAccountId.value) return;

    showAccountSelectDialog.value = false;

    // 查找选中的账户
    const account = allDisplayAccounts.value.find(acc => acc.id === manageAccountId.value);
    if (account) {
        accountEditDialog.value?.open({
            id: manageAccountId.value,
            currentAccount: account
        }).then(() => {
            // 编辑完成后刷新账户数据
            accountsStore.loadAllAccounts({ force: true });
        }).catch((error: unknown) => {
            if (error && typeof error === 'object' && 'processed' in error && !(error as { processed: boolean }).processed) {
                logger.error(`[账户编辑] 失败: ${error}`);
            }
        });
    }
}

// 应用批量分类修改
function applyBatchCategory(): void {
    if (!importTransactions.value.length || !batchCategoryId.value) return;

    let updatedCount = 0;

    for (const importTransaction of importTransactions.value) {
        if (!importTransaction.selected) continue;

        // 更新交易类型和分类ID
        const previousType = importTransaction.type;
        importTransaction.type = batchCategoryType.value;
        if (!assignCategoryIdIfKnown(importTransaction, batchCategoryId.value)) {
            importTransaction.type = previousType;
            continue;
        }

        // 更新分类名称显示
        const category = allCategoriesMap.value[batchCategoryId.value];
        if (category) {
            importTransaction.actualCategoryName = category.name;
            importTransaction.originalCategoryName = category.name;
        }

        importTransaction.isManuallyAnnotated = true;
        updateTransactionData(importTransaction);
        syncActionableSuggestionDraftState(importTransaction);
        updatedCount++;
    }

    showBatchCategoryDialog.value = false;
    batchCategoryId.value = '';

    if (updatedCount > 0) {
        snackbar.value?.showMessage('format.misc.youHaveUpdatedTransactions', {
            count: getDisplayCount(updatedCount)
        });
    }
}

// 应用批量账户修改
function applyBatchAccount(): void {
    if (!importTransactions.value.length || !batchAccountId.value) return;

    let updatedCount = 0;

    for (const importTransaction of importTransactions.value) {
        if (!importTransaction.selected) continue;

        // 更新账户ID
        if (!assignSourceAccountIdIfKnown(importTransaction, batchAccountId.value)) {
            continue;
        }

        // 更新账户名称显示
        const account = allAccountsMap.value[batchAccountId.value];
        if (account) {
            importTransaction.actualSourceAccountName = account.name;
            importTransaction.originalSourceAccountName = account.name;
        }

        importTransaction.isManuallyAnnotated = true;
        updateTransactionData(importTransaction);
        updatedCount++;
    }

    showBatchAccountDialog.value = false;
    batchAccountId.value = '';

    if (updatedCount > 0) {
        snackbar.value?.showMessage('format.misc.youHaveUpdatedTransactions', {
            count: getDisplayCount(updatedCount)
        });
    }
}

const isEditing = computed<boolean>(() => !!editingTransaction.value);
const canImport = computed<boolean>(() => !selectionInteractionBusy.value && selectedImportTransactionCount.value > 0 && selectedInvalidTransactionCount.value < 1);

const previewMetadata = computed<ImportPreviewMetadata>(() => serverPagedSelectionMetadataOverride.value || props.previewMetadata || {});

function metadataFacetLabels(entries: ImportPreviewFacetEntry[] | undefined): string[] {
    if (!Array.isArray(entries) || entries.length < 1) {
        return [];
    }

    const labels: Record<string, boolean> = {};
    for (const entry of entries) {
        const label = String(entry.label || entry.value || '').trim();
        if (label) {
            labels[label] = true;
        }
    }
    return objectFieldToArrayItem(labels);
}

function metadataAccountFacetLabels(entries: ImportPreviewFacetEntry[] | undefined): string[] {
    if (!Array.isArray(entries) || entries.length < 1) {
        return [];
    }

    const labels: Record<string, boolean> = {};
    for (const entry of entries) {
        const account = allAccountsMap.value[String(entry.value || '')];
        const label = String(account?.name || entry.label || entry.value || '').trim();
        if (label) {
            labels[label] = true;
        }
    }
    return objectFieldToArrayItem(labels);
}

function buildFacetValueByLabel(
    entries: ImportPreviewFacetEntry[] | undefined,
    labelOf: (entry: ImportPreviewFacetEntry) => string = entry => String(entry.label || entry.value || '').trim()
): Record<string, string> {
    const values: Record<string, string> = {};
    const ambiguousLabels: Record<string, boolean> = {};
    if (!Array.isArray(entries)) {
        return values;
    }
    for (const entry of entries) {
        const value = String(entry.value || '').trim();
        const label = labelOf(entry);
        if (!value || !label || ambiguousLabels[label]) {
            continue;
        }
        if (values[label] && values[label] !== value) {
            delete values[label];
            ambiguousLabels[label] = true;
            continue;
        }
        values[label] = value;
    }
    return values;
}

function buildAccountFacetValueByLabel(entries: ImportPreviewFacetEntry[] | undefined): Record<string, string> {
    return buildFacetValueByLabel(entries, entry => {
        const account = allAccountsMap.value[String(entry.value || '')];
        return String(account?.name || entry.label || entry.value || '').trim();
    });
}

function buildServerPreviewQueryFilters(): ImportPreviewServerQueryFilters {
    return buildImportPreviewServerQueryFilters(filters.value, {
        categoryValueByLabel: buildFacetValueByLabel(previewMetadata.value.facets?.categories),
        accountValueByLabel: buildAccountFacetValueByLabel(previewMetadata.value.facets?.accounts)
    });
}

function cloneImportTransaction(transaction: ImportTransaction): ImportTransaction {
    return cloneImportTransactionValue(transaction);
}

function recordServerPagedDraftBaselines(transactions: ImportTransaction[]): void {
    if (!serverPagedMode.value) {
        return;
    }

    const nextBaselines = new Map(serverPagedDraftBaselines.value);
    for (const transaction of transactions) {
        const previewId = getPreviewId(transaction);
        if (previewId !== null && !nextBaselines.has(previewId)) {
            nextBaselines.set(previewId, captureImportPreviewEditableDraftState(transaction));
        }
    }
    serverPagedDraftBaselines.value = nextBaselines;
}

function cacheCurrentPageDrafts(): void {
    if (!serverPagedMode.value) {
        return;
    }

    const nextDrafts = new Map(serverPagedDrafts.value);
    for (const transaction of importTransactions.value) {
        const previewId = getPreviewId(transaction);
        if (previewId === null) {
            continue;
        }
        nextDrafts.set(previewId, cloneImportTransaction(transaction));
    }
    serverPagedDrafts.value = nextDrafts;
}

function cacheServerPagedDraft(transaction: ImportTransaction): void {
    serverPagedDrafts.value = cacheServerPagedDraftState(
        serverPagedMode.value, serverPagedDrafts.value, transaction, getPreviewId
    );
}

function rehydrateCurrentPageDrafts(): Set<number> {
    const rehydratedPreviewIds = new Set<number>();
    if (!serverPagedMode.value) {
        return rehydratedPreviewIds;
    }

    const nextDrafts = new Map(serverPagedDrafts.value);
    const nextBaselines = new Map(serverPagedDraftBaselines.value);
    for (const transaction of importTransactions.value) {
        const previewId = getPreviewId(transaction);
        if (previewId === null) {
            continue;
        }
        const draft = serverPagedDrafts.value.get(previewId);
        const baselineState = serverPagedDraftBaselines.value.get(previewId);
        if (!draft || !baselineState) {
            continue;
        }

        const authoritativeMatching = cloneImportTransaction(transaction).matching;
        serverAuthoritativeLLMPreviewIds.add(previewId);
        if (!authoritativeMatching?.llm) {
            localLLMSignalTombstonePreviewIds.add(previewId);
        }
        const authoritativeTransferBaseline = buildTransferDecisionBaseline(transaction);
        const authoritativeLearningBaseline = buildLearningDecisionBaseline(transaction);
        const incomingServerState = captureImportPreviewEditableDraftState(transaction);
        const draftState = captureImportPreviewEditableDraftState(draft);
        transaction.matching = authoritativeMatching;
        applyImportPreviewEditableDraftOverlay(
            transaction,
            draftState,
            baselineState,
            updateTransactionData
        );

        const transactionPreviewState = getPreviewState(transaction);
        transactionPreviewState._previewDecisionBaseline = authoritativeTransferBaseline;
        transactionPreviewState._learningDecisionBaseline = authoritativeLearningBaseline;
        transactionPreviewState._shouldClearTransferDecision = hasTransferDecisionRelevantDraftChanges(transaction)
            && authoritativeTransferBaseline.reviewStatus === 'pending';
        transactionPreviewState._shouldClearLearningDecision = transaction.hasPendingLearningRecommendation()
            && (hasLearningDecisionTextDraftChanges(transaction) || shouldBlockLearningDecisionOnSync(transaction));
        transactionPreviewState._shouldClearLlmDecision = getLLMSignalStatus(transaction) === 'pending'
            && (hasLearningDecisionTextDraftChanges(transaction) || shouldBlockLearningDecisionOnSync(transaction));

        nextBaselines.set(
            previewId,
            mergeImportPreviewEditableDraftBaseline(incomingServerState, draftState, baselineState)
        );
        nextDrafts.set(previewId, cloneImportTransaction(transaction));
        rehydratedPreviewIds.add(previewId);
    }
    serverPagedDraftBaselines.value = nextBaselines;
    serverPagedDrafts.value = nextDrafts;
    return rehydratedPreviewIds;
}

function rebindEditingTransactionToCurrentPage(transactions: ImportTransaction[]): void {
    const binding = resolveServerPagedEditingTransaction(
        editingTransaction.value, transactions, getPreviewId
    );
    if (!binding) {
        return;
    }
    editingTransaction.value = binding.transaction;
    editingTags.value = binding.tags;
}

function getTrackedTransactionsForSelection(): ImportTransaction[] {
    if (!serverPagedMode.value) {
        return importTransactions.value;
    }

    return collectTrackedImportTransactionsForSelection(
        serverPagedDrafts.value.entries(),
        importTransactions.value,
        getPreviewId
    );
}

function getUniqueTrackedServerPagedTransactions(): ImportTransaction[] {
    const trackedTransactions = new Map<number, ImportTransaction>();
    for (const [previewId, transaction] of serverPagedDrafts.value.entries()) {
        trackedTransactions.set(previewId, cloneImportTransaction(transaction));
    }
    for (const transaction of importTransactions.value) {
        const previewId = getPreviewId(transaction);
        if (previewId !== null) {
            trackedTransactions.set(previewId, transaction);
        }
    }
    return Array.from(trackedTransactions.values());
}

function recordServerPagedSelectionBaselines(transactions: ImportTransaction[]): void {
    if (!serverPagedMode.value) {
        return;
    }

    const nextBaselines = new Map(serverPagedSelectionBaselines.value);
    for (const transaction of transactions) {
        const previewId = getPreviewId(transaction);
        if (previewId === null || nextBaselines.has(previewId)) {
            continue;
        }
        nextBaselines.set(previewId, {
            selected: !!transaction.selected,
            invalid: hasBaselineAnnotationIssue(transaction)
        });
    }
    serverPagedSelectionBaselines.value = nextBaselines;
}

function getServerPagedSelectionDelta(): { selected: number; selectedInvalid: number } {
    let selected = 0;
    let selectedInvalid = 0;
    for (const transaction of getUniqueTrackedServerPagedTransactions()) {
        const previewId = getPreviewId(transaction);
        if (previewId === null) {
            continue;
        }
        const baseline = serverPagedSelectionBaselines.value.get(previewId) || {
            selected: !!transaction.selected,
            invalid: hasBaselineAnnotationIssue(transaction)
        };
        const currentSelected = !!transaction.selected;
        const currentInvalid = hasCurrentAnnotationIssue(transaction);
        selected += Number(currentSelected) - Number(baseline.selected);
        selectedInvalid += Number(currentSelected && currentInvalid)
            - Number(baseline.selected && baseline.invalid);
    }
    return { selected, selectedInvalid };
}

function getServerPagedAnnotationDelta(): number {
    let annotationDelta = 0;
    for (const transaction of getUniqueTrackedServerPagedTransactions()) {
        const previewId = getPreviewId(transaction);
        if (previewId === null) {
            continue;
        }
        const baseline = serverPagedSelectionBaselines.value.get(previewId) || {
            selected: !!transaction.selected,
            invalid: hasBaselineAnnotationIssue(transaction)
        };
        annotationDelta += Number(hasCurrentAnnotationIssue(transaction)) - Number(baseline.invalid);
    }
    return annotationDelta;
}

function getCurrentServerPagedSortRequest(): {
    sortBy: string | null;
    sortDirection: PreviewTableSortDirection | null;
} {
    return {
        sortBy: currentSortKey.value || null,
        sortDirection: currentSortKey.value ? currentSortDirection.value : null
    };
}

function getCurrentServerPagedRequestOptions(): PreviewPageRequestOptions {
    return {
        ...getCurrentServerPagedSortRequest(),
        filters: buildServerPreviewQueryFilters()
    };
}

const lastServerPagedRequestKey = ref('');

function emitServerPagedRequest(
    page: number,
    pageSize: number,
    options: {
        cacheDrafts?: boolean;
        force?: boolean;
        replaceActive?: boolean;
        sortKey?: string | null;
        sortDirection?: PreviewTableSortDirection | null;
    } = {}
): void {
    if (isReclassifying.value && !options.force) {
        return;
    }

    const normalizedPage = normalizePreviewPage(page);
    const normalizedPageSize = normalizePreviewPageSize(pageSize, { serverPaged: serverPagedMode.value });
    const normalizedSortKey = normalizeServerPagedSortKey(options.sortKey ?? currentSortKey.value);
    const normalizedSortDirection = normalizePreviewTableSortDirection(
        options.sortDirection ?? currentSortDirection.value
    );
    const requestOptions: PreviewPageRequestOptions = {
        sortBy: normalizedSortKey || null,
        sortDirection: normalizedSortKey ? normalizedSortDirection : null,
        filters: buildServerPreviewQueryFilters(),
        replaceActive: options.replaceActive
    };
    const requestKey = buildCanonicalPreviewPageRequestKey(
        normalizedPage,
        normalizedPageSize,
        requestOptions.sortBy,
        requestOptions.sortDirection,
        requestOptions.filters
    );

    if (!options.force && requestKey === lastServerPagedRequestKey.value) {
        return;
    }

    if (options.cacheDrafts !== false) {
        cacheCurrentPageDrafts();
    }

    currentPage.value = normalizedPage;
    countPerPage.value = normalizedPageSize;
    currentSortKey.value = normalizedSortKey;
    currentSortDirection.value = normalizedSortDirection;
    lastServerPagedRequestKey.value = requestKey;
    emit('requestPage', normalizedPage, normalizedPageSize, requestOptions);
}

function updatePreviewTablePage(page: number): void {
    if (isReclassifying.value) {
        return;
    }
    const normalizedPage = normalizePreviewPage(page);

    if (serverPagedMode.value) {
        emitServerPagedRequest(normalizedPage, countPerPage.value);
        return;
    }

    currentPage.value = normalizedPage;
}

function updatePreviewTablePageSize(pageSize: number): void {
    if (isReclassifying.value) {
        return;
    }
    const normalizedPageSize = normalizePreviewPageSize(pageSize, { serverPaged: serverPagedMode.value });

    if (serverPagedMode.value) {
        emitServerPagedRequest(1, normalizedPageSize);
        return;
    }

    countPerPage.value = normalizedPageSize;
    currentPage.value = 1;
}

function updatePreviewTableSort(sortBy: PreviewTableSortInputItem[] = []): void {
    if (isReclassifying.value) {
        return;
    }

    tableSortBy.value = normalizePreviewTableSortItems(sortBy, { serverPaged: serverPagedMode.value });

    if (!serverPagedMode.value) {
        return;
    }

    const primarySort = tableSortBy.value[0];
    const nextSortKey = normalizeServerPagedSortKey(primarySort?.key ?? '');
    const nextSortDirection = normalizePreviewTableSortDirection(primarySort?.order);

    emitServerPagedRequest(1, countPerPage.value > 0 ? countPerPage.value : 10, {
        sortKey: nextSortKey,
        sortDirection: nextSortDirection
    });
}

watch(
    () => props.importTransactions,
    transactions => {
        const nextObservedTransactions = new Map<number, ImportTransaction>();
        for (const transaction of transactions || []) {
            const previewId = getPreviewId(transaction);
            if (previewId === null) {
                continue;
            }
            const previousTransaction = observedLLMTransactionByPreviewId.get(previewId);
            if (previousTransaction && previousTransaction !== transaction) {
                llmMemoryAppliedPreviewIds.delete(previewId);
                serverAuthoritativeLLMPreviewIds.add(previewId);
                if (!getLLMMatchingPayload(transaction).review_status
                    && !getLLMMatchingPayload(transaction).status
                    && !getLLMMatchingPayload(transaction).lifecycle_status
                    && !getLLMMatchingPayload(transaction).signal_state
                    && !(transaction.matching as unknown as Record<string, unknown> | undefined)?.['llm']) {
                    localLLMSignalTombstonePreviewIds.add(previewId);
                }
            }
            nextObservedTransactions.set(previewId, transaction);
        }
        observedLLMTransactionByPreviewId.clear();
        nextObservedTransactions.forEach((transaction, previewId) => {
            observedLLMTransactionByPreviewId.set(previewId, transaction);
        });
        recordCurrentV2ServerLLMAuthority(transactions || [], props.previewMetadata);
        if (serverPagedMode.value && props.previewMetadata) {
            // The fresh main-page totals already include acknowledged bindings. Keep checkbox
            // baselines, but don't count their locally synchronized validity change again.
            for (const [id, acknowledgedVersion] of sourceBindingAcknowledgedVersions.value) {
                const current = nextObservedTransactions.get(id);
                if (current && (getPreviewState(current)._rowVersion ?? 0) >= acknowledgedVersion) {
                    pendingSourceBindingInvalidity.set(id, hasBaselineAnnotationIssue(current));
                    sourceBindingAcknowledgedVersions.value.delete(id);
                }
            }
            for (const [id, acknowledgedInvalid] of pendingSourceBindingInvalidity) {
                const baseline = serverPagedSelectionBaselines.value.get(id);
                const current = nextObservedTransactions.get(id);
                if (baseline) {
                    serverPagedSelectionBaselines.value.set(id, {
                        ...baseline,
                        invalid: current ? hasBaselineAnnotationIssue(current) : acknowledgedInvalid
                    });
                }
            }
            pendingSourceBindingInvalidity.clear();
        }
        recordServerPagedSelectionBaselines(transactions || []);
        recordServerPagedDraftBaselines(transactions || []);
        const rehydratedPreviewIds = rehydrateCurrentPageDrafts();
        rebindEditingTransactionToCurrentPage(transactions || []);
        (transactions || []).forEach(transaction => {
            const previewId = getPreviewId(transaction);
            if (previewId !== null && rehydratedPreviewIds.has(previewId)) {
                return;
            }
            syncTransferDecisionBaseline(transaction);
            syncLearningDecisionBaseline(transaction);
        });
        applyLLMSignalMemoryToTransactions(transactions || []);
    },
    { immediate: true }
);

watch(
    () => props.previewMetadata,
    metadata => {
        serverPagedSelectionMetadataOverride.value = null;
        recordCurrentV2ServerLLMAuthority(importTransactions.value, metadata);
    }
);

watch(
    () => props.sessionId,
    sessionId => {
        sourceBindingAcknowledgedVersions.value.clear();
        pendingSourceBindingInvalidity.clear();
        llmSessionSignalMemory.value = new Map();
        localLLMSignalTombstonePreviewIds.clear();
        serverAuthoritativeLLMPreviewIds.clear();
        llmMemoryAppliedPreviewIds.clear();
        observedLLMTransactionByPreviewId.clear();
        if (!sessionId) {
            return;
        }

        recordCurrentV2ServerLLMAuthority(importTransactions.value, props.previewMetadata);
        void refreshLLMSessionSignalMemory(true);
    },
    { immediate: true }
);

watch(
    () => [serverPagedMode.value, props.sessionId] as const,
    ([isServerPaged]) => {
        lastServerPagedRequestKey.value = '';
        if (!isServerPaged) {
            serverPagedDrafts.value = new Map();
            serverPagedDraftBaselines.value = new Map();
            serverPagedSelectionBaselines.value = new Map();
            currentSortKey.value = '';
            currentSortDirection.value = 'asc';
            return;
        }

        tableSortBy.value = normalizePreviewTableSortItems(tableSortBy.value, { serverPaged: serverPagedMode.value });
        const activeSort = tableSortBy.value[0];
        currentSortKey.value = normalizeServerPagedSortKey(activeSort?.key ?? '');
        currentSortDirection.value = normalizePreviewTableSortDirection(activeSort?.order);
        emitServerPagedRequest(1, countPerPage.value > 0 ? countPerPage.value : 10, {
            cacheDrafts: false,
            force: true
        });
    },
    { immediate: true }
);

watch(
    () => JSON.stringify(filters.value),
    () => {
        if (!serverPagedMode.value || isReclassifying.value) {
            return;
        }

        emitServerPagedRequest(1, countPerPage.value > 0 ? countPerPage.value : 10, {
            cacheDrafts: false,
        });
    }
);

const importTransactionsTableHeight = computed<number | undefined>(() => {
    if (countPerPage.value <= 10 || tableTransactions.value.length <= 10) {
        return undefined;
    } else {
        return 400;
    }
});

function isImportTransactionColumnSortable(columnKey: string): boolean {
    return !isReclassifying.value && (!serverPagedMode.value || isImportPreviewServerPagedSortableColumn(columnKey));
}

const importTransactionHeaders = computed<object[]>(() => {
    return [
        { value: 'valid', sortable: isImportTransactionColumnSortable('valid'), nowrap: true, width: 35 },
        { value: 'time', title: tt('Transaction Time'), sortable: isImportTransactionColumnSortable('time'), nowrap: true, maxWidth: 280 },
        { value: 'parserId', title: tt('Signals'), sortable: isImportTransactionColumnSortable('parserId'), nowrap: true, maxWidth: 260 },
        { value: 'type', title: tt('Type'), sortable: isImportTransactionColumnSortable('type'), nowrap: true, maxWidth: 140 },
        { value: 'actualCategoryName', title: tt('Category'), sortable: isImportTransactionColumnSortable('actualCategoryName'), nowrap: true },
        { value: 'sourceAmountCents', title: tt('Amount'), sortable: isImportTransactionColumnSortable('sourceAmountCents'), nowrap: true },
        { value: 'actualSourceAccountName', title: tt('Account'), sortable: isImportTransactionColumnSortable('actualSourceAccountName'), nowrap: true },
        { value: 'geoLocation', title: tt('Geographic Location'), sortable: isImportTransactionColumnSortable('geoLocation'), nowrap: true },
        { value: 'tagIds', title: tt('Tags'), sortable: isImportTransactionColumnSortable('tagIds'), nowrap: true },
        // v6.33: 交易对方和支付方式列移到标签列之后
        { value: 'counterparty', title: tt('Counterparty'), sortable: isImportTransactionColumnSortable('counterparty'), nowrap: true },
        { value: 'paymentMethod', title: tt('Payment Method'), sortable: isImportTransactionColumnSortable('paymentMethod'), nowrap: true },
        { value: 'comment', title: tt('Description'), sortable: isImportTransactionColumnSortable('comment'), nowrap: true },
    ];
});

const importTransactionsTablePageOptions = computed<NameNumeralValue[]>(() => getTablePageOptions(totalImportTransactionCount.value));

const totalPageCount = computed<number>(() => {
    if (totalImportTransactionCount.value < 1) {
        return 1;
    }

    if (serverPagedMode.value) {
        return Math.max(Math.ceil(totalImportTransactionCount.value / countPerPage.value), 1);
    }

    return Math.ceil(filteredImportTransactions.value.length / countPerPage.value);
});

const filteredImportTransactions = computed<ImportTransaction[]>(() => serverPagedMode.value
    ? importTransactions.value
    : importTransactions.value.filter(importTransaction => isTransactionDisplayed(importTransaction)));

const currentPageTransactions = computed<ImportTransaction[]>(() => getImportCheckVisibleTransactions(
    filteredImportTransactions.value,
    () => true,
    {
        serverPaged: serverPagedMode.value,
        currentPage: currentPage.value,
        countPerPage: countPerPage.value
    }
));

const tableTransactions = computed<ImportTransaction[]>(() => serverPagedMode.value
    ? currentPageTransactions.value
    : filteredImportTransactions.value);

const selectedImportTransactionCount = computed<number>(() => {
    if (!serverPagedMode.value) {
        return importTransactionSelectionSummary.value.selectedCount;
    }
    const delta = getServerPagedSelectionDelta();
    return resolveServerPagedSelectionCount({
        total: previewMetadata.value.counts?.total ?? totalImportTransactionCount.value,
        selected: previewMetadata.value.counts?.selected,
        delta: delta.selected
    });
});
const selectedExpenseTransactionCount = computed<number>(() => importTransactionSelectionSummary.value.selectedExpenseCount);
const selectedIncomeTransactionCount = computed<number>(() => importTransactionSelectionSummary.value.selectedIncomeCount);
const selectedTransferTransactionCount = computed<number>(() => importTransactionSelectionSummary.value.selectedTransferCount);
const selectedRecurringMatchCount = computed<number>(() => importTransactionSelectionSummary.value.selectedRecurringMatchCount);
const selectedInvalidTransactionCount = computed<number>(() => {
    if (!serverPagedMode.value) {
        return importTransactionSelectionSummary.value.selectedInvalidCount;
    }
    const delta = getServerPagedSelectionDelta();
    return resolveServerPagedSelectionCount({
        total: selectedImportTransactionCount.value,
        selected: previewMetadata.value.counts?.selected_invalid,
        delta: delta.selectedInvalid
    });
});
const annotationTransactionCount = computed<number>(() => {
    if (serverPagedMode.value) {
        return resolveServerPagedSelectionCount({
            total: previewMetadata.value.counts?.total ?? totalImportTransactionCount.value,
            selected: previewMetadata.value.counts?.annotations?.['needs-review'],
            delta: getServerPagedAnnotationDelta()
        });
    }

    return importTransactionSelectionSummary.value.annotationCount;
});
const selectedAnnotationTransactionCount = computed<number>(() => importTransactionSelectionSummary.value.selectedAnnotationCount);
const selectedAnnotationTransactions = computed<ImportTransaction[]>(() => importTransactionSelectionSummary.value.selectedAnnotationTransactions);
const annotationReasonSummaries = computed<AnnotationReasonSummary[]>(() => importTransactionSelectionSummary.value.annotationReasonSummaries);
const selectedVisibleHistoryRewriteOperationCount = computed<number>(() => (
    serverPagedMode.value ? currentPageTransactions.value : getTrackedTransactionsForSelection()
).filter(transaction => transaction.selected && !!getImportPreviewHistoryRewriteOperation(transaction)).length);

const anyButNotAllTransactionSelected = computed<boolean>(() => currentPageTransactions.value.length > 0
    && currentPageTransactions.value.some(transaction => transaction.selected)
    && currentPageTransactions.value.some(transaction => !transaction.selected));
const allTransactionSelected = computed<boolean>(() => currentPageTransactions.value.length > 0
    && currentPageTransactions.value.every(transaction => transaction.selected));

const allUsedCategoryNames = computed<string[]>(() => {
    if (serverPagedMode.value) {
        return metadataFacetLabels(previewMetadata.value.facets?.categories);
    }

    const sourceItems = importTransactions.value;

    if (sourceItems.length < 1) {
        return [];
    }

    const categoryNames: Record<string, boolean> = {};

    for (const transaction of sourceItems) {
        if (transaction.actualCategoryName && transaction.actualCategoryName !== '') {
            categoryNames[transaction.actualCategoryName] = true;
        }
    }

    return objectFieldToArrayItem(categoryNames);
});

const allUsedAccountNames = computed<string[]>(() => {
    if (serverPagedMode.value) {
        return metadataAccountFacetLabels(previewMetadata.value.facets?.accounts);
    }

    const sourceItems = importTransactions.value;

    if (sourceItems.length < 1) {
        return [];
    }

    const accountNames: Record<string, boolean> = {};

    for (const transaction of sourceItems) {
        if (transaction.actualSourceAccountName && transaction.actualSourceAccountName !== '') {
            accountNames[transaction.actualSourceAccountName] = true;
        }

        if (transaction.actualDestinationAccountName && transaction.actualDestinationAccountName !== '') {
            accountNames[transaction.actualDestinationAccountName] = true;
        }
    }

    return objectFieldToArrayItem(accountNames);
});

const allUsedCategoryFilterGroups = computed(() => groupImportPreviewCategoryFilterLabels(
    allUsedCategoryNames.value,
    allCategories.value,
    tt('Other')
));
const allUsedAccountFilterGroups = computed(() => groupImportPreviewAccountFilterLabels(
    allUsedAccountNames.value,
    accountsStore.allAccounts,
    AccountCategory.values(),
    'Other'
));

const allUsedTagNames = computed<string[]>(() => {
    if (serverPagedMode.value) {
        return metadataFacetLabels(previewMetadata.value.facets?.tags);
    }

    const sourceItems = importTransactions.value;

    if (sourceItems.length < 1) {
        return [];
    }

    const tagNames: Record<string, boolean> = {};

    for (const transaction of sourceItems) {
        if (!transaction.tagIds || !transaction.originalTagNames) {
            continue;
        }

        for (const [tagId, tagIndex] of itemAndIndex(transaction.tagIds)) {
            const originalTagName = transaction.originalTagNames[tagIndex] as string | undefined;

            if (tagId && tagId !== '0' && allTagsMap.value[tagId] && allTagsMap.value[tagId].name) {
                tagNames[allTagsMap.value[tagId].name] = true;
            } else if (originalTagName) {
                tagNames[originalTagName] = true;
            }
        }
    }

    return objectFieldToArrayItem(tagNames);
});

const allInvalidExpenseCategoryNames = computed<NameValue[]>(() => getCurrentInvalidCategoryNames(TransactionType.Expense));
const allInvalidIncomeCategoryNames = computed<NameValue[]>(() => getCurrentInvalidCategoryNames(TransactionType.Income));
const allInvalidTransferCategoryNames = computed<NameValue[]>(() => getCurrentInvalidCategoryNames(TransactionType.Transfer));
const allInvalidAccountNames = computed<NameValue[]>(() => getCurrentInvalidAccountNames());
const allInvalidTransactionTagNames = computed<NameValue[]>(() => getCurrentInvalidTagNames());
const allOriginalTransactionTagNames = computed<NameValue[]>(() => getAllOriginalTagNames());
const currentDateFilterType = computed<number>(() => resolveImportCheckDatePresetType(
    filters.value.minDatetime,
    filters.value.maxDatetime,
    firstDayOfWeek.value,
    fiscalYearStartValue.value
));

const displayFilterCustomDateRange = computed<string>(() => {
    if (filters.value.minDatetime === null || filters.value.maxDatetime === null) {
        return '';
    }

    const minDisplayTime = formatUnixTimeToLongDateTime(filters.value.minDatetime);
    const maxDisplayTime = formatUnixTimeToLongDateTime(filters.value.maxDatetime);

    return `${minDisplayTime} - ${maxDisplayTime}`
});

const {
    clearSelectedRecurringMatches,
    convertTransactionType,
    showBatchAddDialog,
    showBatchCreateInvalidItemDialog,
    showBatchReplaceDialog,
    showReplaceAllTypesDialog,
    showReplaceInvalidItemDialog
} = useImportCheckDataBatchActions({
    allAccountsMapByName,
    allAccountsMap,
    allCategories,
    allCategoriesMap,
    allInvalidAccountNames,
    allInvalidExpenseCategoryNames,
    allInvalidIncomeCategoryNames,
    allInvalidTransactionTagNames,
    allInvalidTransferCategoryNames,
    allTagsMap,
    assignCategoryIdIfKnown,
    assignDestinationAccountIdIfKnown,
    assignSourceAccountIdIfKnown,
    batchCreateDialog,
    batchReplaceAllTypesDialog,
    batchReplaceDialog,
    getDisplayCount,
    importTransactions,
    isEditing,
    snackbar,
    syncActionableSuggestionDraftState,
    updateTransactionData
});

const { filterMenus: baseFilterMenus, toolMenus } = useImportCheckDataMenus({
    allInvalidAccountNames,
    allInvalidExpenseCategoryNames,
    allInvalidIncomeCategoryNames,
    allInvalidTransactionTagNames,
    allInvalidTransferCategoryNames,
    allOriginalTransactionTagNames,
    allUsedAccountFilterGroups,
    allUsedCategoryFilterGroups,
    allUsedTagNames,
    clearSelectedRecurringMatches,
    convertTransactionType,
    currentDateFilterType,
    currentDescriptionFilterValue,
    displayFilterCustomDateRange,
    filters,
    firstDayOfWeek,
    fiscalYearStartValue,
    getAnnotationFilterTitle,
    getNeedsReviewOrAnnotatedText,
    getNoAnnotationIssuesText,
    isEditing,
    selectedExpenseTransactionCount,
    selectedImportTransactionCount,
    selectedIncomeTransactionCount,
    selectedRecurringMatchCount,
    selectedTransferTransactionCount,
    showBatchAddDialog,
    showBatchCreateInvalidItemDialog,
    showBatchReplaceDialog,
    showCustomDateRangeDialog,
    showCustomDescriptionDialog,
    showReplaceAllTypesDialog,
    showReplaceInvalidItemDialog,
    tt
});

function disableFilterMenuItems(items: ImportTransactionCheckDataMenu[]): ImportTransactionCheckDataMenu[] {
    return items.map(item => ({
        ...item,
        disabled: true,
        items: item.items ? disableFilterMenuItems(item.items) : undefined
    }));
}

const filterMenus = computed<ImportTransactionCheckDataMenuGroup[]>(() => {
    const groups = unref(baseFilterMenus);
    if (!isReclassifying.value) {
        return groups;
    }

    return groups.map(group => ({
        ...group,
        items: disableFilterMenuItems(group.items)
    }));
});

function getDisplayCount(count: number): string {
    return numeralSystem.value.formatNumber(count);
}

function getTablePageOptions(linesCount?: number): NameNumeralValue[] {
    const pageOptions: NameNumeralValue[] = [];

    if (!linesCount || linesCount < 1) {
        pageOptions.push({ value: 10, name: getDisplayCount(10) });
        return pageOptions;
    }

    for (const count of serverPagedMode.value ? [10, 20, 50, 100] : [ 5, 10, 15, 20, 25, 30, 50 ]) {
        if (linesCount < count) {
            break;
        }

        pageOptions.push({ value: count, name: getDisplayCount(count) });
    }

    if (!serverPagedMode.value) {
        pageOptions.push({ value: -1, name: tt('All') });
    }

    return pageOptions;
}

function isTransactionDisplayed(transaction: ImportTransaction): boolean {
    return matchesImportTransactionCheckDataFilters(transaction, filters.value, {
        tagNameById: allTagsMap.value,
        hasAnnotationIssues: candidate => needsAnnotation(candidate),
        isEditing: candidate => editingTransaction.value === candidate,
        matchesSignal: (candidate, signal) => matchesImportPreviewSnapshotSignal(candidate.previewState, signal)
    });
}

function isTagValid(tagIds: string[], tagIndex: number): boolean {
    const tagId = tagIds[tagIndex];
    return !!tagId && !!allTagsMap.value[tagId];
}

function getDisplayDateTime(transaction: ImportTransaction): string {
    return formatUnixTimeToLongDateTime(transaction.time, transaction.utcOffset, currentTimezoneOffsetMinutes.value);
}

function getDisplayTimezone(transaction: ImportTransaction): string {
    return `UTC${getUtcOffsetByUtcOffsetMinutes(transaction.utcOffset)}`;
}

function getDisplayCurrency(value: number, currencyCode: string): string {
    return formatAmountToLocalizedNumeralsWithCurrency(value, currencyCode);
}

function getTransactionDisplayAmount(transaction: ImportTransaction): string {
    let currency = transaction.originalSourceAccountCurrency || defaultCurrency.value;

    if (transaction.sourceAccountId && transaction.sourceAccountId !== '0' && allAccountsMap.value[transaction.sourceAccountId]) {
        currency = allAccountsMap.value[transaction.sourceAccountId]!.currency;
    }

    return getDisplayCurrency(transaction.sourceAmountCents, currency);
}

function getTransactionDisplayDestinationAmount(transaction: ImportTransaction): string {
    // v6.55: 转账和投资类型都需要显示目标金额
    if (transaction.type !== TransactionType.Transfer && transaction.type !== TransactionType.Investment) {
        return '-';
    }

    let currency = transaction.originalDestinationAccountCurrency || defaultCurrency.value;

    if (transaction.destinationAccountId && transaction.destinationAccountId !== '0' && allAccountsMap.value[transaction.destinationAccountId]) {
        currency = allAccountsMap.value[transaction.destinationAccountId]!.currency;
    }

    return getDisplayCurrency(transaction.destinationAmountCents, currency);
}

function getSourceAccountTitle(transaction: ImportTransaction): string {
    if (transaction.type === TransactionType.Expense || transaction.type === TransactionType.Income) {
        return tt('Account');
    } else if (transaction.type === TransactionType.Transfer) {
        return tt('Source Account');
    } else {
        return tt('Account');
    }
}

function getSourceAccountDisplayName(transaction: ImportTransaction): string {
    if (transaction.sourceAccountId) {
        return Account.findAccountNameById(allAccounts.value, transaction.sourceAccountId) || '';
    } else {
        return tt('None');
    }
}

function getDestinationAccountDisplayName(transaction: ImportTransaction): string {
    if (transaction.destinationAccountId) {
        return Account.findAccountNameById(allAccounts.value, transaction.destinationAccountId) || '';
    } else {
        return tt('None');
    }
}

function getCurrentInvalidCategoryNames(transactionType: TransactionType): NameValue[] {
    const invalidCategoryNames: Record<string, boolean> = {};
    const invalidCategories: NameValue[] = [];

    if (!importTransactions.value.length) {
        return invalidCategories;
    }

    for (const importTransaction of importTransactions.value) {
        const categoryId = importTransaction.categoryId;

        if (importTransaction.type === transactionType && (!categoryId || categoryId === '0' || !allCategoriesMap.value[categoryId])) {
            invalidCategoryNames[importTransaction.originalCategoryName] = true;
        }
    }

    for (const name of keys(invalidCategoryNames)) {
        invalidCategories.push({
            name: name || tt('(Empty)'),
            value: name
        });
    }

    return invalidCategories;
}

function getCurrentInvalidAccountNames(): NameValue[] {
    const invalidAccountNames: Record<string, boolean> = {};
    const invalidAccounts: NameValue[] = [];

    if (!importTransactions.value.length) {
        return invalidAccounts;
    }

    for (const importTransaction of importTransactions.value) {
        const sourceAccountId = importTransaction.sourceAccountId;
        const destinationAccountId = importTransaction.destinationAccountId;

        if (!isKnownAccountId(sourceAccountId)) {
            invalidAccountNames[importTransaction.originalSourceAccountName] = true;
        }

        if (importTransaction.type === TransactionType.Transfer && isString(importTransaction.originalDestinationAccountName) && !isKnownAccountId(destinationAccountId)) {
            invalidAccountNames[importTransaction.originalDestinationAccountName] = true;
        }
    }

    for (const name of keys(invalidAccountNames)) {
        invalidAccounts.push({
            name: name || tt('(Empty)'),
            value: name
        });
    }

    return invalidAccounts;
}

function getCurrentInvalidTagNames(): NameValue[] {
    const invalidTagNames: Record<string, boolean> = {};
    const invalidTags: NameValue[] = [];

    if (!importTransactions.value.length) {
        return invalidTags;
    }

    for (const importTransaction of importTransactions.value) {
        if (!importTransaction.tagIds || !importTransaction.originalTagNames) {
            continue;
        }

        for (const [tagId, tagIndex] of itemAndIndex(importTransaction.tagIds)) {
            const originalTagName = importTransaction.originalTagNames[tagIndex] as string | undefined;

            if (!originalTagName) {
                continue;
            }

            if (!tagId || tagId === '0' || !allTagsMap.value[tagId]) {
                invalidTagNames[originalTagName] = true;
            }
        }
    }

    for (const name of keys(invalidTagNames)) {
        invalidTags.push({
            name: name || tt('(Empty)'),
            value: name
        });
    }

    return invalidTags;
}

function getAllOriginalTagNames(): NameValue[] {
    const allOriginalTagNames: Record<string, boolean> = {};
    const allOriginalTags: NameValue[] = [];

    if (!importTransactions.value.length) {
        return allOriginalTags;
    }

    for (const importTransaction of importTransactions.value) {
        if (!importTransaction.originalTagNames) {
            continue;
        }

        for (const tagName of importTransaction.originalTagNames) {
            allOriginalTagNames[tagName] = true;
        }
    }

    for (const name of keys(allOriginalTagNames)) {
        allOriginalTags.push({
            name: name || tt('(Empty)'),
            value: name
        });
    }

    return allOriginalTags;
}

function applySelectionActionToLocalTransactions(
    action: ServerPagedSelectionAction,
    transactions: ImportTransaction[]
): void {
    for (const importTransaction of transactions) {
        switch (action) {
            case 'select_all':
                importTransaction.selected = true;
                break;
            case 'select_valid':
                if (!hasCurrentAnnotationIssue(importTransaction)) {
                    importTransaction.selected = true;
                }
                break;
            case 'select_invalid':
            case 'select_needs_annotation':
                if (hasCurrentAnnotationIssue(importTransaction)) {
                    importTransaction.selected = true;
                }
                break;
            case 'select_none':
                importTransaction.selected = false;
                break;
            case 'invert':
                importTransaction.selected = !importTransaction.selected;
                break;
        }
    }
}

async function applyServerPagedSelection(action: ServerPagedSelectionAction): Promise<boolean> {
    if (selectionInteractionBusy.value) {
        return true;
    }

    if (!serverPagedMode.value || !props.sessionId) {
        return false;
    }

    let selectionSnapshot: { transaction: ImportTransaction; selected: boolean }[] = [];
    let previewUpdates: ImportPreviewUpdatePayload[] = [];
    serverPagedSelectionBusy.value = true;
    try {
        // Bulk actions can leave rows outside their scope untouched, so persist pending choices first.
        try {
            await flushPreviewSelectionAndBuildActionScope();
        } catch (error) {
            // The preflush owns conflict reconciliation; never apply the bulk action or roll it back.
            snackbar.value?.showError(getActionErrorMessage(error, 'Failed to update preview selection'));
            return true;
        }

        const trackedSelectionTransactions = getTrackedTransactionsForSelection()
            .filter(isTransactionDisplayed);
        selectionSnapshot = trackedSelectionTransactions.map(transaction => ({
            transaction,
            selected: transaction.selected
        }));
        emit('invalidatePageRequest');
        previewUpdates = buildConditionalSelectionPreviewUpdates(action);
        applySelectionActionToLocalTransactions(action, trackedSelectionTransactions);
        const response = await services.applyImportPreviewSelectionAction({
            sessionId: props.sessionId,
            selectionAction: action,
            filters: buildServerPreviewQueryFilters(),
            expectedSelectionHash: String(previewMetadata.value.selection_hash || '').trim() || undefined,
            previewUpdates: previewUpdates.length > 0 ? previewUpdates : undefined
        });
        const result = response.data.result;
        serverPagedSelectionMetadataOverride.value = result.metadata as ImportPreviewMetadata;
        for (const previewItem of result.previewItems) {
            const transaction = getTrackedTransactionByPreviewId(Number(previewItem.id));
            if (!transaction) {
                continue;
            }
            syncTransactionFromPreviewDecision(transaction, previewItem);
            rebaseImportPreviewTextSyncConflict(transaction, previewItem);
        }
        reconcileServerPagedDraftsAfterSelection(previewUpdates);
    } catch (error) {
        for (const { transaction, selected } of selectionSnapshot) {
            transaction.selected = selected;
        }
        const selectionConflict = services.getImportPreviewSelectionConflict(error);
        const rowConflict = services.getImportPreviewRowVersionConflict(error);
        if (selectionConflict) {
            serverPagedSelectionMetadataOverride.value = selectionConflict.metadata as ImportPreviewMetadata;
            for (const previewItem of selectionConflict.previewItems) {
                const transaction = getTrackedTransactionByPreviewId(Number(previewItem.id));
                if (!transaction) {
                    continue;
                }
                syncTransactionFromPreviewDecision(transaction, previewItem);
                rebaseImportPreviewTextSyncConflict(transaction, previewItem);
            }
            reconcileServerPagedDraftsAfterSelection(previewUpdates);
        } else if (rowConflict) {
            const conflictPreviewId = Number(rowConflict.previewItem.id);
            const transaction = getTrackedTransactionByPreviewId(conflictPreviewId);
            if (transaction) {
                syncTransactionFromPreviewDecision(transaction, rowConflict.previewItem);
                rebaseImportPreviewTextSyncConflict(transaction, rowConflict.previewItem);
                reconcileServerPagedDraftsAfterSelection(previewUpdates.filter(
                    update => getPreviewUpdateId(update) === conflictPreviewId
                ));
            }
        }
        snackbar.value?.showError(getActionErrorMessage(error, 'Failed to update preview selection'));
    } finally {
        serverPagedSelectionBusy.value = false;
    }

    return true;
}

async function selectAllValid(): Promise<void> {
    if (await applyServerPagedSelection('select_valid')) {
        return;
    }
    if (importTransactions.value.length < 1) {
        return;
    }

    for (const importTransaction of importTransactions.value) {
        if (importTransaction.valid && isTransactionDisplayed(importTransaction)) {
            importTransaction.selected = true;
        }
    }
}

async function selectAllInvalid(): Promise<void> {
    if (await applyServerPagedSelection('select_invalid')) {
        return;
    }
    if (importTransactions.value.length < 1) {
        return;
    }

    for (const importTransaction of importTransactions.value) {
        if (!importTransaction.valid && isTransactionDisplayed(importTransaction)) {
            importTransaction.selected = true;
        }
    }
}

async function selectAllNeedsAnnotation(): Promise<void> {
    if (await applyServerPagedSelection('select_needs_annotation')) {
        return;
    }
    if (importTransactions.value.length < 1) {
        return;
    }

    for (const importTransaction of importTransactions.value) {
        if (needsAnnotation(importTransaction) && isTransactionDisplayed(importTransaction)) {
            importTransaction.selected = true;
        }
    }
}

async function selectAll(): Promise<void> {
    if (await applyServerPagedSelection('select_all')) {
        return;
    }
    if (importTransactions.value.length < 1) {
        return;
    }

    for (const importTransaction of importTransactions.value) {
        if (isTransactionDisplayed(importTransaction)) {
            importTransaction.selected = true;
        }
    }
}

async function selectNone(): Promise<void> {
    if (await applyServerPagedSelection('select_none')) {
        return;
    }
    if (importTransactions.value.length < 1) {
        return;
    }

    for (const importTransaction of importTransactions.value) {
        if (isTransactionDisplayed(importTransaction)) {
            importTransaction.selected = false;
        }
    }
}

async function selectInvert(): Promise<void> {
    if (await applyServerPagedSelection('invert')) {
        return;
    }
    if (importTransactions.value.length < 1) {
        return;
    }

    for (const importTransaction of importTransactions.value) {
        if (isTransactionDisplayed(importTransaction)) {
            importTransaction.selected = !importTransaction.selected;
        }
    }
}

function updateTransactionSelection(transaction: ImportTransaction, selected: boolean): void {
    if (selectionInteractionBusy.value) {
        return;
    }
    transaction.selected = selected;
    cacheServerPagedDraft(transaction);
}

function selectAllInThisPage(): void {
    if (selectionInteractionBusy.value) {
        return;
    }

    for (const importTransaction of currentPageTransactions.value) {
        importTransaction.selected = true;
    }
}

function selectNoneInThisPage(): void {
    if (selectionInteractionBusy.value) {
        return;
    }

    for (const importTransaction of currentPageTransactions.value) {
        importTransaction.selected = false;
    }
}

function selectInvertInThisPage(): void {
    if (selectionInteractionBusy.value) {
        return;
    }

    for (const importTransaction of currentPageTransactions.value) {
        importTransaction.selected = !importTransaction.selected;
    }
}

function editTransaction(transaction: ImportTransaction): void {
    if (isReclassifying.value) {
        return;
    }

    if (editingTransaction.value) {
        editingTransaction.value.tagIds = editingTags.value;
        editingTransaction.value.isManuallyAnnotated = true;
        updateTransactionData(editingTransaction.value);
        syncActionableSuggestionDraftState(editingTransaction.value);
        cacheServerPagedDraft(editingTransaction.value);
    }

    if (editingTransaction.value === transaction) {
        editingTags.value = [];
        editingTransaction.value = null;
    } else {
        editingTransaction.value = transaction;
        editingTags.value = editingTransaction.value.tagIds;
    }
}

function openAnnotationDialog(): void {
    if (isReclassifying.value) {
        return;
    }
    if (selectedAnnotationTransactionCount.value < 1) {
        snackbar.value?.showMessage(getNoSelectedAnnotationText());
        return;
    }

    showAnnotationDialog.value = true;
}

function openBatchCategoryDialogFromAnnotation(): void {
    showAnnotationDialog.value = false;
    showBatchCategoryDialog.value = true;
}

function openBatchAccountDialogFromAnnotation(): void {
    showAnnotationDialog.value = false;
    showBatchAccountDialog.value = true;
}

function editFirstAnnotationTransaction(): void {
    const firstTransaction = selectedAnnotationTransactions.value[0];

    if (!firstTransaction) {
        return;
    }

    showAnnotationDialog.value = false;
    editTransaction(firstTransaction);
}

function updateTransactionData(transaction: ImportTransaction): void {
    transaction.valid = transaction.isTransactionValid() && isTransactionCategoryAccepted(transaction);

    const categoryPath = getAcceptedCategoryPathForTransaction(transaction);
    if (categoryPath) {
        transaction.actualCategoryName = categoryPath.displayCategory;
    } else {
        transaction.actualCategoryName = '';
    }

    if (isKnownAccountId(transaction.sourceAccountId)) {
        transaction.actualSourceAccountName = allAccountsMap.value[transaction.sourceAccountId]!.name;
    } else {
        transaction.actualSourceAccountName = '';
    }

    if (isKnownAccountId(transaction.destinationAccountId)) {
        transaction.actualDestinationAccountName = allAccountsMap.value[transaction.destinationAccountId]!.name;
    } else {
        transaction.actualDestinationAccountName = '';
    }

    transaction.matching = clearResolvedImportPreviewReviewState(
        transaction.matching as Record<string, unknown> | undefined,
        {
            hasMissingCategoryIssue: hasMissingCategoryIssue(transaction),
            hasMissingSourceAccountIssue: hasMissingSourceAccountIssue(transaction),
            hasMissingDestinationAccountIssue: hasMissingDestinationAccountIssue(transaction),
            hasTransferAccountReviewIssue: hasTransferAccountReviewIssue(transaction)
        }
    ) as typeof transaction.matching;
}

function isKnownAccountId(accountId: string | number | null | undefined): boolean {
    const normalizedAccountId = String(accountId || '').trim();
    const account = allAccountsMap.value[normalizedAccountId];
    return !!normalizedAccountId && normalizedAccountId !== '0' && !!account && !account.hidden;
}

function isKnownCategoryIdForType(
    categoryId: string | number | null | undefined,
    transactionType: TransactionType
): boolean {
    void transactionType;
    const normalizedCategoryId = String(categoryId || '').trim();
    if (!normalizedCategoryId || normalizedCategoryId === '0') {
        return false;
    }
    const categoryPath = resolveImportPreviewCategoryPath(normalizedCategoryId, allCategoriesMap.value);
    return !!categoryPath;
}

function assignCategoryIdIfKnown(
    transaction: ImportTransaction,
    categoryId: string | number | null | undefined
): boolean {
    const normalizedCategoryId = String(categoryId || '').trim();
    if (!isKnownCategoryIdForType(normalizedCategoryId, transaction.type)) {
        return false;
    }
    transaction.categoryId = normalizedCategoryId;
    return true;
}

function assignSourceAccountIdIfKnown(
    transaction: ImportTransaction,
    accountId: string | number | null | undefined
): boolean {
    const normalizedAccountId = String(accountId || '').trim();
    if (!isKnownAccountId(normalizedAccountId)) {
        return false;
    }
    transaction.sourceAccountId = normalizedAccountId;
    return true;
}

function assignDestinationAccountIdIfKnown(
    transaction: ImportTransaction,
    accountId: string | number | null | undefined
): boolean {
    const normalizedAccountId = String(accountId || '').trim();
    if (!isKnownAccountId(normalizedAccountId)) {
        return false;
    }
    transaction.destinationAccountId = normalizedAccountId;
    return true;
}

function changeCustomDateFilter(minTime: number, maxTime: number): void {
    if (isReclassifying.value) {
        return;
    }
    filters.value.minDatetime = minTime;
    filters.value.maxDatetime = maxTime;
    showCustomDateRangeDialog.value = false;
}

function onShowDateRangeError(message: string): void {
    snackbar.value?.showError(message);
}

const hasActivePreviewFilters = computed<boolean>(() => (
    filters.value.minDatetime !== null
    || filters.value.maxDatetime !== null
    || filters.value.transactionType !== null
    || filters.value.category !== null
    || filters.value.account !== null
    || filters.value.tag !== null
    || filters.value.signal !== null
    || filters.value.annotation !== null
    || filters.value.description !== null
));

function clearAllPreviewFilters(): void {
    filters.value.minDatetime = null;
    filters.value.maxDatetime = null;
    filters.value.transactionType = null;
    filters.value.category = null;
    filters.value.account = null;
    filters.value.tag = null;
    filters.value.signal = null;
    filters.value.annotation = null;
    filters.value.description = null;
    currentDescriptionFilterValue.value = null;
    currentPage.value = 1;
}

function reset(): void {
    sourceBindingAcknowledgedVersions.value.clear();
    pendingSourceBindingInvalidity.clear();
    serverPagedDrafts.value = new Map();
    serverPagedDraftBaselines.value = new Map();
    serverPagedSelectionBaselines.value = new Map();
    serverPagedSelectionMetadataOverride.value = null;
    editingTransaction.value = null;
    editingTags.value = [];
    filters.value.minDatetime = null;
    filters.value.maxDatetime = null;
    filters.value.transactionType = null;
    filters.value.category = null;
    filters.value.account = null;
    filters.value.tag = null;
    filters.value.signal = null;
    filters.value.annotation = null;
    filters.value.description = null;
    currentPage.value = 1;
    countPerPage.value = 10;
    tableSortBy.value = [];
    currentSortKey.value = '';
    currentSortDirection.value = 'asc';
    lastServerPagedRequestKey.value = '';
}

function setCountPerPage(count: number): void {
    updatePreviewTablePageSize(count);
}

function getSelectedPreviewUpdates(): ImportPreviewUpdatePayload[] {
    return serverPagedMode.value ? buildTrackedPreviewUpdates() : buildSelectedPreviewUpdates();
}

function getSelectedPreviewCount(): number {
    return selectedImportTransactionCount.value;
}

function getSelectedPreviewIds(): number[] {
    cacheCurrentPageDrafts();
    return getTrackedTransactionsForSelection()
        .filter(transaction => transaction.selected)
        .map(transaction => getPreviewId(transaction))
        .filter((previewId): previewId is number => previewId !== null);
}

function getSelectedHistoryRewriteOperations(): ImportPreviewHistoryRewriteAcknowledgementOperation[] {
    cacheCurrentPageDrafts();
    return getTrackedTransactionsForSelection()
        .filter(transaction => transaction.selected)
        .map(transaction => getImportPreviewHistoryRewriteOperation(transaction))
        .filter((operation): operation is ImportPreviewHistoryRewriteAcknowledgementOperation => !!operation);
}

function getSelectedVisibleHistoryRewriteOperationCount(): number {
    return selectedVisibleHistoryRewriteOperationCount.value;
}

function refreshSourceBindingPreviewPage(): void {
    emitServerPagedRequest(currentPage.value, countPerPage.value, { force: true, replaceActive: true });
}

function getCurrentPreviewPage(): number {
    return currentPage.value;
}

function getCurrentPreviewPageSize(): number {
    return countPerPage.value;
}

defineExpose({
    filterMenus,
    toolMenus,
    isEditing,
    canImport,
    selectionInteractionBusy,
    sourceBindingBusy,
    hasPendingSourceBindingDrafts,
    hasStaleSourceBindingRows,
    reconcileSourceBinding,
    refreshSourceBindingPreviewPage,
    reset,
    setCountPerPage,
    getSelectedPreviewUpdates,
    getSelectedPreviewCount,
    getSelectedPreviewIds,
    getSelectedHistoryRewriteOperations,
    getSelectedVisibleHistoryRewriteOperationCount,
    getCurrentPreviewPage,
    getCurrentPreviewPageSize,
    getAnnotationIssues,
    getCurrentServerPagedRequestOptions
});
</script>

<style>
.import-transaction-table .v-autocomplete.v-input.v-input--density-compact:not(.v-textarea) .v-field__input,
.import-transaction-table .v-select.v-input.v-input--density-compact:not(.v-textarea) .v-field__input {
    min-height: inherit;
    padding-top: 4px;
}

.import-transaction-table .v-chip.transaction-tag {
    margin-inline-end: 4px;
    margin-top: 2px;
    margin-bottom: 2px;
}

.import-transaction-table .v-chip.transaction-tag > .v-chip__content {
    display: block;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
}

.import-transaction-table .v-text-field.v-input.v-input--density-compact .v-field__input {
    padding-top: 0;
}

.import-transaction-table .import-preview-cell-text {
    display: inline-block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    vertical-align: bottom;
}

.import-transaction-table .import-preview-cell-text--counterparty,
.import-transaction-table .import-preview-cell-text--payment {
    max-width: 180px;
}

.import-transaction-table .import-preview-cell-text--comment {
    max-width: 240px;
}
</style>
