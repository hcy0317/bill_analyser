<template>
    <v-row class="match-height" data-testid="desktop.rules.page">
        <v-col cols="12">
            <v-card class="finance-workspace">
                <v-layout class="rule-center-layout">
                    <v-navigation-drawer :permanent="alwaysShowNav"
                                         v-model="showNav"
                                         width="260"
                                         class="rule-center-navigation">
                        <nav class="rule-center-nav-rail" :aria-label="tt('Rule Center')">
                            <div
                                v-for="group in groupedNavSections"
                                :key="group.value"
                                class="rule-center-nav-group"
                            >
                                <div class="rule-center-nav-group__label">
                                    {{ group.label }}
                                </div>
                                <div class="rule-center-nav-group__items">
                                    <button
                                        v-for="item in group.items"
                                        :key="item.value"
                                        type="button"
                                        class="rule-center-nav-item"
                                        :class="{ 'rule-center-nav-item--active': activeSecondary === item.value }"
                                        :aria-current="activeSecondary === item.value ? 'page' : undefined"
                                        @click="selectNavItem(item)"
                                    >
                                        <v-icon :icon="item.icon" size="18" class="rule-center-nav-item__icon flex-shrink-0" />
                                        <span class="text-truncate">{{ item.label }}</span>
                                    </button>
                                </div>
                            </div>
                        </nav>
                    </v-navigation-drawer>

                    <v-main class="rule-center-main">
                        <v-card variant="flat" class="rule-center-content-card finance-workspace-panel">
                            <template #title>
                                <div class="finance-page-header title-and-toolbar rule-center-title-toolbar d-flex align-center">
                                    <div class="rule-center-header-title">
                                        <v-btn class="me-1 d-md-none"
                                               density="compact"
                                               color="default"
                                               variant="plain"
                                               :ripple="false"
                                               :icon="true"
                                               @click="showNav = !showNav">
                                            <v-icon :icon="mdiMenu" size="24" />
                                        </v-btn>

                                        <span class="rule-center-header-title__text">{{ currentPageTitle }}</span>

                                        <v-chip
                                            v-if="isPairingOverview"
                                            class="rule-center-pair-count-chip finance-tabular"
                                            color="default"
                                            variant="outlined"
                                            size="small"
                                            label
                                        >
                                            {{ filteredPairs.length }} {{ tt('pairs') }}
                                        </v-chip>
                                    </div>

                                    <v-spacer />

                                    <div class="rule-center-header-actions">
                                        <div
                                            v-show="showRuleHeaderActions"
                                            :id="ruleHeaderActionsTargetId"
                                            class="rule-center-title-actions rule-center-title-actions--compact"
                                        >
                                            <v-btn v-if="isAccountRecognition"
                                                   ref="parserDefaultAccountsButton"
                                                   type="button"
                                                   color="default"
                                                   variant="outlined"
                                                   data-testid="desktop.rules.parser-default-accounts"
                                                   @click="showParserAccountDefaultsDialog = true">
                                                {{ tt('Parser default accounts') }}
                                            </v-btn>
                                        </div>

                                        <div
                                            v-if="showLearningHeaderActions"
                                            :id="learningHeaderActionsTargetId"
                                            class="rule-center-title-actions rule-center-title-actions--compact"
                                        />

                                        <v-btn v-if="showHeaderRefresh"
                                               color="default"
                                               variant="text"
                                               density="compact"
                                               size="32"
                                               :icon="true"
                                               :loading="activeToolbarRefreshing"
                                               @click="refreshActiveView">
                                            <template #loader>
                                                <v-progress-circular indeterminate size="18"/>
                                            </template>
                                            <v-icon :icon="mdiRefresh" size="20" />
                                            <v-tooltip activator="parent">{{ tt('Refresh') }}</v-tooltip>
                                        </v-btn>
                                    </div>
                                </div>
                            </template>

                            <v-card-text class="finance-page-body rule-center-page-body">
                                <v-progress-linear v-if="showPairsLoading" indeterminate color="primary" class="mb-4" />

                                <div v-if="showPairsError"
                                     role="alert"
                                     class="finance-notice finance-notice--error mb-4">
                                    <span>{{ error }}</span>
                                    <v-btn variant="text" size="small" @click="error = null">
                                        {{ tt('Close') }}
                                    </v-btn>
                                </div>

                                <template v-if="isPairingOverview">
                                    <pairs-overview-table v-if="!loading"
                                                          :pairs="filteredPairs"
                                                          :deleting-pair-id="deleting"
                                                          :empty-headline="tt(activeDomain === 'transfer' ? 'No Transfer Pairs' : 'No Duplicate Pairs')"
                                                          @delete="confirmDeletePair" />
                                </template>

                                <template v-else-if="activeDomain === 'transfer' && activeTab === 'rules' && activeRuleConfigTab === 'rules'">
                                    <div class="embedded-rule-panel">
                                        <rule-center-panel init-tab="rules"
                                                           ref="categoryRulePanel"
                                                           :tabs="['rules']"
                                                           :title="tt('Category Recognition')"
                                                           :header-actions-target="ruleHeaderActionsTarget"
                                                           hide-header />
                                    </div>
                                </template>

                                <template v-else-if="isAccountRecognition">
                                    <div class="embedded-rule-panel">
                                        <AccountRulePanel
                                            ref="accountRulePanel"
                                            :title="tt('Account Recognition')"
                                            :header-actions-target="ruleHeaderActionsTarget"
                                            hide-header />
                                    </div>
                                </template>

                                <template v-else-if="activeDomain === 'learning' && activeTab === 'overview'">
                                    <learning-center-panel
                                        key="learning-overview"
                                        init-tab="suggestions"
                                        hide-section-title
                                        :header-actions-target="learningHeaderActionsTarget" />
                                </template>

                                <template v-else-if="activeDomain === 'learning' && activeTab === 'rules'">
                                    <learning-center-panel
                                        key="learning-rules"
                                        init-tab="rules"
                                        hide-section-title
                                        :header-actions-target="learningHeaderActionsTarget" />
                                </template>

                                <template v-else-if="activeDomain === 'llm' && activeTab === 'overview'">
                                    <learning-center-panel
                                        key="llm-overview"
                                        init-tab="llm"
                                        hide-section-title
                                        :header-actions-target="learningHeaderActionsTarget" />
                                </template>

                                <template v-else-if="activeDomain === 'llm' && activeTab === 'config'">
                                    <learning-center-panel
                                        key="llm-config"
                                        init-tab="llm-config"
                                        hide-section-title
                                        :header-actions-target="learningHeaderActionsTarget" />
                                </template>

                                <template v-else-if="activeDomain === 'llm' && activeTab === 'ocr-config'">
                                    <ocr-config-panel
                                        key="ocr-config"
                                        hide-section-title
                                        :header-actions-target="learningHeaderActionsTarget" />
                                </template>
                            </v-card-text>
                        </v-card>
                    </v-main>
                </v-layout>
            </v-card>
        </v-col>
    </v-row>

    <ParserAccountDefaultsDialog
        v-model="showParserAccountDefaultsDialog"
        :account-options="parserDefaultAccountOptions"
        :refresh-accounts="refreshParserDefaultAccounts" />

    <v-dialog v-model="showDeleteDialog" max-width="440" persistent>
        <v-card>
            <v-card-title class="d-flex align-center ga-2 px-5 pt-4 pb-3">
                <v-icon :icon="mdiAlertCircleOutline" color="error" size="22" />
                <span>{{ tt('Delete Pair') }}</span>
            </v-card-title>
            <v-divider />
            <v-card-text class="px-5 pt-4 pb-2 text-body-2">
                {{ tt('Are you sure you want to delete this matching pair?') }}
            </v-card-text>
            <v-card-actions class="px-5 pb-4 pt-3 ga-2">
                <v-spacer />
                <v-btn variant="tonal" :disabled="deleting !== null" @click="showDeleteDialog = false">
                    {{ tt('Cancel') }}
                </v-btn>
                <v-btn color="error" variant="flat" :loading="deleting !== null"
                       @click="doDeletePair">{{ tt('Delete') }}</v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>
</template>

<script lang="ts" setup>
import { computed, ref, watch } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import { useDisplay } from 'vuetify';

import {
    mdiAlertCircleOutline,
    mdiBookCogOutline,
    mdiBookOpenPageVariant,
    mdiBrain,
    mdiCogOutline,
    mdiContentCopy,
    mdiCreation,
    mdiFileDocumentOutline,
    mdiLightbulbOutline,
    mdiLinkVariant,
    mdiMenu,
    mdiRefresh,
    mdiRobotOutline,
    mdiSwapHorizontal,
    mdiTagOutline,
    mdiWalletOutline,
} from '@mdi/js';

import type { BillMatchingPairDetail } from '@/models/bill_matching.ts';
import { useAccountsStore } from '@/stores/account.ts';
import { useMatchingStore } from '@/stores/matching.ts';
import { useI18n } from '@/locales/helpers.ts';
import AccountRulePanel from '@/views/desktop/pairingcenter/components/AccountRulePanel.vue';
import LearningCenterPanel from '@/views/desktop/pairingcenter/components/LearningCenterPanel.vue';
import OcrConfigPanel from '@/views/desktop/pairingcenter/components/OcrConfigPanel.vue';
import PairsOverviewTable from '@/views/desktop/pairingcenter/components/PairsOverviewTable.vue';
import ParserAccountDefaultsDialog from '@/views/desktop/pairingcenter/components/ParserAccountDefaultsDialog.vue';
import RuleCenterPanel from '@/views/desktop/pairingcenter/components/RuleCenterPanel.vue';
import {
    buildRuleCenterQuery,
    normalizeRuleCenterSelection,
    normalizeRuleCenterTab,
    type RuleConfigTab,
    type RuleCenterDomain,
    type RuleCenterSelection,
    type RuleCenterTab,
} from '@/views/desktop/pairingcenter/rule_center_navigation.ts';

type PrimaryNavValue = 'pairing-overview' | 'rule-config' | 'learning' | 'llm';
type SecondaryNavValue =
    | 'transfer-overview'
    | 'duplicate-overview'
    | 'category-recognition'
    | 'account-recognition'
    | 'learning-overview'
    | 'learning-rules'
    | 'llm-recognition'
    | 'llm-config'
    | 'ocr-config';

type PrimaryNavOption = {
    value: PrimaryNavValue;
    label: string;
    icon: string;
};

type SecondaryTabOption = {
    value: SecondaryNavValue;
    label: string;
    icon: string;
    selection: Pick<RuleCenterSelection, 'domain' | 'tab' | 'ruleConfigTab'>;
};

type GroupedNavSection = PrimaryNavOption & {
    items: SecondaryTabOption[];
};

const props = defineProps<{
    initDomain?: unknown;
    initTab?: unknown;
}>();

const route = useRoute();
const router = useRouter();
const display = useDisplay();
const { tt } = useI18n();
const accountsStore = useAccountsStore();
const matchingStore = useMatchingStore();

const initialSelection = normalizeRuleCenterSelection({
    domain: props.initDomain,
    tab: props.initTab,
});

const activeDomain = ref<RuleCenterDomain>(initialSelection.domain);
const activeTab = ref<RuleCenterTab>(initialSelection.tab);
const activeRuleConfigTab = ref<RuleConfigTab>(initialSelection.ruleConfigTab);
const alwaysShowNav = ref<boolean>(display.mdAndUp.value);
const showNav = ref<boolean>(display.mdAndUp.value);
const showDeleteDialog = ref(false);
const showParserAccountDefaultsDialog = ref(false);
const parserDefaultAccountsButton = ref<{ $el: HTMLElement } | null>(null);
const pairToDelete = ref<BillMatchingPairDetail | null>(null);
const deleting = ref<number | null>(null);
const rulePanelRefreshing = ref(false);

interface RefreshablePanel {
    refresh: () => Promise<void>;
}

const categoryRulePanel = ref<RefreshablePanel | null>(null);
const accountRulePanel = ref<RefreshablePanel | null>(null);
const ruleHeaderActionsTargetId = 'rule-center-rule-title-actions';
const ruleHeaderActionsTarget = `#${ruleHeaderActionsTargetId}`;
const learningHeaderActionsTargetId = 'rule-center-learning-title-actions';
const learningHeaderActionsTarget = `#${learningHeaderActionsTargetId}`;

const loading = computed(() => matchingStore.loading);
const error = computed({
    get: () => matchingStore.error,
    set: (val) => { matchingStore.error = val; }
});

const primaryNavButtons = computed<PrimaryNavOption[]>(() => [
    {
        value: 'pairing-overview',
        label: tt('Pairing Overview'),
        icon: mdiLinkVariant,
    },
    {
        value: 'rule-config',
        label: tt('Rules Configuration'),
        icon: mdiBookCogOutline,
    },
    {
        value: 'learning',
        label: tt('Long-term Learning'),
        icon: mdiBrain,
    },
    {
        value: 'llm',
        label: tt('LLM Recognition'),
        icon: mdiRobotOutline,
    },
]);

const activePrimary = computed<PrimaryNavValue>(() => {
    if (activeDomain.value === 'learning') {
        return 'learning';
    }

    if (activeDomain.value === 'llm') {
        return 'llm';
    }

    if (activeTab.value === 'rules') {
        return 'rule-config';
    }

    return 'pairing-overview';
});

const activeSecondary = computed<SecondaryNavValue>(() => {
    if (activeDomain.value === 'duplicate' && activeTab.value === 'overview') {
        return 'duplicate-overview';
    }

    if (activeDomain.value === 'transfer' && activeTab.value === 'rules' && activeRuleConfigTab.value === 'accounts') {
        return 'account-recognition';
    }

    if (activeDomain.value === 'transfer' && activeTab.value === 'rules') {
        return 'category-recognition';
    }

    if (activeDomain.value === 'learning' && activeTab.value === 'rules') {
        return 'learning-rules';
    }

    if (activeDomain.value === 'learning') {
        return 'learning-overview';
    }

    if (activeDomain.value === 'llm' && activeTab.value === 'config') {
        return 'llm-config';
    }

    if (activeDomain.value === 'llm' && activeTab.value === 'ocr-config') {
        return 'ocr-config';
    }

    if (activeDomain.value === 'llm') {
        return 'llm-recognition';
    }

    return 'transfer-overview';
});

function secondaryTabsForPrimary(primary: PrimaryNavValue): SecondaryTabOption[] {
    if (primary === 'pairing-overview') {
        return [
            {
                value: 'transfer-overview',
                label: tt('Transfer Pairing'),
                icon: mdiSwapHorizontal,
                selection: {
                    domain: 'transfer',
                    tab: 'overview',
                    ruleConfigTab: 'rules',
                },
            },
            {
                value: 'duplicate-overview',
                label: tt('Duplicate Pairing'),
                icon: mdiContentCopy,
                selection: {
                    domain: 'duplicate',
                    tab: 'overview',
                    ruleConfigTab: 'rules',
                },
            },
        ];
    }

    if (primary === 'rule-config') {
        return [
            {
                value: 'category-recognition',
                label: tt('Category Recognition'),
                icon: mdiTagOutline,
                selection: {
                    domain: 'transfer',
                    tab: 'rules',
                    ruleConfigTab: 'rules',
                },
            },
            {
                value: 'account-recognition',
                label: tt('Account Recognition'),
                icon: mdiWalletOutline,
                selection: {
                    domain: 'transfer',
                    tab: 'rules',
                    ruleConfigTab: 'accounts',
                },
            },
        ];
    }

    if (primary === 'learning') {
        return [
            {
                value: 'learning-overview',
                label: tt('Auto Suggestions'),
                icon: mdiLightbulbOutline,
                selection: {
                    domain: 'learning',
                    tab: 'overview',
                    ruleConfigTab: 'learning',
                },
            },
            {
                value: 'learning-rules',
                label: tt('Learning Rules'),
                icon: mdiBookOpenPageVariant,
                selection: {
                    domain: 'learning',
                    tab: 'rules',
                    ruleConfigTab: 'learning',
                },
            },
        ];
    }

    return [
        {
            value: 'llm-recognition',
            label: tt('LLM Recognition'),
            icon: mdiCreation,
            selection: {
                domain: 'llm',
                tab: 'overview',
                ruleConfigTab: 'learning',
            },
        },
        {
            value: 'llm-config',
            label: tt('LLM Config'),
            icon: mdiCogOutline,
            selection: {
                domain: 'llm',
                tab: 'config',
                ruleConfigTab: 'learning',
            },
        },
        {
            value: 'ocr-config',
            label: tt('OCR Config'),
            icon: mdiFileDocumentOutline,
            selection: {
                domain: 'llm',
                tab: 'ocr-config',
                ruleConfigTab: 'learning',
            },
        },
    ];
}

const secondaryTabs = computed<SecondaryTabOption[]>(() => secondaryTabsForPrimary(activePrimary.value));

const groupedNavSections = computed<GroupedNavSection[]>(() =>
    primaryNavButtons.value.map(group => ({
        ...group,
        items: secondaryTabsForPrimary(group.value),
    }))
);

const currentTabOption = computed<SecondaryTabOption>(() => {
    return secondaryTabs.value.find(option => option.value === activeSecondary.value) ?? secondaryTabs.value[0]!;
});

const isPairingOverview = computed(() =>
    (activeDomain.value === 'transfer' || activeDomain.value === 'duplicate') && activeTab.value === 'overview'
);
const isCategoryRecognition = computed(() =>
    activeDomain.value === 'transfer' && activeTab.value === 'rules' && activeRuleConfigTab.value === 'rules'
);
const isAccountRecognition = computed(() =>
    activeDomain.value === 'transfer' && activeTab.value === 'rules' && activeRuleConfigTab.value === 'accounts'
);
const parserDefaultAccountOptions = computed(() => accountsStore.allVisiblePlainAccounts.flatMap(account => {
    const id = Number(account.id);
    return Number.isSafeInteger(id) && id > 0 && String(id) === account.id
        ? [{ id, name: account.name }]
        : [];
}));
const showLearningHeaderActions = computed(() =>
    activeDomain.value === 'learning' || activeDomain.value === 'llm'
);
const showRuleHeaderActions = computed(() =>
    isCategoryRecognition.value || isAccountRecognition.value
);
const currentPageTitle = computed(() => currentTabOption.value.label);
const filteredPairs = computed(() => matchingStore.pairs.filter(pair => {
    if (activeDomain.value === 'duplicate') {
        return pair.pairType === 'duplicate' || pair.pairType === 'reconciliation_duplicate';
    }

    return pair.pairType === activeDomain.value;
}));
const showPairsLoading = computed(() => isPairingOverview.value && loading.value);
const showPairsError = computed(() => isPairingOverview.value && !!error.value);
const canRefreshActiveView = computed(() => (
    isPairingOverview.value
        || isCategoryRecognition.value
        || isAccountRecognition.value
));
const showHeaderRefresh = computed(() => (
    canRefreshActiveView.value && !isCategoryRecognition.value && !isAccountRecognition.value
));
const activeToolbarRefreshing = computed(() => (
    isPairingOverview.value
        ? loading.value
        : rulePanelRefreshing.value
));

async function refreshParserDefaultAccounts(force: boolean): Promise<void> {
    await accountsStore.loadAllAccounts({ force });
}

function collapseNavOnMobile(): void {
    if (!alwaysShowNav.value) {
        showNav.value = false;
    }
}

/**
 * 将当前规则中心选择同步到路由 query，保留其他页面状态参数。
 */
function syncQuery(domain: RuleCenterDomain, tab: RuleCenterTab, ruleConfigTab: RuleConfigTab): void {
    void router.replace({
        path: '/pairing/list',
        query: buildRuleCenterQuery(route.query, domain, tab, ruleConfigTab),
    });
}

/**
 * 应用一级域和二级 tab 选择，必要时同步 URL 并刷新当前激活面板。
 */
function applySelection(selection: Pick<RuleCenterSelection, 'domain' | 'tab' | 'ruleConfigTab'>): void {
    const nextTab = normalizeRuleCenterTab(selection.domain, selection.tab);
    const unchanged = activeDomain.value === selection.domain
        && activeTab.value === nextTab
        && activeRuleConfigTab.value === selection.ruleConfigTab;

    activeDomain.value = selection.domain;
    activeTab.value = nextTab;
    activeRuleConfigTab.value = selection.ruleConfigTab;
    collapseNavOnMobile();

    if (unchanged) {
        return;
    }

    syncQuery(activeDomain.value, activeTab.value, activeRuleConfigTab.value);
    void refreshActiveView();
}

function selectPrimaryNav(value: unknown): void {
    const targetPrimary = String(value) as PrimaryNavValue;
    const firstTarget = (activePrimary.value === targetPrimary
        ? currentTabOption.value
        : secondaryTabsForPrimary(targetPrimary)[0]);

    if (firstTarget) {
        applySelection(firstTarget.selection);
    }
}

function selectSecondaryNav(value: unknown): void {
    const targetValue = String(value) as SecondaryNavValue;
    const target = secondaryTabs.value.find(option => option.value === targetValue);

    if (target) {
        applySelection(target.selection);
    }
}

function selectNavItem(item: SecondaryTabOption): void {
    applySelection(item.selection);
}

/**
 * 刷新当前可见的配对概览或规则配置面板，避免隐藏面板发起无关请求。
 */
async function refreshActiveView(): Promise<void> {
    if (isPairingOverview.value) {
        await matchingStore.loadPairs();
        return;
    }

    const activeRulePanel = isCategoryRecognition.value
        ? categoryRulePanel.value
        : isAccountRecognition.value
            ? accountRulePanel.value
            : null;

    if (activeRulePanel) {
        rulePanelRefreshing.value = true;
        try {
            await activeRulePanel.refresh();
        } finally {
            rulePanelRefreshing.value = false;
        }
    }
}

function confirmDeletePair(pair: BillMatchingPairDetail): void {
    pairToDelete.value = pair;
    showDeleteDialog.value = true;
}

/**
 * 删除当前确认的配对记录并刷新列表状态。
 */
async function doDeletePair(): Promise<void> {
    if (!pairToDelete.value) {
        return;
    }

    deleting.value = pairToDelete.value.id;
    await matchingStore.deletePair(pairToDelete.value.id);
    deleting.value = null;
    showDeleteDialog.value = false;
    pairToDelete.value = null;
}

watch(() => display.mdAndUp.value, (newValue) => {
    alwaysShowNav.value = newValue;

    if (!showNav.value) {
        showNav.value = newValue;
    }
});

watch(
    () => [props.initDomain, props.initTab] as const,
    ([initDomain, initTab]) => {
        const selection = normalizeRuleCenterSelection({
            domain: initDomain,
            tab: initTab,
        });

        activeDomain.value = selection.domain;
        activeTab.value = selection.tab;
        activeRuleConfigTab.value = selection.ruleConfigTab;

        if (selection.shouldRewriteQuery) {
            syncQuery(selection.domain, selection.tab, selection.ruleConfigTab);
        }
    },
    { immediate: true }
);

watch(isAccountRecognition, (enabled) => {
    if (!enabled) {
        showParserAccountDefaultsDialog.value = false;
    }
}, { flush: 'sync' });

watch(showParserAccountDefaultsDialog, (enabled) => {
    if (!enabled && isAccountRecognition.value) {
        parserDefaultAccountsButton.value?.$el.focus();
    }
}, { flush: 'post' });

watch(
    isPairingOverview,
    (enabled) => {
        if (enabled && !matchingStore.loading && matchingStore.pairs.length === 0) {
            void matchingStore.loadPairs();
        }
    },
    { immediate: true }
);

defineExpose({
    primaryNavButtons,
    secondaryTabs,
    groupedNavSections,
    selectPrimaryNav,
    selectSecondaryNav,
    selectNavItem,
});
</script>

<style scoped src="./ListPage.scss"></style>
