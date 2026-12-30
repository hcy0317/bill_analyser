import { jest, beforeEach, afterEach, describe, test, expect } from '@jest/globals';
import { mountWithHostRenderer, collectHostCallbacks, hostNodes, hostText } from '../../helpers/hostRenderer';

const mockApi = {
    methods: jest.fn<(...args: any[]) => Promise<any>>(),
    loginStart: jest.fn<(...args: any[]) => Promise<any>>(),
    loginFinish: jest.fn<(...args: any[]) => Promise<any>>(),
    tailscaleLogin: jest.fn<(...args: any[]) => Promise<any>>(),
    tailscaleOidcLoginStart: jest.fn<(...args: any[]) => Promise<any>>(),
    tailscaleOidcLoginComplete: jest.fn<(...args: any[]) => Promise<any>>(),
    tailscaleOidcLinkInspect: jest.fn<(...args: any[]) => Promise<any>>(),
    tailscaleOidcLinkConfirm: jest.fn<(...args: any[]) => Promise<any>>(),
    tailscaleOidcLinkCancel: jest.fn<(...args: any[]) => Promise<any>>()
};
const mockVerify = jest.fn<(...args: any[]) => Promise<any>>();
const mockComplete = jest.fn();
const mockConsumeQuery = jest.fn<(name: string) => string | null>();
const mockRedirect = jest.fn<(url: string) => void>();

let mockMounted: () => Promise<void>;
jest.mock('vue', () => {
    const vue = jest.requireActual<any>('vue');
    return {
        ...vue,
        vModelText: {},
        onMounted: (fn: any) => (mockMounted = fn),
        onUnmounted: (fn: any) => {
            if (vue.getCurrentInstance()) {
                vue.onUnmounted(fn);
            }
        }
    };
});
jest.mock('@/lib/services/serverCredentials', () => ({ __esModule: true, default: mockApi }));
jest.mock('@/lib/serverPasskey', () => ({ authenticateServerPasskey: (...args: any[]) => mockVerify(...args) }));
jest.mock('@/lib/tailscaleOidcRedirect', () => ({
    consumeTailscaleOidcQueryParam: (name: string) => mockConsumeQuery(name),
    redirectToTailscaleOidcAuthorization: (url: string) => mockRedirect(url)
}));
jest.mock('@/stores', () => ({ useRootStore: () => ({ completeExternalLogin: mockComplete }) }));

const actualVue = jest.requireActual<any>('vue');
const Component = jest.requireActual<any>('@/components/common/ServerLoginOptions.vue').default;
const result = { token: 'token', refreshToken: 'refresh', need2FA: false, user: { username: 'alice' } };
const linkInspectFixture = {
    email: 'alice@example.com',
    identityLabel: 'alice@tailnet.ts.net',
    existingUsername: 'alice',
    existingDisplayName: 'Alice Chen',
    requiresPassword: true
};

const originalDocumentDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'document');
const originalWindowDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'window');
const originalHtmlElementDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'HTMLElement');
const originalElementDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'Element');

function restoreGlobalProperty(name: string, descriptor: PropertyDescriptor | undefined): void {
    if (descriptor) {
        Object.defineProperty(globalThis, name, descriptor);
    } else {
        Reflect.deleteProperty(globalThis, name);
    }
}

function findNodeByTestId(root: any, testId: string): any {
    return hostNodes(root).find((node: any) => node.props?.['data-testid'] === testId);
}

function createMockClassList(initial: string[] = []): { contains: (cls: string) => boolean; set: Set<string> } {
    const set = new Set(initial);
    return {
        set,
        contains: (cls: string) => set.has(cls)
    };
}

beforeEach(() => {
    jest.clearAllMocks();
    mockConsumeQuery.mockReturnValue(null);
    mockApi.methods.mockResolvedValue({ data: { success: true, result: { passkey: true, tailscale: true, tailscaleOidc: true } } });
    mockApi.loginStart.mockResolvedValue({ data: { success: true, result: { requestId: 'request', options: {} } } });
    mockApi.loginFinish.mockResolvedValue({ data: { success: true, result } });
    mockApi.tailscaleLogin.mockResolvedValue({ data: { success: true, result } });
    mockApi.tailscaleOidcLoginStart.mockResolvedValue({ data: { success: true, result: { authorizationUrl: 'https://idp.tailscale.com/authorize?state=1' } } });
    mockApi.tailscaleOidcLoginComplete.mockResolvedValue({ data: { success: true, result } });
    mockApi.tailscaleOidcLinkInspect.mockResolvedValue({ data: { success: true, result: linkInspectFixture } });
    mockApi.tailscaleOidcLinkConfirm.mockResolvedValue({ data: { success: true, result } });
    mockApi.tailscaleOidcLinkCancel.mockResolvedValue({ data: { success: true, result: { cancelled: true } } });
    mockVerify.mockResolvedValue({ id: 'credential' });
});

afterEach(() => {
    restoreGlobalProperty('document', originalDocumentDescriptor);
    restoreGlobalProperty('window', originalWindowDescriptor);
    restoreGlobalProperty('HTMLElement', originalHtmlElementDescriptor);
    restoreGlobalProperty('Element', originalElementDescriptor);
});

describe('ServerLoginOptions', () => {
    test('alternate login completes ordinary sessions and preserves 2FA pending state', async () => {
        const emit = jest.fn();
        const props = { loginName: 'alice', disabled: false };
        const vm = Component.setup(props, { expose: jest.fn(), emit });
        await mockMounted();
        expect(vm.methods.value.passkey).toBe(true);

        props.loginName = '';
        await vm.login('passkey');
        expect(mockApi.loginStart).not.toHaveBeenCalled();
        expect(vm.message.value).toContain('用户名或邮箱');

        props.loginName = 'alice';
        await vm.login('passkey');
        expect(mockApi.loginFinish).toHaveBeenCalledWith('request', { id: 'credential' });
        expect(mockComplete).toHaveBeenCalledWith(result);
        expect(emit).toHaveBeenCalledWith('authenticated', result);

        mockComplete.mockClear();
        const pending = { token: 'pending', need2FA: true };
        mockApi.tailscaleLogin.mockResolvedValueOnce({ data: { success: true, result: pending } });
        await vm.login('tailscale');
        expect(mockComplete).not.toHaveBeenCalled();
        expect(emit).toHaveBeenCalledWith('authenticated', pending);

        props.disabled = true;
        await vm.login('passkey');
        expect(mockApi.loginStart).toHaveBeenCalledTimes(1);
    });

    test('cancelled and invalid responses leave password fallback intact', async () => {
        const vm = Component.setup({ loginName: 'alice' }, { expose: jest.fn(), emit: jest.fn() });
        mockApi.methods.mockRejectedValueOnce(new Error('offline'));
        await mockMounted();
        expect(vm.methods.value.passkey).toBe(false);

        mockApi.loginStart.mockResolvedValueOnce({ data: { success: false } });
        await vm.login('passkey');
        expect(mockComplete).not.toHaveBeenCalled();
        expect(vm.busy.value).toBe(false);

        mockVerify.mockRejectedValueOnce(new Error('cancelled'));
        await vm.login('passkey');
        expect(vm.message.value).toContain('未完成');

        mockApi.tailscaleLogin.mockResolvedValueOnce({ data: { success: false } });
        await vm.login('tailscale');
        expect(mockComplete).not.toHaveBeenCalled();
    });

    test('all three alternate login buttons render and invoke their own methods with platform/desktopRequest', async () => {
        const mounted = mountWithHostRenderer(Component, { loginName: 'alice', platform: 'desktop', desktopRequest: 'req-42' });
        await mockMounted();
        await actualVue.nextTick();

        const oidcBtn = findNodeByTestId(mounted.root, 'login-option-tailscale-oidc');
        const passkeyBtn = findNodeByTestId(mounted.root, 'login-option-passkey');
        const tailscaleBtn = findNodeByTestId(mounted.root, 'login-option-tailscale');
        expect(oidcBtn).toBeDefined();
        expect(passkeyBtn).toBeDefined();
        expect(tailscaleBtn).toBeDefined();

        await passkeyBtn.props.onClick();
        await tailscaleBtn.props.onClick();
        await oidcBtn.props.onClick();
        expect(mockApi.loginStart).toHaveBeenCalled();
        expect(mockApi.tailscaleLogin).toHaveBeenCalled();
        expect(mockApi.tailscaleOidcLoginStart).toHaveBeenCalledWith('desktop', 'req-42');
        expect(mockRedirect).toHaveBeenCalledWith('https://idp.tailscale.com/authorize?state=1');
        mounted.app.unmount();
    });

    test('Tailscale OIDC start uses default platform and handles start/redirect failures', async () => {
        const vm = Component.setup({ loginName: '' }, { expose: jest.fn(), emit: jest.fn() });
        await vm.login('tailscaleOidc');
        expect(mockApi.tailscaleOidcLoginStart).toHaveBeenCalledWith('desktop', undefined);
        expect(mockRedirect).toHaveBeenCalled();

        mockApi.tailscaleOidcLoginStart.mockResolvedValueOnce({ data: { success: false } });
        await vm.login('tailscaleOidc');
        expect(vm.message.value).toContain('Tailscale OIDC');
        expect(vm.busy.value).toBe(false);

        mockRedirect.mockImplementationOnce(() => {
            throw new Error('bad url');
        });
        await vm.login('tailscaleOidc');
        expect(vm.message.value).toContain('Tailscale OIDC');
        expect(vm.busy.value).toBe(false);
    });

    test('tailscaleOidcError maps every coarse backend error code to clear scenario guidance', async () => {
        const cases: Array<[string, string]> = [
            ['session_expired', '过期'],
            ['provider_error', '身份验证未完成'],
            ['account_unavailable', '不可用'],
            ['already_bound', '该邮箱对应的已有账号已绑定其他 Tailscale OIDC 身份，请使用密码登录后在「安全设置」中核对绑定状态。'],
            ['email_conflict', '邮箱存在冲突'],
            ['registration_disabled', '未开放 Tailscale OIDC 自动创建新账号'],
            ['failed', '未完成 Tailscale OIDC 登录'],
            ['UNKNOWN_CODE', '未完成 Tailscale OIDC 登录']
        ];

        for (const [code, expectedSnippet] of cases) {
            const vm = Component.setup({ loginName: '', platform: 'desktop' }, { expose: jest.fn(), emit: jest.fn() });
            mockConsumeQuery.mockImplementation((name: string) => (name === 'tailscaleOidcError' ? code : null));
            await mockMounted();
            expect(vm.message.value).toContain('Tailscale OIDC');
            expect(vm.message.value).toContain(expectedSnippet);
            expect(vm.messageTone.value).toBe('error');
            expect(vm.busy.value).toBe(false);
        }
    });

    test('Tailscale OIDC ticket completes direct login (including auto-provisioned account), preserves 2FA, and handles failures', async () => {
        const emit = jest.fn();
        const vm = Component.setup({ loginName: '', platform: 'mobile' }, { expose: jest.fn(), emit });
        mockConsumeQuery.mockImplementation((name: string) => (name === 'tailscaleOidcTicket' ? 'ticket-auto-created' : null));
        await mockMounted();
        expect(mockApi.tailscaleOidcLoginComplete).toHaveBeenCalledWith('ticket-auto-created');
        expect(mockComplete).toHaveBeenCalledWith(result);
        expect(emit).toHaveBeenCalledWith('authenticated', result);
        expect(vm.busy.value).toBe(false);

        mockComplete.mockClear();
        emit.mockClear();
        const pending = { token: 'pending-2fa', need2FA: true };
        mockApi.tailscaleOidcLoginComplete.mockResolvedValueOnce({ data: { success: true, result: pending } });
        await mockMounted();
        expect(mockComplete).not.toHaveBeenCalled();
        expect(emit).toHaveBeenCalledWith('authenticated', pending);

        mockApi.tailscaleOidcLoginComplete.mockResolvedValueOnce({ data: { success: false, error: { code: 'session_expired' } } });
        await mockMounted();
        expect(vm.message.value).toContain('过期');
        expect(vm.busy.value).toBe(false);

        mockApi.tailscaleOidcLoginComplete.mockRejectedValueOnce({ response: { status: 401, data: { error: { code: 'account_unavailable' } } } });
        await mockMounted();
        expect(vm.message.value).toContain('不可用');
        expect(vm.busy.value).toBe(false);
    });

    test('Tailscale OIDC query params are consumed synchronously before api.methods() settles', async () => {
        let resolveMethods!: (value: any) => void;
        const methodsDeferred = new Promise<any>(resolve => { resolveMethods = resolve; });
        mockApi.methods.mockReturnValueOnce(methodsDeferred);
        mockConsumeQuery.mockImplementation((name: string) => (name === 'tailscaleOidcTicket' ? 'ticket-immediate' : null));

        const emit = jest.fn();
        const vm = Component.setup({ loginName: '', platform: 'desktop' }, { expose: jest.fn(), emit });
        const mountedPromise = mockMounted();
        expect(mockConsumeQuery).toHaveBeenNthCalledWith(1, 'tailscaleOidcTicket');
        expect(mockConsumeQuery).toHaveBeenNthCalledWith(2, 'tailscaleOidcLink');
        expect(mockConsumeQuery).toHaveBeenNthCalledWith(3, 'tailscaleOidcError');
        expect(mockConsumeQuery.mock.invocationCallOrder[0]!).toBeLessThan(mockApi.methods.mock.invocationCallOrder[0]!);
        expect(mockConsumeQuery.mock.invocationCallOrder[1]!).toBeLessThan(mockApi.methods.mock.invocationCallOrder[0]!);
        expect(mockConsumeQuery.mock.invocationCallOrder[2]!).toBeLessThan(mockApi.methods.mock.invocationCallOrder[0]!);
        expect(mockApi.tailscaleOidcLoginComplete).toHaveBeenCalledWith('ticket-immediate');
        await Promise.resolve();
        await Promise.resolve();
        expect(mockComplete).toHaveBeenCalledWith(result);
        expect(emit).toHaveBeenCalledWith('authenticated', result);
        expect(vm.busy.value).toBe(false);
        expect(vm.methods.value.tailscaleOidc).toBe(false);
        resolveMethods({ data: { success: true, result: { passkey: false, tailscale: false, tailscaleOidc: true } } });
        await mountedPromise;
        expect(vm.methods.value.tailscaleOidc).toBe(true);
    });

    test('tailscaleOidcLink inspect renders accessible modal dialog, supports wrong password retry and successful confirm', async () => {
        let resolveInspect!: (value: any) => void;
        const inspectDeferred = new Promise<any>(resolve => { resolveInspect = resolve; });
        mockApi.tailscaleOidcLinkInspect.mockReturnValueOnce(inspectDeferred);
        mockConsumeQuery.mockImplementation((name: string) => (name === 'tailscaleOidcLink' ? 'link-ticket-1' : null));

        const mounted = mountWithHostRenderer(Component, { loginName: '', platform: 'desktop', desktopRequest: 'req-9' });
        const mountPromise = mockMounted();
        await actualVue.nextTick();
        expect(findNodeByTestId(mounted.root, 'tailscale-oidc-link-loading')).toBeDefined();
        expect(hostText(mounted.root)).toContain('正在验证 Tailscale 身份信息');

        resolveInspect({ data: { success: true, result: linkInspectFixture } });
        await mountPromise;
        await actualVue.nextTick();

        expect(mockApi.tailscaleOidcLinkInspect).toHaveBeenCalledWith('link-ticket-1');
        const backdrop = findNodeByTestId(mounted.root, 'tailscale-oidc-link-backdrop');
        const dialog = findNodeByTestId(mounted.root, 'tailscale-oidc-link-dialog');
        const closeBtn = findNodeByTestId(mounted.root, 'tailscale-oidc-link-close');
        expect(backdrop).toBeDefined();
        expect(dialog).toBeDefined();
        expect(closeBtn).toBeDefined();
        expect(dialog.props.role).toBe('dialog');
        expect(dialog.props['aria-modal']).toBe('true');
        expect(dialog.props['aria-labelledby']).toBe('slo-link-title');
        expect(dialog.props['aria-describedby']).toBe('slo-link-subtitle');

        const modalText = hostText(mounted.root);
        expect(modalText).toContain('关联已有账号');
        expect(modalText).toContain('alice@tailnet.ts.net');
        expect(modalText).toContain('alice@example.com');
        expect(modalText).toContain('Alice Chen');
        expect(modalText).toContain('@alice');

        // Background buttons are disabled while modal is open
        expect(findNodeByTestId(mounted.root, 'login-option-tailscale-oidc')?.props.disabled).toBe(true);

        // Empty password guard via Enter key
        const passwordInput = findNodeByTestId(mounted.root, 'tailscale-oidc-link-password');
        const enterHandler = collectHostCallbacks(passwordInput).find(e => e.name === 'onKeydown');
        const modelUpdateHandler = collectHostCallbacks(passwordInput).find(e => e.name === 'onUpdate:modelValue');
        expect(enterHandler).toBeDefined();
        expect(modelUpdateHandler).toBeDefined();
        modelUpdateHandler!.callback('');
        await enterHandler!.callback({ key: 'Enter', preventDefault: jest.fn() });
        await actualVue.nextTick();
        expect(mockApi.tailscaleOidcLinkConfirm).not.toHaveBeenCalled();
        expect(hostText(mounted.root)).toContain('请输入当前账号密码');

        // Wrong password keeps modal open and allows retry
        const focusSpy = jest.fn();
        passwordInput.focus = focusSpy;
        modelUpdateHandler!.callback('wrong-pass-1');
        mockApi.tailscaleOidcLinkConfirm.mockRejectedValueOnce({
            response: { status: 401, data: { success: false, error: { code: 'invalid_password', message: 'Invalid password' } } }
        });
        const confirmBtn = findNodeByTestId(mounted.root, 'tailscale-oidc-link-confirm');
        await confirmBtn.props.onClick();
        await actualVue.nextTick();
        await actualVue.nextTick();
        expect(mounted.state.linkSession).not.toBeNull();
        expect(mounted.state.linkPassword).toBe('');
        expect(hostText(mounted.root)).toContain('密码不正确，请重试');
        expect(focusSpy).toHaveBeenCalled();

        // Non-401 error keeps modal open with retry guidance
        modelUpdateHandler!.callback('retry-pass');
        mockApi.tailscaleOidcLinkConfirm.mockRejectedValueOnce(new Error('network down'));
        await confirmBtn.props.onClick();
        await actualVue.nextTick();
        expect(mounted.state.linkSession).not.toBeNull();
        expect(hostText(mounted.root)).toContain('确认关联失败');

        // Correct password confirms and logs in
        modelUpdateHandler!.callback('correct-pass');
        await confirmBtn.props.onClick();
        await actualVue.nextTick();
        expect(mockApi.tailscaleOidcLinkConfirm).toHaveBeenLastCalledWith('link-ticket-1', 'correct-pass');
        expect(mockComplete).toHaveBeenCalledWith(result);
        expect(mounted.state.linkSession).toBeNull();
        expect(mounted.state.linkPassword).toBe('');
        mounted.app.unmount();
    });

    test('confirm returning 400 password_unavailable dynamically downgrades modal to no-password guidance', async () => {
        mockConsumeQuery.mockImplementation((name: string) => (name === 'tailscaleOidcLink' ? 'link-pw-unavail' : null));
        const mounted = mountWithHostRenderer(Component, { loginName: '', platform: 'desktop' });
        await mockMounted();
        await actualVue.nextTick();

        const dialog = findNodeByTestId(mounted.root, 'tailscale-oidc-link-dialog');
        const dialogFocusSpy = jest.fn();
        dialog.focus = dialogFocusSpy;

        const passwordInput = findNodeByTestId(mounted.root, 'tailscale-oidc-link-password');
        const modelUpdateHandler = collectHostCallbacks(passwordInput).find(e => e.name === 'onUpdate:modelValue');
        modelUpdateHandler!.callback('typed-secret');
        mockApi.tailscaleOidcLinkConfirm.mockRejectedValueOnce({
            response: { status: 400, data: { success: false, error: { code: 'password_unavailable', message: 'No local password' } } }
        });

        const confirmBtn = findNodeByTestId(mounted.root, 'tailscale-oidc-link-confirm');
        await confirmBtn.props.onClick();
        await actualVue.nextTick();
        await actualVue.nextTick();

        expect(mounted.state.linkSession).not.toBeNull();
        expect(mounted.state.linkSession.requiresPassword).toBe(false);
        expect(mounted.state.linkPassword).toBe('');
        expect(mounted.state.linkError).toBe('');
        expect(findNodeByTestId(mounted.root, 'tailscale-oidc-link-no-password')).toBeDefined();
        expect(findNodeByTestId(mounted.root, 'tailscale-oidc-link-password')).toBeUndefined();
        expect(findNodeByTestId(mounted.root, 'tailscale-oidc-link-confirm')).toBeUndefined();
        expect(hostText(mounted.root)).toContain('当前未设置本地密码');
        expect(hostText(mounted.root)).toContain('安全设置');
        expect(dialogFocusSpy).toHaveBeenCalled();

        // Also verify resolved success:false payload with password_unavailable
        await mockMounted();
        await actualVue.nextTick();
        mounted.state.linkPassword = 'another-pass';
        mockApi.tailscaleOidcLinkConfirm.mockResolvedValueOnce({
            data: { success: false, error: { code: 'password_unavailable' } }
        });
        await mounted.state.confirmTailscaleOidcLink();
        await actualVue.nextTick();
        expect(mounted.state.linkSession.requiresPassword).toBe(false);
        mounted.app.unmount();
    });

    test('tailscaleOidcLink confirm handles 2FA branch, alternate invalid_password shapes, and expiry closing modal', async () => {
        const emit = jest.fn();
        const vm = Component.setup({ loginName: '', platform: 'desktop' }, { expose: jest.fn(), emit });
        mockConsumeQuery.mockImplementation((name: string) => (name === 'tailscaleOidcLink' ? 'link-ticket-2' : null));
        await mockMounted();

        // 2FA confirm branch
        const pending2FA = { token: 'pending-link-2fa', need2FA: true };
        mockApi.tailscaleOidcLinkConfirm.mockResolvedValueOnce({ data: { success: true, result: pending2FA } });
        vm.linkPassword.value = 'good-pass';
        await vm.confirmTailscaleOidcLink();
        expect(mockComplete).not.toHaveBeenCalled();
        expect(emit).toHaveBeenCalledWith('authenticated', pending2FA);
        expect(vm.linkSession.value).toBeNull();

        // Re-open link session and test resolved { success: false, code: 'invalid_password' }
        await mockMounted();
        vm.linkPassword.value = 'bad-1';
        mockApi.tailscaleOidcLinkConfirm.mockResolvedValueOnce({ data: { success: false, code: 'invalid_password' } });
        await vm.confirmTailscaleOidcLink();
        expect(vm.linkSession.value).not.toBeNull();
        expect(vm.linkError.value).toBe('密码不正确，请重试。');

        // Test errorCode field variant
        vm.linkPassword.value = 'bad-2';
        mockApi.tailscaleOidcLinkConfirm.mockRejectedValueOnce({ response: { status: 401, data: { errorCode: 'invalid_password' } } });
        await vm.confirmTailscaleOidcLink();
        expect(vm.linkSession.value).not.toBeNull();
        expect(vm.linkError.value).toBe('密码不正确，请重试。');

        // Test string error field variant
        vm.linkPassword.value = 'bad-3';
        mockApi.tailscaleOidcLinkConfirm.mockRejectedValueOnce({ response: { status: 401, data: { error: 'invalid_password' } } });
        await vm.confirmTailscaleOidcLink();
        expect(vm.linkSession.value).not.toBeNull();
        expect(vm.linkError.value).toBe('密码不正确，请重试。');

        // Repeated failures leading to oidc_link_expired closes modal and shows top-level expired banner
        vm.linkPassword.value = 'bad-4';
        mockApi.tailscaleOidcLinkConfirm.mockRejectedValueOnce({
            response: { status: 401, data: { success: false, error: { code: 'oidc_link_expired' } } }
        });
        await vm.confirmTailscaleOidcLink();
        expect(vm.linkSession.value).toBeNull();
        expect(vm.linkPassword.value).toBe('');
        expect(vm.message.value).toContain('关联会话已失效');
        expect(vm.message.value).toContain('Tailscale OIDC');

        // Re-open and test generic HTTP 401 without specific code closes modal
        await mockMounted();
        vm.linkPassword.value = 'any-pass';
        mockApi.tailscaleOidcLinkConfirm.mockRejectedValueOnce({ response: { status: 401, data: { message: 'Unauthorized' } } });
        await vm.confirmTailscaleOidcLink();
        expect(vm.linkSession.value).toBeNull();
        expect(vm.message.value).toContain('关联会话已失效');

        // Re-open and test interceptor-processed 401 fallback closes modal
        await mockMounted();
        vm.linkPassword.value = 'any-pass';
        mockApi.tailscaleOidcLinkConfirm.mockRejectedValueOnce({ processed: true });
        await vm.confirmTailscaleOidcLink();
        expect(vm.linkSession.value).toBeNull();
        expect(vm.message.value).toContain('关联会话已失效');

        // Non-object error on confirm
        await mockMounted();
        vm.linkPassword.value = 'any-pass';
        mockApi.tailscaleOidcLinkConfirm.mockRejectedValueOnce('plain-error');
        await vm.confirmTailscaleOidcLink();
        expect(vm.linkSession.value).not.toBeNull();
        expect(vm.linkError.value).toContain('确认关联失败');
    });

    test('tailscaleOidcLink cancel reports server cancellation on success and honest local dismissal on failure', async () => {
        mockConsumeQuery.mockImplementation((name: string) => (name === 'tailscaleOidcLink' ? 'link-cancel-1' : null));
        const mounted = mountWithHostRenderer(Component, { loginName: '', platform: 'mobile' });
        await mockMounted();
        await actualVue.nextTick();

        const cancelBtn = findNodeByTestId(mounted.root, 'tailscale-oidc-link-cancel');
        expect(cancelBtn).toBeDefined();
        await cancelBtn.props.onClick();
        await actualVue.nextTick();
        expect(mockApi.tailscaleOidcLinkCancel).toHaveBeenCalledWith('link-cancel-1');
        expect(mounted.state.linkSession).toBeNull();
        expect(mounted.state.messageTone).toBe('info');
        expect(hostText(mounted.root)).toContain('已取消 Tailscale OIDC 账号关联');
        expect(findNodeByTestId(mounted.root, 'login-option-tailscale-oidc')).toBeDefined();

        // Cancel when no active session is a no-op
        mockApi.tailscaleOidcLinkCancel.mockClear();
        await mounted.state.cancelTailscaleOidcLink();
        expect(mockApi.tailscaleOidcLinkCancel).not.toHaveBeenCalled();

        // Re-open and reject cancel API: closes locally with honest dismissal message (does not claim server cancelled)
        await mockMounted();
        await actualVue.nextTick();
        mockApi.tailscaleOidcLinkCancel.mockRejectedValueOnce(new Error('network error'));
        const closeBtn = findNodeByTestId(mounted.root, 'tailscale-oidc-link-close');
        await closeBtn.props.onClick();
        await actualVue.nextTick();
        expect(mounted.state.linkSession).toBeNull();
        expect(mounted.state.messageTone).toBe('info');
        expect(mounted.state.message).toBe('已关闭绑定确认，请稍后重试或使用密码登录。');
        expect(mounted.state.message).not.toContain('已取消');

        // Re-open and resolve cancel API with success: false: also reports honest dismissal message
        await mockMounted();
        await actualVue.nextTick();
        mockApi.tailscaleOidcLinkCancel.mockResolvedValueOnce({ data: { success: false } });
        await mounted.state.cancelTailscaleOidcLink();
        expect(mounted.state.linkSession).toBeNull();
        expect(mounted.state.message).toBe('已关闭绑定确认，请稍后重试或使用密码登录。');
        mounted.app.unmount();
    });

    test('modal handles Escape key, body scroll lock, dark/light theme sync, and cleanup on unmount', async () => {
        const listeners = new Map<string, Set<(...args: any[]) => void>>();
        const bodyStyle = { overflow: 'auto' };
        const docClasses = createMockClassList();
        const bodyClasses = createMockClassList();
        let dataEbkTheme: string | null = 'dark';
        let queryResult: unknown = null;
        const mockThemeVars: Record<string, string> = {
            '--v-theme-primary': '198, 126, 72',
            '--v-theme-surface': '28, 25, 23',
            '--v-theme-on-surface': '244, 240, 235',
            '--f7-card-bg-color': '#1c1917'
        };

        const mockDocumentElement = {
            classList: docClasses,
            getAttribute: (name: string) => (name === 'data-ebk-theme' ? dataEbkTheme : null)
        };
        const mockDocument = {
            documentElement: mockDocumentElement,
            body: { style: bodyStyle, classList: bodyClasses },
            querySelector: jest.fn(() => queryResult)
        };
        const mockWindow = {
            addEventListener: jest.fn((event: string, fn: (...args: any[]) => void) => {
                if (!listeners.has(event)) listeners.set(event, new Set());
                listeners.get(event)!.add(fn);
            }),
            removeEventListener: jest.fn((event: string, fn: (...args: any[]) => void) => {
                listeners.get(event)?.delete(fn);
            }),
            getComputedStyle: jest.fn(() => ({
                getPropertyValue: (name: string) => mockThemeVars[name] ?? ''
            }))
        };

        Object.defineProperty(globalThis, 'document', { configurable: true, writable: true, value: mockDocument });
        Object.defineProperty(globalThis, 'window', { configurable: true, writable: true, value: mockWindow });

        mockConsumeQuery.mockImplementation((name: string) => (name === 'tailscaleOidcLink' ? 'link-modal-ux' : null));
        const mounted = mountWithHostRenderer(Component, { loginName: '', platform: 'desktop' });
        await mockMounted();
        await actualVue.nextTick();

        // Dark theme detected via data-ebk-theme="dark", theme vars synced, body scroll locked
        expect(mounted.state.isDialogDark).toBe(true);
        expect(mounted.state.dialogThemeStyle['--v-theme-surface']).toBe('28, 25, 23');
        expect(mounted.state.dialogThemeStyle['--f7-card-bg-color']).toBe('#1c1917');
        expect(findNodeByTestId(mounted.root, 'tailscale-oidc-link-backdrop').props.class).toContain('slo-modal-backdrop--dark');
        expect(bodyStyle.overflow).toBe('hidden');
        expect(mockWindow.addEventListener).toHaveBeenCalledWith('keydown', expect.any(Function));

        // Non-Escape key on dialog is ignored
        const dialog = findNodeByTestId(mounted.root, 'tailscale-oidc-link-dialog');
        const dialogKeydown = collectHostCallbacks(dialog).find(e => e.name === 'onKeydown');
        expect(dialogKeydown).toBeDefined();
        dialogKeydown!.callback({ key: 'Tab', preventDefault: jest.fn(), stopPropagation: jest.fn() });
        expect(mockApi.tailscaleOidcLinkCancel).not.toHaveBeenCalled();

        // Escape key on dialog cancels and unlocks scroll
        const preventDefault = jest.fn();
        const stopPropagation = jest.fn();
        dialogKeydown!.callback({ key: 'Escape', preventDefault, stopPropagation });
        await Promise.resolve();
        await actualVue.nextTick();
        expect(preventDefault).toHaveBeenCalled();
        expect(stopPropagation).toHaveBeenCalled();
        expect(mockApi.tailscaleOidcLinkCancel).toHaveBeenCalledWith('link-modal-ux');
        expect(mounted.state.linkSession).toBeNull();
        expect(bodyStyle.overflow).toBe('auto');
        expect(mockWindow.removeEventListener).toHaveBeenCalledWith('keydown', expect.any(Function));

        // Light theme via data-ebk-theme="light"
        dataEbkTheme = 'light';
        await mockMounted();
        await actualVue.nextTick();
        expect(mounted.state.isDialogDark).toBe(false);
        expect(findNodeByTestId(mounted.root, 'tailscale-oidc-link-backdrop').props.class).toContain('slo-modal-backdrop--light');

        // Escape key via global window listener closes modal
        const windowKeydown = Array.from(listeners.get('keydown') ?? [])[0];
        expect(windowKeydown).toBeDefined();
        windowKeydown!({ key: 'Escape', preventDefault: jest.fn(), stopPropagation: jest.fn() });
        await Promise.resolve();
        await actualVue.nextTick();
        expect(mounted.state.linkSession).toBeNull();

        // Dark theme detection via Framework7 html.theme-dark and Vuetify .v-theme--dark querySelector
        dataEbkTheme = null;
        docClasses.set.add('theme-dark');
        await mockMounted();
        await actualVue.nextTick();
        expect(mounted.state.isDialogDark).toBe(true);
        await mounted.state.cancelTailscaleOidcLink();
        await actualVue.nextTick();

        docClasses.set.clear();
        bodyClasses.set.add('v-theme--dark');
        await mockMounted();
        await actualVue.nextTick();
        expect(mounted.state.isDialogDark).toBe(true);
        await mounted.state.cancelTailscaleOidcLink();
        await actualVue.nextTick();

        bodyClasses.set.clear();
        queryResult = { isVuetifyDark: true };
        await mockMounted();
        await actualVue.nextTick();
        expect(mounted.state.isDialogDark).toBe(true);

        // Unmounting while modal is open restores body overflow and removes window keydown listener
        expect(bodyStyle.overflow).toBe('hidden');
        mounted.app.unmount();
        expect(bodyStyle.overflow).toBe('auto');
        expect(listeners.get('keydown')?.size ?? 0).toBe(0);
    });

    test('requiresPassword: false renders manual security-settings downgrade guidance without password form', async () => {
        mockConsumeQuery.mockImplementation((name: string) => (name === 'tailscaleOidcLink' ? 'link-nopass-1' : null));
        mockApi.tailscaleOidcLinkInspect.mockResolvedValueOnce({
            data: {
                success: true,
                result: {
                    email: 'bob@example.com',
                    identityLabel: 'bob@example.com',
                    existingUsername: 'bob',
                    requiresPassword: false
                }
            }
        });

        const mounted = mountWithHostRenderer(Component, { loginName: '', platform: 'desktop' });
        await mockMounted();
        await actualVue.nextTick();

        expect(findNodeByTestId(mounted.root, 'tailscale-oidc-link-no-password')).toBeDefined();
        expect(findNodeByTestId(mounted.root, 'tailscale-oidc-link-password')).toBeUndefined();
        expect(findNodeByTestId(mounted.root, 'tailscale-oidc-link-confirm')).toBeUndefined();
        const text = hostText(mounted.root);
        expect(text).toContain('bob@example.com');
        expect(text).toContain('bob');
        expect(text).toContain('安全设置');

        // Confirm is a no-op when requiresPassword is false
        await mounted.state.confirmTailscaleOidcLink();
        expect(mockApi.tailscaleOidcLinkConfirm).not.toHaveBeenCalled();

        // Cancel / return button dismisses modal
        const cancelBtn = findNodeByTestId(mounted.root, 'tailscale-oidc-link-cancel');
        await cancelBtn.props.onClick();
        expect(mockApi.tailscaleOidcLinkCancel).toHaveBeenCalledWith('link-nopass-1');
        expect(mounted.state.linkSession).toBeNull();
        mounted.app.unmount();
    });

    test('tailscaleOidcLink inspect handles expired, 401, and generic failures without opening modal', async () => {
        mockConsumeQuery.mockImplementation((name: string) => (name === 'tailscaleOidcLink' ? 'link-bad' : null));
        const vm = Component.setup({ loginName: '', platform: 'desktop' }, { expose: jest.fn(), emit: jest.fn() });

        mockApi.tailscaleOidcLinkInspect.mockRejectedValueOnce({
            response: { status: 401, data: { success: false, error: { code: 'oidc_link_expired' } } }
        });
        await mockMounted();
        expect(vm.linkSession.value).toBeNull();
        expect(vm.message.value).toContain('关联会话已失效');

        mockApi.tailscaleOidcLinkInspect.mockResolvedValueOnce({
            data: { success: false, error: { code: 'oidc_link_expired' } }
        });
        await mockMounted();
        expect(vm.linkSession.value).toBeNull();
        expect(vm.message.value).toContain('关联会话已失效');

        mockApi.tailscaleOidcLinkInspect.mockResolvedValueOnce({ data: { success: false } });
        await mockMounted();
        expect(vm.linkSession.value).toBeNull();
        expect(vm.message.value).toContain('未能读取');

        mockApi.tailscaleOidcLinkInspect.mockRejectedValueOnce(new Error('timeout'));
        await mockMounted();
        expect(vm.linkSession.value).toBeNull();
        expect(vm.message.value).toContain('未能读取');
    });
});
