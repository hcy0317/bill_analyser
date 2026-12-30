import { beforeEach, describe, expect, jest, test } from '@jest/globals';

const actualVue = jest.requireActual('vue') as any;
const mockRouter = { replace: jest.fn() };
const mockThemeChange = jest.fn();
const mockInitLocale = jest.fn<(...args: any[]) => { locale: string }>(() => ({ locale: 'zh-Hans' }));
const mockSetExpenseAndIncomeAmountColor = jest.fn();
const mockLock = jest.fn();
const mockLogout = jest.fn<() => Promise<void>>();
const mockClearAppSettings = jest.fn();
const mockUpdateLocalizedDefaultSettings = jest.fn();
const mockSetTheme = jest.fn<(value: string) => void>();
const mockShowAddDialog = jest.fn();
let mockMdAndDown: any;
let mockScheduledEnabled = true;
const mockTemplateHandlers: Array<{ name: string; handler: (...args: any[]) => unknown }> = [];
const mockNativeClickHandlers: Array<(...args: any[]) => unknown> = [];
const mockMountedCallbacks: Array<() => void> = [];
const mockUnmountedCallbacks: Array<() => void> = [];
const mockWindowKeydownListeners = new Set<(event: any) => void>();
const mockAddEventListener = jest.fn((type: string, listener: (event: any) => void) => {
    if (type === 'keydown') mockWindowKeydownListeners.add(listener);
});
const mockRemoveEventListener = jest.fn((type: string, listener: (event: any) => void) => {
    if (type === 'keydown') mockWindowKeydownListeners.delete(listener);
});

const mockSettingsStore = actualVue.reactive({
    appSettings: {
        theme: 'system',
        timeZone: 'Asia/Shanghai',
        showAddTransactionButtonInDesktopNavbar: true,
        applicationLock: true
    },
    clearAppSettings: mockClearAppSettings,
    updateLocalizedDefaultSettings: mockUpdateLocalizedDefaultSettings,
    setTheme: mockSetTheme
});
const mockUserStore = actualVue.reactive({
    currentUserNickname: 'Alice',
    currentUserBasicInfo: { avatar: 'avatar.png' },
    currentUserLanguage: 'zh-Hans',
    currentUserExpenseAmountColor: 'red',
    currentUserIncomeAmountColor: 'green',
    getUserAvatarUrl: jest.fn(() => 'https://example.test/avatar.png')
});
const mockRootStore = { lock: mockLock, logout: mockLogout };
const mockDesktopStore = { setShowAddTransactionDialogInTransactionList: mockShowAddDialog };
const mockRefreshBadgeCount = jest.fn<() => Promise<void>>().mockResolvedValue(undefined);
const mockSyncLocalWriteRecoveryCount = jest.fn<(count?: number) => void>();
const mockActionCenterBadgeStore = actualVue.reactive({
    totalPendingCount: 0,
    pendingWriteRecoveryCount: 0,
    refreshBadgeCount: mockRefreshBadgeCount,
    syncLocalWriteRecoveryCount: mockSyncLocalWriteRecoveryCount
});
let mockIsUserLogined = true;
let mockIsUserUnlocked = true;
let mockUserStateThrows = false;

jest.mock('vue', () => {
    const actual = jest.requireActual('vue') as any;
    return {
        ...actual,
        useTemplateRef: () => actual.ref(null),
        onMounted: (callback: () => void) => mockMountedCallbacks.push(callback),
        onUnmounted: (callback: () => void) => mockUnmountedCallbacks.push(callback)
    };
});
jest.mock('vuetify', () => ({
    useDisplay: () => ({ mdAndDown: mockMdAndDown }),
    useTheme: () => ({ change: mockThemeChange })
}));
jest.mock('vue-router', () => ({ useRouter: () => mockRouter }));
jest.mock('@/locales/helpers.ts', () => ({
    useI18n: () => ({ tt: (key: string) => `tt:${key}`, initLocale: mockInitLocale })
}));
jest.mock('@/stores/index.ts', () => ({ useRootStore: () => mockRootStore }));
jest.mock('@/stores/actionCenterBadge.ts', () => ({ useActionCenterBadgeStore: () => mockActionCenterBadgeStore }));
jest.mock('@/stores/setting.ts', () => ({ useSettingsStore: () => mockSettingsStore }));
jest.mock('@/stores/user.ts', () => ({ useUserStore: () => mockUserStore }));
jest.mock('@/stores/desktopPage.ts', () => ({ useDesktopPageStore: () => mockDesktopStore }));
jest.mock('@/consts/asset.ts', () => ({ APPLICATION_LOGO_PATH: '/logo.png' }));
jest.mock('@/core/theme.ts', () => ({
    SYSTEM_THEME_PREFERENCE: 'system',
    getNextQuickThemePreference: (value: string) => value === 'system' ? 'light' : value === 'light' ? 'dark' : 'system',
    isDarkApplicationTheme: (value: string) => value === 'dark',
    normalizeThemePreference: (value: string) => value || 'system',
    resolveThemePreference: (value: string, system: string) => value === 'system' ? system : `resolved:${value}`
}));
jest.mock('@/lib/server_settings.ts', () => ({ isUserScheduledTransactionEnabled: () => mockScheduledEnabled }));
jest.mock('@/lib/userstate.ts', () => ({
    ...(jest.requireActual('@/lib/userstate.ts') as Record<string, unknown>),
    isUserLogined: () => {
        if (mockUserStateThrows) throw new Error('storage unavailable');
        return mockIsUserLogined;
    },
    isUserUnlocked: () => {
        if (mockUserStateThrows) throw new Error('storage unavailable');
        return mockIsUserUnlocked;
    }
}));
jest.mock('@/lib/ui/common.ts', () => ({
    getSystemTheme: () => 'dark',
    setExpenseAndIncomeAmountColor: (...args: unknown[]) => mockSetExpenseAndIncomeAmountColor(...args)
}));
jest.mock('@/components/desktop/SnackBar.vue', () => ({
    __esModule: true,
    default: actualVue.defineComponent({ name: 'SnackBarStub', setup: () => () => actualVue.h('div', { class: 'snackbar-stub' }) })
}));

const MainLayout = require('@/views/desktop/MainLayout.vue').default as any;

function setupLayout(): any {
    return MainLayout.setup({}, { attrs: {}, slots: {}, emit: jest.fn(), expose: () => undefined });
}

async function flush(times = 6): Promise<void> {
    for (let index = 0; index < times; index++) await Promise.resolve();
    await actualVue.nextTick();
}

function collectNativeClickHandlers(node: any, handlers: Array<(...args: any[]) => unknown>): void {
    if (!node) return;
    if (Array.isArray(node)) {
        for (const child of node) collectNativeClickHandlers(child, handlers);
        return;
    }
    if (typeof node !== 'object') return;
    if ((node.type === 'a' || String(node.props?.class ?? '').includes('layout-overlay'))
        && typeof node.props?.onClick === 'function') {
        handlers.push(node.props.onClick);
    }
    collectNativeClickHandlers(node.children, handlers);
}

async function renderLayout(configure?: (bindings: any) => void): Promise<string> {
    const { createSSRApp, defineComponent, h } = actualVue;
    const { renderToString } = jest.requireActual('vue/server-renderer') as any;
    const RuntimeLayout = {
        ...MainLayout,
        setup(_props: unknown, context: any) {
            const bindings = MainLayout.setup({}, context);
            configure?.(bindings);
            return bindings;
        },
        render(_ctx: any, _cache: any[], $props: any, $setup: any, $data: any, $options: any) {
            const vnode = MainLayout.render(_ctx, _cache, $props, $setup, $data, $options);
            collectNativeClickHandlers(vnode, mockNativeClickHandlers);
            return vnode;
        }
    };
    const Stub = defineComponent({
        inheritAttrs: false,
        setup: (_props: unknown, { attrs, slots }: any) => () => {
            for (const [name, value] of Object.entries(attrs)) {
                if (!name.startsWith('on')) continue;
                for (const handler of Array.isArray(value) ? value : [value]) {
                    if (typeof handler === 'function') {
                        mockTemplateHandlers.push({ name, handler: handler as (...args: any[]) => unknown });
                    }
                }
            }
            return h(
                'div',
                attrs,
                Object.values(slots).flatMap((slot: any) => {
                    try {
                        return slot?.({}) ?? [];
                    } catch {
                        return [];
                    }
                })
            );
        }
    });
    const app = createSSRApp(RuntimeLayout);
    for (const name of [
        'router-link', 'router-view', 'perfect-scrollbar', 'switch-to-mobile-dialog',
        'v-icon', 'v-btn', 'v-badge', 'v-tooltip', 'v-spacer', 'v-avatar', 'v-img', 'v-menu',
        'v-list', 'v-list-item', 'v-list-item-action', 'v-list-item-title', 'v-divider',
        'v-overlay', 'v-progress-circular'
    ]) app.component(name, Stub);
    app.config.warnHandler = () => undefined;
    return renderToString(app);
}

beforeEach(() => {
    jest.clearAllMocks();
    mockMdAndDown = actualVue.ref(false);
    mockScheduledEnabled = true;
    mockSettingsStore.appSettings.theme = 'system';
    mockSettingsStore.appSettings.timeZone = 'Asia/Shanghai';
    mockSettingsStore.appSettings.showAddTransactionButtonInDesktopNavbar = true;
    mockSettingsStore.appSettings.applicationLock = true;
    mockUserStore.currentUserNickname = 'Alice';
    mockUserStore.currentUserBasicInfo = { avatar: 'avatar.png' };
    mockUserStore.currentUserLanguage = 'zh-Hans';
    mockUserStore.currentUserExpenseAmountColor = 'red';
    mockUserStore.currentUserIncomeAmountColor = 'green';
    mockUserStore.getUserAvatarUrl.mockReturnValue('https://example.test/avatar.png');
    mockLogout.mockResolvedValue(undefined);
    mockActionCenterBadgeStore.totalPendingCount = 0;
    mockActionCenterBadgeStore.pendingWriteRecoveryCount = 0;
    mockRefreshBadgeCount.mockResolvedValue(undefined);
    mockSyncLocalWriteRecoveryCount.mockReset();
    mockIsUserLogined = true;
    mockIsUserUnlocked = true;
    mockUserStateThrows = false;
    mockTemplateHandlers.length = 0;
    mockNativeClickHandlers.length = 0;
    mockMountedCallbacks.length = 0;
    mockUnmountedCallbacks.length = 0;
    mockWindowKeydownListeners.clear();
    Object.defineProperty(globalThis, 'window', {
        configurable: true,
        writable: true,
        value: {
            addEventListener: mockAddEventListener,
            removeEventListener: mockRemoveEventListener
        }
    });
    mockSetTheme.mockImplementation(value => {
        mockSettingsStore.appSettings.theme = value;
    });
});

describe('desktop MainLayout production-loaded behavior', () => {
    test('collapses desktop navigation and clears an open overlay when restoring it', () => {
        const bindings = setupLayout();
        expect(bindings.isDesktopNavHidden.value).toBe(false);
        expect(bindings.isOverlayNav.value).toBe(false);

        bindings.toggleNav();
        expect(bindings.isDesktopNavHidden.value).toBe(true);
        expect(bindings.isOverlayNav.value).toBe(true);

        bindings.showVerticalOverlayMenu.value = true;
        bindings.toggleNav();
        expect(bindings.isDesktopNavHidden.value).toBe(false);
        expect(bindings.isOverlayNav.value).toBe(false);
        expect(bindings.showVerticalOverlayMenu.value).toBe(false);
    });

    test('opens the narrow-screen overlay without collapsing desktop navigation', () => {
        mockMdAndDown.value = true;
        const bindings = setupLayout();
        expect(bindings.showVerticalOverlayMenu.value).toBe(false);
        expect(bindings.isNavExpanded.value).toBe(false);
        bindings.toggleNav();
        expect(bindings.showVerticalOverlayMenu.value).toBe(true);
        expect(bindings.isNavExpanded.value).toBe(true);
        expect(bindings.isDesktopNavHidden.value).toBe(false);
        expect(bindings.isOverlayNav.value).toBe(true);
        bindings.toggleNav();
        expect(bindings.showVerticalOverlayMenu.value).toBe(false);
        expect(bindings.isNavExpanded.value).toBe(false);
    });

    test('resets navigation state across breakpoint transitions and closes overlay on Escape', async () => {
        mockMdAndDown.value = true;
        const bindings = setupLayout();
        for (const callback of mockMountedCallbacks) callback();
        expect(mockAddEventListener).toHaveBeenCalledWith('keydown', expect.any(Function));

        bindings.toggleNav();
        expect(bindings.showVerticalOverlayMenu.value).toBe(true);
        for (const listener of mockWindowKeydownListeners) listener({ key: 'Enter' });
        expect(bindings.showVerticalOverlayMenu.value).toBe(true);
        for (const listener of mockWindowKeydownListeners) listener({ key: 'Escape' });
        expect(bindings.showVerticalOverlayMenu.value).toBe(false);
        for (const listener of mockWindowKeydownListeners) listener({ key: 'Escape' });
        expect(bindings.showVerticalOverlayMenu.value).toBe(false);

        bindings.toggleNav();
        expect(bindings.showVerticalOverlayMenu.value).toBe(true);
        mockMdAndDown.value = false;
        await flush();
        expect(bindings.showVerticalOverlayMenu.value).toBe(false);
        expect(bindings.isNavExpanded.value).toBe(true);

        bindings.toggleNav();
        expect(bindings.isDesktopNavHidden.value).toBe(true);
        expect(bindings.isNavExpanded.value).toBe(false);
        mockMdAndDown.value = true;
        await flush();
        expect(bindings.isDesktopNavHidden.value).toBe(false);
        expect(bindings.showVerticalOverlayMenu.value).toBe(false);

        for (const callback of mockUnmountedCallbacks) callback();
        expect(mockRemoveEventListener).toHaveBeenCalledWith('keydown', expect.any(Function));
    });

    test('renders a desktop toggle with aria-expanded and applies distinct overlay classes on collapse', async () => {
        const desktop = await renderLayout();
        expect(desktop).toContain('data-testid="desktop.nav.toggle"');
        expect(desktop).toContain('aria-expanded="true"');
        expect(desktop).toContain('aria-controls="desktop-vertical-nav"');
        expect(desktop).toContain('id="desktop-vertical-nav"');
        expect(desktop).not.toContain('layout-overlay-nav');
        const collapsed = await renderLayout(bindings => bindings.toggleNav());
        expect(collapsed).toContain('layout-overlay-nav');
        expect(collapsed).toContain('aria-expanded="false"');
        expect(collapsed).toContain('class="layout-vertical-nav overlay-nav"');
        mockMdAndDown.value = true;
        const mobileHidden = await renderLayout();
        const mobileExpanded = await renderLayout(bindings => bindings.toggleNav());
        for (const hidden of [collapsed, mobileHidden]) {
            expect(hidden).toMatch(/<div id="desktop-vertical-nav"[^>]*\sinert(?:[\s>]|="")/);
        }
        for (const expanded of [desktop, mobileExpanded]) {
            expect(expanded).not.toMatch(/<div id="desktop-vertical-nav"[^>]*\sinert\b/);
        }
    });

    test('derives navigation, user, avatar, lock, and all quick-theme states', () => {
        const bindings = setupLayout();
        expect(bindings.mdAndDown.value).toBe(false);
        expect(bindings.currentNickName.value).toBe('Alice');
        expect(bindings.currentUserAvatar.value).toBe('https://example.test/avatar.png');
        expect(bindings.currentTheme.value).toBe('system');
        expect(bindings.currentThemeIcon.value).toBeTruthy();
        expect(bindings.showAddTransactionButtonInDesktopNavbar.value).toBe(true);
        expect(bindings.isEnableApplicationLock.value).toBe(true);

        bindings.currentTheme.value = 'system';
        expect(mockSetTheme).not.toHaveBeenCalled();
        bindings.currentTheme.value = 'light';
        expect(mockSetTheme).toHaveBeenCalledWith('light');
        expect(mockThemeChange).toHaveBeenCalledWith('resolved:light');
        expect(bindings.currentThemeIcon.value).toBeTruthy();
        bindings.currentTheme.value = 'dark';
        expect(bindings.currentThemeIcon.value).toBeTruthy();

        mockUserStore.currentUserNickname = '';
        mockUserStore.getUserAvatarUrl.mockReturnValue(null);
        expect(setupLayout().currentNickName.value).toBe('tt:User');
        expect(setupLayout().currentUserAvatar.value).toBeNull();
    });

    test('tracks scroll and overlay state, locks, and opens the transaction dialog', () => {
        const bindings = setupLayout();
        bindings.handleNavScroll({ target: { scrollTop: 10 } });
        expect(bindings.isVerticalNavScrolled.value).toBe(true);
        bindings.handleNavScroll({ target: { scrollTop: 0 } });
        expect(bindings.isVerticalNavScrolled.value).toBe(false);

        bindings.lock();
        expect(mockLock).toHaveBeenCalledTimes(1);
        expect(mockRouter.replace).toHaveBeenCalledWith('/unlock');
        bindings.showAddDialogInTransactionListPage();
        expect(mockShowAddDialog).toHaveBeenCalledTimes(1);
    });

    test('logout success clears loading, resets localized settings and routes to login', async () => {
        const bindings = setupLayout();
        bindings.logout();
        expect(bindings.logouting.value).toBe(true);
        expect(bindings.showLoading.value).toBe(true);
        await flush();

        expect(bindings.logouting.value).toBe(false);
        expect(bindings.showLoading.value).toBe(false);
        expect(mockClearAppSettings).toHaveBeenCalledTimes(1);
        expect(mockInitLocale).toHaveBeenCalledWith('zh-Hans', 'Asia/Shanghai');
        expect(mockUpdateLocalizedDefaultSettings).toHaveBeenCalledWith({ locale: 'zh-Hans' });
        expect(mockSetExpenseAndIncomeAmountColor).toHaveBeenCalledWith('red', 'green');
        expect(mockRouter.replace).toHaveBeenCalledWith('/login');
    });

    test('logout exposes only unprocessed errors and always clears busy state', async () => {
        for (const error of [{ processed: false }, { processed: true }]) {
            mockLogout.mockRejectedValueOnce(error);
            const bindings = setupLayout();
            const snackbar = { showError: jest.fn() };
            bindings.snackbar.value = snackbar;
            bindings.logout();
            await flush();
            expect(bindings.logouting.value).toBe(false);
            expect(bindings.showLoading.value).toBe(false);
            if (error.processed) expect(snackbar.showError).not.toHaveBeenCalled();
            else expect(snackbar.showError).toHaveBeenCalledWith(error);
        }
    });

    test('renders desktop and mobile template branches with optional navigation and account controls', async () => {
        const desktop = await renderLayout();
        expect(desktop).toContain('data-testid="desktop.layout.root"');
        expect(desktop).toContain('data-testid="desktop.nav.schedules"');
        expect(desktop).toContain('data-testid="desktop.nav.action-center"');
        expect(desktop).toContain('tt:Lock Application');
        expect(desktop).toContain('https://example.test/avatar.png');

        mockMdAndDown.value = true;
        mockScheduledEnabled = false;
        mockSettingsStore.appSettings.showAddTransactionButtonInDesktopNavbar = false;
        mockSettingsStore.appSettings.applicationLock = false;
        mockUserStore.currentUserNickname = '';
        mockUserStore.getUserAvatarUrl.mockReturnValue(null);
        const mobile = await renderLayout(bindings => {
            bindings.showVerticalOverlayMenu.value = true;
            bindings.isVerticalNavScrolled.value = true;
            bindings.showLoading.value = true;
            bindings.showMobileQrCode.value = true;
        });
        expect(mobile).toContain('layout-overlay-nav');
        expect(mobile).toContain('overlay-nav');
        expect(mobile).not.toContain('data-testid="desktop.nav.schedules"');
        expect(mobile).not.toContain('tt:Lock Application');
        expect(mobile).toContain('tt:User');

        expect(mockNativeClickHandlers.length).toBeGreaterThanOrEqual(2);
        for (const handler of mockNativeClickHandlers) handler();

        for (const { name, handler } of mockTemplateHandlers) {
            if (name === 'onPsScrollY') handler({ target: { scrollTop: 4 } });
            else if (name.startsWith('onUpdate:')) handler(false);
            else handler({ target: { scrollTop: 0 } });
            await flush(2);
        }
    });

    test('syncs pending write recovery badge across window events and cleans up listeners on unmount', async () => {
        const values = new Map<string, string>();
        Object.defineProperty(globalThis, 'localStorage', {
            configurable: true,
            value: {
                getItem: (key: string) => values.get(key) ?? null,
                setItem: (key: string, value: string) => values.set(key, value),
                removeItem: (key: string) => values.delete(key)
            }
        });
        values.set('ebk_user_info', JSON.stringify({ username: 'alice', id: '1' }));
        values.set('ebk_unconfirmed_writes:user:alice', JSON.stringify([{
            key: 'layout-badge-op-0001', owner: 'user:alice', method: 'POST', path: '/api/bills', createdAt: 1
        }]));
        const listeners = new Map<string, Set<(...args: any[]) => void>>();
        mockAddEventListener.mockImplementation((type: string, fn: (...args: any[]) => void) => {
            if (type === 'keydown') mockWindowKeydownListeners.add(fn);
            if (!listeners.has(type)) listeners.set(type, new Set());
            listeners.get(type)!.add(fn);
        });
        mockRemoveEventListener.mockImplementation((type: string, fn: (...args: any[]) => void) => {
            if (type === 'keydown') mockWindowKeydownListeners.delete(fn);
            listeners.get(type)?.delete(fn);
        });

        const html = await renderLayout();
        expect(html).toContain('desktop.nav.action-center.write-recovery-badge');
        const bindings = setupLayout();
        for (const mounted of mockMountedCallbacks) mounted();
        expect(bindings.pendingWriteRecoveryCount.value).toBe(1);

        values.delete('ebk_unconfirmed_writes:user:alice');
        listeners.get('bill-write-recovery')?.forEach(fn => fn());
        expect(bindings.pendingWriteRecoveryCount.value).toBe(0);

        for (const cleanup of mockUnmountedCallbacks) cleanup();
        expect(listeners.get('bill-write-recovery')?.size ?? 0).toBe(0);
        expect(listeners.get('storage')?.size ?? 0).toBe(0);
    });

    test('renders primary badge for general pending work, warning badge for write recovery, and triggers background refresh when unlocked', async () => {
        // Zero pending work renders neither badge
        const emptyHtml = await renderLayout();
        expect(emptyHtml).not.toContain('desktop.nav.action-center.badge');
        expect(emptyHtml).not.toContain('desktop.nav.action-center.write-recovery-badge');

        // Non-write pending work uses primary badge and action-center.badge testid
        mockActionCenterBadgeStore.totalPendingCount = 4;
        mockActionCenterBadgeStore.pendingWriteRecoveryCount = 0;
        const primaryHtml = await renderLayout();
        expect(primaryHtml).toContain('data-testid="desktop.nav.action-center.badge"');
        expect(primaryHtml).toContain('color="primary"');
        expect(primaryHtml).toContain('content="4"');
        expect(primaryHtml).not.toContain('desktop.nav.action-center.write-recovery-badge');

        // Write recovery pending work uses warning badge, preserves write-recovery-badge testid, and shows combined total
        mockActionCenterBadgeStore.totalPendingCount = 5;
        mockActionCenterBadgeStore.pendingWriteRecoveryCount = 2;
        const warningHtml = await renderLayout();
        expect(warningHtml).toContain('data-testid="desktop.nav.action-center.write-recovery-badge"');
        expect(warningHtml).toContain('color="warning"');
        expect(warningHtml).toContain('content="5"');
        expect(warningHtml).not.toContain('data-testid="desktop.nav.action-center.badge"');

        // Triggers refreshBadgeCount on mount only when logged in & unlocked
        mockMountedCallbacks.length = 0;
        mockRefreshBadgeCount.mockClear();
        setupLayout();
        for (const mounted of mockMountedCallbacks) mounted();
        expect(mockRefreshBadgeCount).toHaveBeenCalledTimes(1);

        mockMountedCallbacks.length = 0;
        mockRefreshBadgeCount.mockClear();
        mockIsUserUnlocked = false;
        setupLayout();
        for (const mounted of mockMountedCallbacks) mounted();
        expect(mockRefreshBadgeCount).not.toHaveBeenCalled();

        mockMountedCallbacks.length = 0;
        mockRefreshBadgeCount.mockClear();
        mockUserStateThrows = true;
        setupLayout();
        for (const mounted of mockMountedCallbacks) mounted();
        expect(mockRefreshBadgeCount).not.toHaveBeenCalled();
    });

    test('adds new local unknown writes on top of non-write pending count and drops cleanly back to primary badge on clear', async () => {
        const values = new Map<string, string>();
        Object.defineProperty(globalThis, 'localStorage', {
            configurable: true,
            value: {
                getItem: (key: string) => values.get(key) ?? null,
                setItem: (key: string, value: string) => values.set(key, value),
                removeItem: (key: string) => values.delete(key)
            }
        });
        values.set('ebk_user_info', JSON.stringify({ username: 'alice', id: '1' }));
        const listeners = new Map<string, Set<(...args: any[]) => void>>();
        mockAddEventListener.mockImplementation((type: string, fn: (...args: any[]) => void) => {
            if (type === 'keydown') mockWindowKeydownListeners.add(fn);
            if (!listeners.has(type)) listeners.set(type, new Set());
            listeners.get(type)!.add(fn);
        });
        mockRemoveEventListener.mockImplementation((type: string, fn: (...args: any[]) => void) => {
            if (type === 'keydown') mockWindowKeydownListeners.delete(fn);
            listeners.get(type)?.delete(fn);
        });
        mockSyncLocalWriteRecoveryCount.mockImplementation((count = 0) => {
            const nonWrite = Math.max(0, mockActionCenterBadgeStore.totalPendingCount - mockActionCenterBadgeStore.pendingWriteRecoveryCount);
            mockActionCenterBadgeStore.pendingWriteRecoveryCount = count;
            mockActionCenterBadgeStore.totalPendingCount = nonWrite + count;
        });

        // Baseline: 3 anomalies + 0 store writes => displays 3 with primary badge
        mockActionCenterBadgeStore.totalPendingCount = 3;
        mockActionCenterBadgeStore.pendingWriteRecoveryCount = 0;
        const baselineHtml = await renderLayout();
        expect(baselineHtml).toContain('data-testid="desktop.nav.action-center.badge"');
        expect(baselineHtml).toContain('color="primary"');
        expect(baselineHtml).toContain('content="3"');

        const bindings = setupLayout();
        for (const mounted of mockMountedCallbacks) mounted();
        expect(bindings.totalActionCenterPendingCount.value).toBe(3);
        expect(bindings.pendingWriteRecoveryCount.value).toBe(0);

        // 1 new local unknown write fires => displays 4 with warning badge
        values.set('ebk_unconfirmed_writes:user:alice', JSON.stringify([{
            key: 'layout-badge-op-0002', owner: 'user:alice', method: 'POST', path: '/api/bills', createdAt: 2
        }]));
        listeners.get('bill-write-recovery')?.forEach(fn => fn());
        expect(mockSyncLocalWriteRecoveryCount).toHaveBeenLastCalledWith(1);
        expect(bindings.pendingWriteRecoveryCount.value).toBe(1);
        expect(bindings.totalActionCenterPendingCount.value).toBe(4);
        const warningHtml = await renderLayout();
        expect(warningHtml).toContain('data-testid="desktop.nav.action-center.write-recovery-badge"');
        expect(warningHtml).toContain('color="warning"');
        expect(warningHtml).toContain('content="4"');

        // Clearing the local unknown write => drops back to 3 with primary badge
        values.delete('ebk_unconfirmed_writes:user:alice');
        listeners.get('bill-write-recovery')?.forEach(fn => fn());
        expect(mockSyncLocalWriteRecoveryCount).toHaveBeenLastCalledWith(0);
        expect(bindings.pendingWriteRecoveryCount.value).toBe(0);
        expect(bindings.totalActionCenterPendingCount.value).toBe(3);
        const restoredHtml = await renderLayout();
        expect(restoredHtml).toContain('data-testid="desktop.nav.action-center.badge"');
        expect(restoredHtml).toContain('color="primary"');
        expect(restoredHtml).toContain('content="3"');
        expect(restoredHtml).not.toContain('desktop.nav.action-center.write-recovery-badge');

        for (const cleanup of mockUnmountedCallbacks) cleanup();
    });
});
