<template>
    <div class="layout-wrapper layout-nav-type-vertical layout-navbar-static layout-footer-static layout-content-width-fluid"
         data-testid="desktop.layout.root"
         :class="{ 'layout-overlay-nav': isOverlayNav }">
        <div id="desktop-vertical-nav" class="layout-vertical-nav" data-testid="desktop.nav.root" :inert="!isNavExpanded" :class="{'visible': showVerticalOverlayMenu, 'scrolled': isVerticalNavScrolled, 'overlay-nav': isOverlayNav}">
            <div class="nav-header">
                <router-link to="/" class="app-logo d-flex align-center gap-x-3 app-title-wrapper">
                    <div class="d-flex">
                        <img alt="logo" class="main-logo" :src="APPLICATION_LOGO_PATH" />
                    </div>
                    <h1 class="font-weight-medium text-xl">{{ tt('global.app.title') }}</h1>
                </router-link>
            </div>
            <perfect-scrollbar
                tag="ul" class="nav-items"
                :options="{ wheelPropagation: false }"
                @ps-scroll-y="handleNavScroll"
            >
                <li class="nav-link home-link">
                    <router-link to="/" data-testid="desktop.nav.home">
                        <v-icon class="nav-item-icon" :icon="mdiHomeOutline"/>
                        <span class="nav-item-title">{{ tt('Overview') }}</span>
                    </router-link>
                </li>
                <li class="nav-section-title">
                    <div class="title-wrapper">
                        <span class="title-text">{{ tt('Transaction Data') }}</span>
                    </div>
                </li>
                <li class="nav-link">
                    <router-link to="/transaction/list?pageType=0&dateType=7" data-testid="desktop.nav.transactions">
                        <v-icon class="nav-item-icon" :icon="mdiListBoxOutline"/>
                        <span class="nav-item-title d-inline-block">{{ tt('Transaction Details') }}</span>
                        <v-btn density="compact" color="secondary" variant="text" size="22"
                               class="ms-1" :icon="true" v-if="showAddTransactionButtonInDesktopNavbar"
                               @click="showAddDialogInTransactionListPage">
                            <v-icon :icon="mdiPlusCircle" size="22" />
                            <v-tooltip activator="parent">{{ tt('Add Transaction') }}</v-tooltip>
                        </v-btn>
                    </router-link>
                </li>
                <li class="nav-link">
                    <router-link to="/statistics/transaction" data-testid="desktop.nav.statistics">
                        <v-icon class="nav-item-icon" :icon="mdiChartPieOutline"/>
                        <span class="nav-item-title">{{ tt('Statistics & Analysis') }}</span>
                    </router-link>
                </li>
                <li class="nav-link">
                    <router-link to="/statistics/investment" data-testid="desktop.nav.investment">
                        <v-icon class="nav-item-icon" :icon="mdiFinance"/>
                        <span class="nav-item-title">{{ tt('Investment cash flow') }}</span>
                    </router-link>
                </li>
                <li class="nav-link">
                    <router-link to="/action-center" data-testid="desktop.nav.action-center">
                        <v-icon class="nav-item-icon" :icon="mdiInboxArrowDownOutline"/>
                        <span class="nav-item-title">{{ tt('Action Center') }}</span>
                        <v-badge
                            v-if="totalActionCenterPendingCount > 0"
                            :content="totalActionCenterPendingCount"
                            :color="pendingWriteRecoveryCount > 0 ? 'warning' : 'primary'"
                            inline
                            class="ms-2"
                            :data-testid="pendingWriteRecoveryCount > 0 ? 'desktop.nav.action-center.write-recovery-badge' : 'desktop.nav.action-center.badge'"
                        />
                    </router-link>
                </li>
                <li class="nav-section-title">
                    <div class="title-wrapper">
                        <span class="title-text">{{ tt('Basis Data') }}</span>
                    </div>
                </li>
                <li class="nav-link">
                    <router-link to="/account/list" data-testid="desktop.nav.accounts">
                        <v-icon class="nav-item-icon" :icon="mdiCreditCardOutline"/>
                        <span class="nav-item-title">{{ tt('Accounts') }}</span>
                    </router-link>
                </li>
                <li class="nav-link">
                    <router-link to="/category/list" data-testid="desktop.nav.categories">
                        <v-icon class="nav-item-icon" :icon="mdiViewDashboardOutline"/>
                        <span class="nav-item-title">{{ tt('Transaction Categories') }}</span>
                    </router-link>
                </li>
                <li class="nav-link">
                    <router-link to="/tag/list" data-testid="desktop.nav.tags">
                        <v-icon class="nav-item-icon" :icon="mdiTagOutline"/>
                        <span class="nav-item-title">{{ tt('Transaction Tags') }}</span>
                    </router-link>
                </li>
                <li class="nav-link">
                    <router-link to="/template/list" data-testid="desktop.nav.templates">
                        <v-icon class="nav-item-icon" :icon="mdiClipboardTextOutline"/>
                        <span class="nav-item-title">{{ tt('Transaction Templates') }}</span>
                    </router-link>
                </li>
                <li class="nav-link" v-if="isUserScheduledTransactionEnabled()">
                    <router-link to="/schedule/list" data-testid="desktop.nav.schedules">
                        <v-icon class="nav-item-icon" :icon="mdiClipboardTextClockOutline"/>
                        <span class="nav-item-title">{{ tt('Scheduled Transactions') }}</span>
                    </router-link>
                </li>
                <li class="nav-link">
                    <router-link to="/budget/list" data-testid="desktop.nav.budgets">
                        <v-icon class="nav-item-icon" :icon="mdiCalculatorVariantOutline"/>
                        <span class="nav-item-title">{{ tt('Budget Management') }}</span>
                    </router-link>
                </li>
                <li class="nav-link">
                    <router-link to="/pairing/list" data-testid="desktop.nav.rules">
                        <v-icon class="nav-item-icon" :icon="mdiBookCogOutline"/>
                        <span class="nav-item-title">{{ tt('Rule Center') }}</span>
                    </router-link>
                </li>
                <li class="nav-section-title">
                    <div class="title-wrapper">
                        <span class="title-text">{{ tt('Miscellaneous') }}</span>
                    </div>
                </li>
                <li class="nav-link">
                    <router-link to="/exchange_rates" data-testid="desktop.nav.exchange-rates">
                        <v-icon class="nav-item-icon" :icon="mdiSwapHorizontal"/>
                        <span class="nav-item-title">{{ tt('Exchange Rates Data') }}</span>
                    </router-link>
                </li>
                <li class="nav-link">
                    <a href="javascript:void(0);" @click="showMobileQrCode = true">
                        <v-icon class="nav-item-icon" :icon="mdiCellphone"/>
                        <span class="nav-item-title">{{ tt('Use on Mobile Device') }}</span>
                    </a>
                </li>
                <li class="nav-link">
                    <router-link to="/about" data-testid="desktop.nav.about">
                        <v-icon class="nav-item-icon" :icon="mdiInformationOutline"/>
                        <span class="nav-item-title">{{ tt('About') }}</span>
                    </router-link>
                </li>
            </perfect-scrollbar>
        </div>

        <div class="layout-content-wrapper">
            <div class="layout-navbar navbar-blur">
                <div class="navbar-content-container">
                    <div class="d-flex h-100 align-center">
                        <v-btn class="ms-n3 me-2" color="default" variant="text"
                               data-testid="desktop.nav.toggle"
                               :icon="true"
                               :aria-label="tt('Menu')"
                               :aria-expanded="isNavExpanded ? 'true' : 'false'"
                               aria-controls="desktop-vertical-nav"
                               @click="toggleNav">
                            <v-icon :icon="mdiMenu" size="24" />
                        </v-btn>
                        <div class="app-logo d-flex align-center gap-x-3 app-title-wrapper" v-if="isOverlayNav">
                            <div class="d-flex">
                                <img alt="logo" class="main-logo" :src="APPLICATION_LOGO_PATH" />
                            </div>
                            <h1 class="font-weight-medium text-xl">{{ tt('global.app.title') }}</h1>
                        </div>
                        <v-spacer />
                        <v-btn color="primary" variant="text" class="me-2"
                               :icon="true" @click="currentTheme = getNextQuickThemePreference(currentTheme)">
                            <v-icon :icon="currentThemeIcon" size="24" />
                        </v-btn>
                        <v-avatar class="cursor-pointer" variant="tonal"
                                  :color="currentUserAvatar ? 'rgba(0,0,0,0)' : 'primary'">
                            <v-img :src="currentUserAvatar" v-if="currentUserAvatar">
                                <template #placeholder>
                                    <div class="d-flex align-center justify-center fill-height bg-light-primary">
                                        <v-icon color="primary" :icon="mdiAccount"/>
                                    </div>
                                </template>
                            </v-img>
                            <v-icon :icon="mdiAccount" v-else-if="!currentUserAvatar"/>
                            <v-menu activator="parent" width="230" location="bottom end" offset="14px">
                                <v-list>
                                    <v-list-item>
                                        <template #prepend>
                                            <v-list-item-action>
                                                <v-avatar variant="tonal"
                                                          :color="currentUserAvatar ? 'rgba(0,0,0,0)' : 'primary'">
                                                    <v-img :src="currentUserAvatar" v-if="currentUserAvatar">
                                                        <template #placeholder>
                                                            <div class="d-flex align-center justify-center fill-height bg-light-primary">
                                                                <v-icon color="primary" :icon="mdiAccount"/>
                                                            </div>
                                                        </template>
                                                    </v-img>
                                                    <v-icon :icon="mdiAccount" v-else-if="!currentUserAvatar"/>
                                                </v-avatar>
                                            </v-list-item-action>
                                        </template>
                                        <v-list-item-title class="ms-2 font-weight-semibold">
                                            {{ currentNickName }}
                                        </v-list-item-title>
                                    </v-list-item>
                                    <v-divider class="my-2"/>
                                    <v-list-item :prepend-icon="mdiAccountCogOutline"
                                                 :title="tt('User Settings')"
                                                 to="/user/settings"></v-list-item>
                                    <v-list-item :prepend-icon="mdiCogOutline"
                                                 :title="tt('Application Settings')"
                                                 to="/app/settings"></v-list-item>
                                    <v-divider class="my-2"/>
                                    <v-list-item :prepend-icon="mdiLockOutline"
                                                 :title="tt('Lock Application')"
                                                 v-if="isEnableApplicationLock"
                                                 @click="lock"></v-list-item>
                                    <v-list-item :disabled="logouting"
                                                 :prepend-icon="mdiLogout"
                                                 :title="tt('Log Out')"
                                                 @click="logout"></v-list-item>
                                </v-list>
                            </v-menu>
                        </v-avatar>
                    </div>
                </div>
            </div>
            <div class="layout-page-content">
                <div class="page-content-container">
                    <router-view />
                </div>
            </div>
        </div>

        <switch-to-mobile-dialog v-model:show="showMobileQrCode" />

        <div class="layout-overlay" :class="{ 'visible': showVerticalOverlayMenu }" @click="showVerticalOverlayMenu = false"></div>

        <v-overlay class="justify-center align-center" :persistent="true" v-model="showLoading">
            <v-progress-circular indeterminate></v-progress-circular>
        </v-overlay>

        <snack-bar ref="snackbar" />
    </div>
</template>

<script setup lang="ts">
import SnackBar from '@/components/desktop/SnackBar.vue';

import { ref, computed, watch, onMounted, onUnmounted, useTemplateRef } from 'vue';

import { useDisplay, useTheme } from 'vuetify';
import { useRouter } from 'vue-router';

import { useI18n } from '@/locales/helpers.ts';

import { useRootStore } from '@/stores/index.ts';
import { useActionCenterBadgeStore } from '@/stores/actionCenterBadge.ts';
import { useSettingsStore } from '@/stores/setting.ts';
import { useUserStore } from '@/stores/user.ts';
import { useDesktopPageStore } from '@/stores/desktopPage.ts';

import { APPLICATION_LOGO_PATH } from '@/consts/asset.ts';
import {
    SYSTEM_THEME_PREFERENCE,
    getNextQuickThemePreference,
    isDarkApplicationTheme,
    normalizeThemePreference,
    resolveThemePreference
} from '@/core/theme.ts';
import { isUserScheduledTransactionEnabled } from '@/lib/server_settings.ts';
import { isUserLogined, isUserUnlocked } from '@/lib/userstate.ts';
import { listUnknownWrites, WRITE_RECOVERY_EVENT } from '@/lib/writeRecovery.ts';
import { getSystemTheme, setExpenseAndIncomeAmountColor } from '@/lib/ui/common.ts';

import {
    mdiMenu,
    mdiHomeOutline,
    mdiListBoxOutline,
    mdiPlusCircle,
    mdiCreditCardOutline,
    mdiViewDashboardOutline,
    mdiTagOutline,
    mdiClipboardTextOutline,
    mdiClipboardTextClockOutline,
    mdiChartPieOutline,
    mdiFinance,
    mdiSwapHorizontal,
    mdiCogOutline,
    mdiCellphone,
    mdiInformationOutline,
    mdiThemeLightDark,
    mdiWeatherSunny,
    mdiWeatherNight,
    mdiAccount,
    mdiAccountCogOutline,
    mdiLockOutline,
    mdiLogout,
    mdiCalculatorVariantOutline,
    mdiBookCogOutline,
    mdiInboxArrowDownOutline
} from '@mdi/js';

type SnackBarType = InstanceType<typeof SnackBar>;

const display = useDisplay();
const theme = useTheme();
const router = useRouter();

const { tt, initLocale } = useI18n();

const rootStore = useRootStore();
const actionCenterBadgeStore = useActionCenterBadgeStore();
const settingsStore = useSettingsStore();
const userStore = useUserStore();
const desktopPageStore = useDesktopPageStore();

const snackbar = useTemplateRef<SnackBarType>('snackbar');

const logouting = ref<boolean>(false);
const isVerticalNavScrolled = ref<boolean>(false);
const showVerticalOverlayMenu = ref<boolean>(false);
const isDesktopNavHidden = ref<boolean>(false);
const showLoading = ref<boolean>(false);
const showMobileQrCode = ref<boolean>(false);
const localWriteRecoveryCount = ref<number>(listUnknownWrites().length);
const nonWritePendingCount = computed<number>(() => Math.max(
    0,
    actionCenterBadgeStore.totalPendingCount - actionCenterBadgeStore.pendingWriteRecoveryCount
));
const pendingWriteRecoveryCount = computed<number>(() => Math.max(
    localWriteRecoveryCount.value,
    actionCenterBadgeStore.pendingWriteRecoveryCount
));
const totalActionCenterPendingCount = computed<number>(() =>
    nonWritePendingCount.value + pendingWriteRecoveryCount.value
);

const mdAndDown = computed<boolean>(() => display.mdAndDown.value);
const isOverlayNav = computed<boolean>(() => mdAndDown.value || isDesktopNavHidden.value);
const isNavExpanded = computed<boolean>(() => mdAndDown.value ? showVerticalOverlayMenu.value : !isDesktopNavHidden.value);
const currentNickName = computed<string>(() => userStore.currentUserNickname || tt('User'));
const currentUserAvatar = computed<string | null>(() => userStore.getUserAvatarUrl(userStore.currentUserBasicInfo, true));
const currentThemeIcon = computed<string>(() => {
    if (currentTheme.value === SYSTEM_THEME_PREFERENCE) {
        return mdiThemeLightDark;
    }

    return isDarkApplicationTheme(currentTheme.value) ? mdiWeatherNight : mdiWeatherSunny;
});

const currentTheme = computed<string>({
    get: () => {
        return normalizeThemePreference(settingsStore.appSettings.theme);
    },
    set: (value: string) => {
        if (value !== settingsStore.appSettings.theme) {
            settingsStore.setTheme(value);
            theme.change(resolveThemePreference(value, getSystemTheme()));
        }
    }
});

const showAddTransactionButtonInDesktopNavbar = computed<boolean>(() => settingsStore.appSettings.showAddTransactionButtonInDesktopNavbar);
const isEnableApplicationLock = computed<boolean>(() => settingsStore.appSettings.applicationLock);

watch(mdAndDown, (isNarrow) => {
    showVerticalOverlayMenu.value = false;
    if (isNarrow) {
        isDesktopNavHidden.value = false;
    }
});

function handleNavScroll(e: Event): void {
    isVerticalNavScrolled.value = (e.target as HTMLElement).scrollTop > 0;
}

function handleGlobalKeydown(e: KeyboardEvent): void {
    if (e.key === 'Escape' && showVerticalOverlayMenu.value) {
        showVerticalOverlayMenu.value = false;
    }
}

function syncWriteRecoveryCount(): void {
    const count = listUnknownWrites().length;
    localWriteRecoveryCount.value = count;
    actionCenterBadgeStore.syncLocalWriteRecoveryCount(count);
}

function canRefreshActionCenterBadge(): boolean {
    try {
        return isUserLogined() && isUserUnlocked();
    } catch {
        return false;
    }
}

function toggleNav(): void {
    if (mdAndDown.value) {
        showVerticalOverlayMenu.value = !showVerticalOverlayMenu.value;
        return;
    }
    isDesktopNavHidden.value = !isDesktopNavHidden.value;
    if (!isDesktopNavHidden.value) {
        showVerticalOverlayMenu.value = false;
    }
}

onMounted(() => {
    window.addEventListener('keydown', handleGlobalKeydown);
    window.addEventListener(WRITE_RECOVERY_EVENT, syncWriteRecoveryCount);
    window.addEventListener('storage', syncWriteRecoveryCount);
    syncWriteRecoveryCount();
    if (canRefreshActionCenterBadge()) {
        void actionCenterBadgeStore.refreshBadgeCount();
    }
});

onUnmounted(() => {
    window.removeEventListener('keydown', handleGlobalKeydown);
    window.removeEventListener(WRITE_RECOVERY_EVENT, syncWriteRecoveryCount);
    window.removeEventListener('storage', syncWriteRecoveryCount);
});

function lock(): void {
    rootStore.lock();
    router.replace('/unlock');
}

function logout(): void {
    logouting.value = true;
    showLoading.value = true;

    rootStore.logout().then(() => {
        logouting.value = false;
        showLoading.value = false;

        settingsStore.clearAppSettings();

        const localeDefaultSettings = initLocale(userStore.currentUserLanguage, settingsStore.appSettings.timeZone);
        settingsStore.updateLocalizedDefaultSettings(localeDefaultSettings);

        setExpenseAndIncomeAmountColor(userStore.currentUserExpenseAmountColor, userStore.currentUserIncomeAmountColor);

        router.replace('/login');
    }).catch(error => {
        logouting.value = false;
        showLoading.value = false;

        if (!error.processed) {
            snackbar.value?.showError(error);
        }
    });
}

function showAddDialogInTransactionListPage(): void {
    desktopPageStore.setShowAddTransactionDialogInTransactionList();
}
</script>

<style>
.main-logo {
    width: 1.75rem;
    height: 1.75rem;
}

.nav-link.home-link > a:not(.router-link-exact-active):hover::before {
    opacity: calc(var(--v-hover-opacity)* var(--v-theme-overlay-multiplier));
}
</style>
