<template>
    <div ref="rootEl" class="server-login-options" v-if="hasVisibleContent">
        <div
            v-if="activeAction === 'linkInspect'"
            class="slo-card slo-card--loading"
            data-testid="tailscale-oidc-link-loading"
            role="status"
            aria-live="polite"
        >
            <span class="slo-spinner slo-spinner--accent" aria-hidden="true"></span>
            <span class="slo-loading-text">正在验证 Tailscale 身份信息…</span>
        </div>

        <template v-else-if="hasAuthMethods">
            <div class="slo-divider" aria-hidden="true">
                <span>其他登录方式</span>
            </div>
            <div class="slo-actions" :aria-hidden="isLinkModalOpen ? 'true' : undefined">
                <button
                    v-if="methods.tailscaleOidc"
                    type="button"
                    class="slo-action-btn slo-action-btn--accent"
                    data-testid="login-option-tailscale-oidc"
                    :disabled="busy || disabled || isLinkModalOpen"
                    @click="login('tailscaleOidc')"
                >
                    <span class="slo-action-btn__icon" aria-hidden="true">
                        <svg viewBox="0 0 24 24" width="18" height="18" fill="currentColor">
                            <circle cx="5" cy="5" r="2" opacity="0.45" />
                            <circle cx="12" cy="5" r="2" opacity="0.45" />
                            <circle cx="19" cy="5" r="2" opacity="0.45" />
                            <circle cx="5" cy="12" r="2" />
                            <circle cx="12" cy="12" r="2" />
                            <circle cx="19" cy="12" r="2" />
                            <circle cx="5" cy="19" r="2" opacity="0.45" />
                            <circle cx="12" cy="19" r="2" />
                            <circle cx="19" cy="19" r="2" opacity="0.45" />
                        </svg>
                    </span>
                    <span class="slo-action-btn__label">使用 Tailscale OIDC 登录</span>
                    <span v-if="activeAction === 'tailscaleOidc'" class="slo-spinner slo-spinner--accent" aria-hidden="true"></span>
                    <svg v-else class="slo-action-btn__chevron" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                        <polyline points="9 18 15 12 9 6" />
                    </svg>
                </button>

                <button
                    v-if="methods.passkey"
                    type="button"
                    class="slo-action-btn"
                    data-testid="login-option-passkey"
                    :disabled="busy || disabled || isLinkModalOpen"
                    @click="login('passkey')"
                >
                    <span class="slo-action-btn__icon" aria-hidden="true">
                        <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
                            <circle cx="8" cy="15" r="4" />
                            <path d="M10.85 12.15 19 4" />
                            <path d="m18 5 2 2" />
                            <path d="m15 8 2 2" />
                        </svg>
                    </span>
                    <span class="slo-action-btn__label">Passkey / Windows Hello 登录</span>
                    <span v-if="activeAction === 'passkey'" class="slo-spinner" aria-hidden="true"></span>
                </button>

                <button
                    v-if="methods.tailscale"
                    type="button"
                    class="slo-action-btn"
                    data-testid="login-option-tailscale"
                    :disabled="busy || disabled || isLinkModalOpen"
                    @click="login('tailscale')"
                >
                    <span class="slo-action-btn__icon" aria-hidden="true">
                        <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round">
                            <path d="M12 3 5 6v6c0 4.5 3 7.7 7 9 4-1.3 7-4.5 7-9V6l-7-3z" />
                            <path d="m9.5 12 1.8 1.8 3.5-3.8" />
                        </svg>
                    </span>
                    <span class="slo-action-btn__label">使用已绑定的 Tailscale 身份</span>
                    <span v-if="activeAction === 'tailscale'" class="slo-spinner" aria-hidden="true"></span>
                </button>
            </div>
            <p v-if="methods.passkey" class="slo-hint">Passkey 请先填写用户名；设备验证失败时仍可使用密码登录。</p>
        </template>

        <div
            v-if="message"
            class="slo-banner"
            :class="messageTone === 'error' ? 'slo-banner--error' : 'slo-banner--info'"
            data-testid="server-login-options-message"
            :role="messageTone === 'error' ? 'alert' : 'status'"
            aria-live="polite"
        >
            <svg v-if="messageTone === 'error'" class="slo-banner__icon" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <circle cx="12" cy="12" r="10" />
                <line x1="12" y1="8" x2="12" y2="12" />
                <line x1="12" y1="16" x2="12.01" y2="16" />
            </svg>
            <svg v-else class="slo-banner__icon" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <circle cx="12" cy="12" r="10" />
                <line x1="12" y1="16" x2="12" y2="12" />
                <line x1="12" y1="8" x2="12.01" y2="8" />
            </svg>
            <span class="slo-banner__text">{{ message }}</span>
        </div>

        <Teleport to="body" :disabled="teleportDisabled">
            <div
                v-if="linkSession"
                class="slo-modal-backdrop"
                :class="isDialogDark ? 'slo-modal-backdrop--dark' : 'slo-modal-backdrop--light'"
                :style="dialogThemeStyle"
                data-testid="tailscale-oidc-link-backdrop"
            >
                <section
                    ref="linkDialogEl"
                    class="slo-modal"
                    data-testid="tailscale-oidc-link-dialog"
                    role="dialog"
                    aria-modal="true"
                    aria-labelledby="slo-link-title"
                    aria-describedby="slo-link-subtitle"
                    tabindex="-1"
                    @keydown="handleEscapeKeydown"
                >
                    <div class="slo-modal__header">
                        <div class="slo-modal__badge" aria-hidden="true">
                            <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                                <path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71" />
                                <path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71" />
                            </svg>
                        </div>
                        <div class="slo-modal__heading">
                            <h3 id="slo-link-title" class="slo-modal__title">关联已有账号</h3>
                            <p id="slo-link-subtitle" class="slo-modal__subtitle">检测到该 Tailscale 身份与已有账号使用相同邮箱</p>
                        </div>
                        <button
                            type="button"
                            class="slo-modal__close"
                            data-testid="tailscale-oidc-link-close"
                            aria-label="关闭并取消关联"
                            :disabled="busy"
                            @click="cancelTailscaleOidcLink"
                        >
                            <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                <line x1="18" y1="6" x2="6" y2="18" />
                                <line x1="6" y1="6" x2="18" y2="18" />
                            </svg>
                        </button>
                    </div>

                    <dl class="slo-summary">
                        <div class="slo-summary__row">
                            <dt class="slo-summary__label">已验证的 Tailscale 身份</dt>
                            <dd class="slo-summary__value">
                                <span class="slo-summary__primary">{{ linkSession.identityLabel }}</span>
                                <span v-if="showDistinctLinkEmail" class="slo-summary__meta">{{ linkSession.email }}</span>
                            </dd>
                        </div>
                        <div class="slo-summary__row">
                            <dt class="slo-summary__label">匹配到的现有账号</dt>
                            <dd class="slo-summary__value">
                                <span class="slo-summary__primary">{{ linkAccountPrimaryLabel }}</span>
                                <span v-if="showDistinctExistingUsername" class="slo-summary__tag">@{{ linkSession.existingUsername }}</span>
                            </dd>
                        </div>
                    </dl>

                    <template v-if="linkSession.requiresPassword">
                        <p class="slo-modal__desc">
                            确认后将把该 Tailscale 身份绑定到此账号并直接登录，后续可一键免密登录。
                        </p>
                        <div class="slo-field">
                            <label class="slo-field__label" for="slo-link-password">当前账号密码</label>
                            <input
                                id="slo-link-password"
                                ref="linkPasswordInput"
                                v-model="linkPassword"
                                class="slo-field__input"
                                :class="{ 'slo-field__input--error': Boolean(linkError) }"
                                data-testid="tailscale-oidc-link-password"
                                type="password"
                                autocomplete="current-password"
                                placeholder="请输入当前账号密码"
                                :disabled="busy"
                                :aria-invalid="Boolean(linkError)"
                                @keydown.enter.prevent="confirmTailscaleOidcLink"
                            />
                            <p v-if="linkError" class="slo-field__error" data-testid="tailscale-oidc-link-error" role="alert">
                                {{ linkError }}
                            </p>
                        </div>
                        <div class="slo-modal__actions">
                            <button
                                type="button"
                                class="slo-btn slo-btn--primary"
                                data-testid="tailscale-oidc-link-confirm"
                                :disabled="busy || !linkPassword"
                                @click="confirmTailscaleOidcLink"
                            >
                                <span v-if="activeAction === 'linkConfirm'" class="slo-spinner slo-spinner--on-accent" aria-hidden="true"></span>
                                <span>{{ activeAction === 'linkConfirm' ? '正在确认并登录…' : '确认绑定并登录' }}</span>
                            </button>
                            <button
                                type="button"
                                class="slo-btn slo-btn--ghost"
                                data-testid="tailscale-oidc-link-cancel"
                                :disabled="busy"
                                @click="cancelTailscaleOidcLink"
                            >
                                {{ activeAction === 'linkCancel' ? '正在取消…' : '取消' }}
                            </button>
                        </div>
                    </template>

                    <template v-else>
                        <div class="slo-notice" data-testid="tailscale-oidc-link-no-password" role="note">
                            <svg class="slo-notice__icon" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                <circle cx="12" cy="12" r="10" />
                                <line x1="12" y1="16" x2="12" y2="12" />
                                <line x1="12" y1="8" x2="12.01" y2="8" />
                            </svg>
                            <p class="slo-notice__text">
                                该账号当前未设置本地密码，请使用原有方式登录后在「安全设置」中手动绑定此 Tailscale 身份。
                            </p>
                        </div>
                        <div class="slo-modal__actions">
                            <button
                                type="button"
                                class="slo-btn slo-btn--ghost slo-btn--full"
                                data-testid="tailscale-oidc-link-cancel"
                                :disabled="busy"
                                @click="cancelTailscaleOidcLink"
                            >
                                {{ activeAction === 'linkCancel' ? '正在返回…' : '取消 / 返回' }}
                            </button>
                        </div>
                    </template>
                </section>
            </div>
        </Teleport>
    </div>
</template>
<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue';
import api, { type LoginMethods, type TailscaleOidcLinkInspectResult } from '@/lib/services/serverCredentials';
import { authenticateServerPasskey } from '@/lib/serverPasskey';
import { consumeTailscaleOidcQueryParam, redirectToTailscaleOidcAuthorization } from '@/lib/tailscaleOidcRedirect';
import { useRootStore } from '@/stores';
import type { AuthResponse } from '@/models/auth_response';

type ActiveAction = 'passkey' | 'tailscale' | 'tailscaleOidc' | 'linkInspect' | 'linkConfirm' | 'linkCancel' | null;
type MessageTone = 'error' | 'info';

interface TailscaleOidcLinkSession extends TailscaleOidcLinkInspectResult {
    ticket: string;
}

interface OidcLinkErrorInfo {
    code: string | null;
    status: number | null;
    processed: boolean;
}

const DIALOG_THEME_VAR_NAMES = [
    '--v-theme-primary',
    '--v-theme-on-primary',
    '--v-theme-surface',
    '--v-theme-on-surface',
    '--v-theme-error',
    '--f7-theme-color',
    '--f7-card-bg-color',
    '--f7-text-color',
    '--f7-border-color',
    '--f7-list-item-footer-text-color',
    '--ebk-on-primary-color'
] as const;

const TAILSCALE_OIDC_ERROR_MESSAGES: Readonly<Record<string, string>> = {
    session_expired: 'Tailscale OIDC 登录会话已过期或已失效，请重新点击 Tailscale OIDC 登录。',
    provider_error: 'Tailscale OIDC 身份验证未完成或已取消，请稍后重试。',
    account_unavailable: '该 Tailscale OIDC 关联的账号当前不可用或已停用，请联系管理员或使用密码登录。',
    already_bound: '该邮箱对应的已有账号已绑定其他 Tailscale OIDC 身份，请使用密码登录后在「安全设置」中核对绑定状态。',
    email_conflict: '该 Tailscale OIDC 身份对应的邮箱存在冲突，请使用密码登录后在「安全设置」中核对绑定状态。',
    registration_disabled: '当前实例未开放 Tailscale OIDC 自动创建新账号，请联系管理员或使用已有账号密码登录。',
    failed: '未完成 Tailscale OIDC 登录，请重试或使用密码登录。'
};

const LINK_INVALID_PASSWORD_MESSAGE = '密码不正确，请重试。';
const LINK_EXPIRED_MESSAGE = '关联会话已失效，请重新点击 Tailscale OIDC 登录。';
const LINK_CONFIRM_FAILED_MESSAGE = '确认关联失败，请稍后重试；也可取消后使用密码登录。';
const LINK_INSPECT_FAILED_MESSAGE = '未能读取 Tailscale OIDC 关联信息，请重新点击 Tailscale OIDC 登录，或使用密码登录。';
const LINK_CANCELLED_MESSAGE = '已取消 Tailscale OIDC 账号关联，您可以重新登录或使用密码登录。';
const LINK_CANCEL_DISMISSED_MESSAGE = '已关闭绑定确认，请稍后重试或使用密码登录。';
const FALLBACK_LOGIN_ERROR_MESSAGE = '未完成登录。请检查设备验证、身份绑定或本地应用锁；也可使用密码登录。';

function getTailscaleOidcErrorMessage(code: string | null | undefined): string {
    const normalized = code?.trim().toLowerCase() ?? '';
    return TAILSCALE_OIDC_ERROR_MESSAGES[normalized] ?? TAILSCALE_OIDC_ERROR_MESSAGES['failed']!;
}

function asRecord(value: unknown): Record<string, unknown> | null {
    return typeof value === 'object' && value !== null ? (value as Record<string, unknown>) : null;
}

function extractErrorCodeFromPayload(payload: unknown): string | null {
    const record = asRecord(payload);
    if (!record) return null;

    const nestedError = asRecord(record['error']);
    if (nestedError && typeof nestedError['code'] === 'string' && nestedError['code'].trim()) {
        return nestedError['code'].trim();
    }
    if (typeof record['code'] === 'string' && record['code'].trim()) {
        return record['code'].trim();
    }
    if (typeof record['errorCode'] === 'string' && record['errorCode'].trim()) {
        return record['errorCode'].trim();
    }
    if (typeof record['error'] === 'string' && record['error'].trim()) {
        return record['error'].trim();
    }
    return null;
}

function extractOidcLinkError(error: unknown): OidcLinkErrorInfo {
    const record = asRecord(error);
    if (!record) {
        return { code: null, status: null, processed: false };
    }

    const response = asRecord(record['response']);
    if (response) {
        const status = typeof response['status'] === 'number' ? response['status'] : null;
        return {
            code: extractErrorCodeFromPayload(response['data']),
            status,
            processed: false
        };
    }

    return {
        code: extractErrorCodeFromPayload(record),
        status: typeof record['status'] === 'number' ? record['status'] : null,
        processed: record['processed'] === true
    };
}

function isExpiredLinkError(info: OidcLinkErrorInfo): boolean {
    return info.code?.toLowerCase() === 'oidc_link_expired' || info.status === 401 || info.processed;
}

function canTeleportToBody(): boolean {
    return typeof document !== 'undefined'
        && typeof HTMLElement !== 'undefined'
        && document.body instanceof HTMLElement;
}

function hasDarkThemeClass(el: Element | null | undefined): boolean {
    const classes = el?.classList;
    if (!classes) return false;
    return classes.contains('dark') || classes.contains('theme-dark') || classes.contains('v-theme--dark');
}

function detectDarkTheme(): boolean {
    if (typeof document === 'undefined') {
        return false;
    }
    const docEl = document.documentElement;
    const explicitTheme = docEl?.getAttribute?.('data-ebk-theme');
    if (explicitTheme === 'dark') return true;
    if (explicitTheme === 'light') return false;
    if (hasDarkThemeClass(docEl) || hasDarkThemeClass(document.body)) return true;
    return Boolean(document.querySelector?.('.v-theme--dark, .theme-dark, .framework7-root.dark'));
}

function readInheritedThemeVars(sourceEl: unknown, dark: boolean): Record<string, string> {
    if (typeof window === 'undefined' || typeof window.getComputedStyle !== 'function') {
        return {};
    }
    const domSource = typeof Element !== 'undefined' && sourceEl instanceof Element ? sourceEl : null;
    const target = domSource
        ?? (typeof document !== 'undefined'
            ? (document.querySelector?.(dark ? '.v-theme--dark, .v-application' : '.v-application') ?? document.documentElement)
            : null);
    if (!target) {
        return {};
    }
    const styles = window.getComputedStyle(target);
    const vars: Record<string, string> = {};
    for (const name of DIALOG_THEME_VAR_NAMES) {
        const value = styles.getPropertyValue(name).trim();
        if (value) {
            vars[name] = value;
        }
    }
    return vars;
}

const props = defineProps<{ loginName: string; disabled?: boolean; platform?: 'desktop' | 'mobile'; desktopRequest?: string }>();
const emit = defineEmits<{ authenticated: [response: AuthResponse]; busy: [value: boolean] }>();

const root = useRootStore();
const rootEl = ref<HTMLElement | null>(null);
const methods = ref<LoginMethods>({ passkey: false, tailscale: false, tailscaleOidc: false });
const busy = ref(false);
const activeAction = ref<ActiveAction>(null);
const message = ref('');
const messageTone = ref<MessageTone>('error');
const linkSession = ref<TailscaleOidcLinkSession | null>(null);
const linkPassword = ref('');
const linkError = ref('');
const linkPasswordInput = ref<HTMLInputElement | null>(null);
const linkDialogEl = ref<HTMLElement | null>(null);
const isDialogDark = ref(false);
const dialogThemeStyle = ref<Record<string, string>>({});

let previousBodyOverflow: string | null = null;
let isEscapeListenerAttached = false;

const teleportDisabled = computed(() => !canTeleportToBody());
const isLinkModalOpen = computed(() => Boolean(linkSession.value));
const hasAuthMethods = computed(() => Boolean(methods.value.passkey || methods.value.tailscale || methods.value.tailscaleOidc));
const hasVisibleContent = computed(() => Boolean(hasAuthMethods.value || linkSession.value || activeAction.value === 'linkInspect' || message.value));
const showDistinctLinkEmail = computed(() => {
    const session = linkSession.value;
    if (!session) return false;
    return Boolean(session.email) && session.email.toLowerCase() !== session.identityLabel.toLowerCase();
});
const linkAccountPrimaryLabel = computed(() => {
    const session = linkSession.value;
    if (!session) return '';
    return session.existingDisplayName?.trim() || session.existingUsername;
});
const showDistinctExistingUsername = computed(() => {
    const session = linkSession.value;
    if (!session) return false;
    const display = session.existingDisplayName?.trim();
    return Boolean(display) && display !== session.existingUsername;
});

function setMessage(text: string, tone: MessageTone = 'error'): void {
    messageTone.value = tone;
    message.value = text;
}

function resetLinkState(): void {
    linkSession.value = null;
    linkPassword.value = '';
    linkError.value = '';
}

function setBusyState(action: ActiveAction): void {
    activeAction.value = action;
    const isBusy = action !== null;
    busy.value = isBusy;
    emit('busy', isBusy);
}

function syncLinkDialogTheme(): void {
    const dark = detectDarkTheme();
    isDialogDark.value = dark;
    dialogThemeStyle.value = readInheritedThemeVars(rootEl.value, dark);
}

function setBodyScrollLocked(locked: boolean): void {
    if (typeof document === 'undefined' || !document.body?.style) {
        return;
    }
    if (locked) {
        if (previousBodyOverflow === null) {
            previousBodyOverflow = document.body.style.overflow ?? '';
        }
        document.body.style.overflow = 'hidden';
    } else if (previousBodyOverflow !== null) {
        document.body.style.overflow = previousBodyOverflow;
        previousBodyOverflow = null;
    }
}

function handleEscapeKeydown(event: KeyboardEvent): void {
    if (event.key !== 'Escape' || !linkSession.value || busy.value) {
        return;
    }
    event.preventDefault?.();
    event.stopPropagation?.();
    void cancelTailscaleOidcLink();
}

function setEscapeKeyListener(attached: boolean): void {
    if (typeof window === 'undefined') {
        return;
    }
    if (attached && !isEscapeListenerAttached && typeof window.addEventListener === 'function') {
        window.addEventListener('keydown', handleEscapeKeydown);
        isEscapeListenerAttached = true;
    } else if (!attached && isEscapeListenerAttached && typeof window.removeEventListener === 'function') {
        window.removeEventListener('keydown', handleEscapeKeydown);
        isEscapeListenerAttached = false;
    }
}

async function focusLinkModalTarget(): Promise<void> {
    await nextTick();
    if (linkSession.value?.requiresPassword) {
        linkPasswordInput.value?.focus?.();
        return;
    }
    linkDialogEl.value?.focus?.();
}

watch(isLinkModalOpen, (open) => {
    if (open) {
        syncLinkDialogTheme();
        setBodyScrollLocked(true);
        setEscapeKeyListener(true);
        return;
    }
    setBodyScrollLocked(false);
    setEscapeKeyListener(false);
});

onUnmounted(() => {
    setBodyScrollLocked(false);
    setEscapeKeyListener(false);
});

function acceptAuthenticatedResult(result: AuthResponse): void {
    if (!result.need2FA) {
        root.completeExternalLogin(result);
    }
    emit('authenticated', result);
}

function handleLinkConfirmFailure(error: unknown): void {
    const info = extractOidcLinkError(error);
    const normalizedCode = info.code?.toLowerCase() ?? null;
    if (normalizedCode === 'invalid_password') {
        linkPassword.value = '';
        linkError.value = LINK_INVALID_PASSWORD_MESSAGE;
        void focusLinkModalTarget();
        return;
    }
    if (normalizedCode === 'password_unavailable') {
        linkPassword.value = '';
        linkError.value = '';
        if (linkSession.value) {
            linkSession.value = {
                ...linkSession.value,
                requiresPassword: false
            };
        }
        void focusLinkModalTarget();
        return;
    }
    if (isExpiredLinkError(info)) {
        resetLinkState();
        setMessage(LINK_EXPIRED_MESSAGE, 'error');
        return;
    }
    linkError.value = LINK_CONFIRM_FAILED_MESSAGE;
}

async function completeTailscaleOidcLogin(ticket: string): Promise<void> {
    setBusyState('tailscaleOidc');
    setMessage('', 'error');
    try {
        const response = await api.tailscaleOidcLoginComplete(ticket);
        if (!response.data.success || !response.data.result?.token) {
            const info = extractOidcLinkError(response.data);
            setMessage(getTailscaleOidcErrorMessage(info.code), 'error');
            return;
        }
        acceptAuthenticatedResult(response.data.result);
    } catch (error) {
        const info = extractOidcLinkError(error);
        setMessage(getTailscaleOidcErrorMessage(info.code), 'error');
    } finally {
        setBusyState(null);
    }
}

async function inspectTailscaleOidcLink(ticket: string): Promise<void> {
    setBusyState('linkInspect');
    setMessage('', 'error');
    resetLinkState();
    try {
        const response = await api.tailscaleOidcLinkInspect(ticket);
        if (!response.data.success || !response.data.result) {
            const info = extractOidcLinkError(response.data);
            setMessage(isExpiredLinkError(info) ? LINK_EXPIRED_MESSAGE : LINK_INSPECT_FAILED_MESSAGE, 'error');
            return;
        }
        syncLinkDialogTheme();
        linkSession.value = {
            ticket,
            ...response.data.result
        };
        void focusLinkModalTarget();
    } catch (error) {
        const info = extractOidcLinkError(error);
        setMessage(isExpiredLinkError(info) ? LINK_EXPIRED_MESSAGE : LINK_INSPECT_FAILED_MESSAGE, 'error');
    } finally {
        setBusyState(null);
    }
}

async function confirmTailscaleOidcLink(): Promise<void> {
    const session = linkSession.value;
    if (!session || !session.requiresPassword || busy.value) {
        return;
    }
    if (!linkPassword.value) {
        linkError.value = '请输入当前账号密码以确认关联。';
        return;
    }
    setBusyState('linkConfirm');
    linkError.value = '';
    setMessage('', 'error');
    try {
        const response = await api.tailscaleOidcLinkConfirm(session.ticket, linkPassword.value);
        if (!response.data.success || !response.data.result?.token) {
            handleLinkConfirmFailure(response.data);
            return;
        }
        const result = response.data.result;
        resetLinkState();
        acceptAuthenticatedResult(result);
    } catch (error) {
        handleLinkConfirmFailure(error);
    } finally {
        setBusyState(null);
    }
}

async function cancelTailscaleOidcLink(): Promise<void> {
    const session = linkSession.value;
    if (!session || busy.value) {
        return;
    }
    setBusyState('linkCancel');
    linkError.value = '';
    let cancelledRemotely = false;
    try {
        const response = await api.tailscaleOidcLinkCancel(session.ticket);
        cancelledRemotely = Boolean(response.data?.success);
    } catch {
        cancelledRemotely = false;
    } finally {
        resetLinkState();
        setMessage(cancelledRemotely ? LINK_CANCELLED_MESSAGE : LINK_CANCEL_DISMISSED_MESSAGE, 'info');
        setBusyState(null);
    }
}

async function loadMethods(): Promise<void> {
    try {
        const response = await api.methods();
        if (response.data.success) {
            methods.value = {
                passkey: Boolean(response.data.result.passkey),
                tailscale: Boolean(response.data.result.tailscale),
                tailscaleOidc: Boolean(response.data.result.tailscaleOidc)
            };
        }
    } catch {
        /* Password remains available when optional methods are unavailable. */
    }
}

onMounted(async () => {
    const ticket = consumeTailscaleOidcQueryParam('tailscaleOidcTicket');
    const linkTicket = consumeTailscaleOidcQueryParam('tailscaleOidcLink');
    const oidcError = consumeTailscaleOidcQueryParam('tailscaleOidcError');
    const methodsTask = loadMethods();
    if (ticket) {
        await Promise.all([methodsTask, completeTailscaleOidcLogin(ticket)]);
        return;
    }
    if (linkTicket) {
        await Promise.all([methodsTask, inspectTailscaleOidcLink(linkTicket)]);
        return;
    }
    if (oidcError) {
        setMessage(getTailscaleOidcErrorMessage(oidcError), 'error');
    }
    await methodsTask;
});

async function login(kind: 'passkey' | 'tailscale' | 'tailscaleOidc'): Promise<void> {
    if (busy.value || props.disabled) return;
    if (kind === 'passkey' && !props.loginName.trim()) {
        setMessage('请先填写用户名或邮箱。', 'error');
        return;
    }
    setBusyState(kind);
    setMessage('', 'error');
    try {
        if (kind === 'tailscaleOidc') {
            const start = await api.tailscaleOidcLoginStart(props.platform ?? 'desktop', props.desktopRequest);
            if (!start.data.success || !start.data.result?.authorizationUrl) throw new Error();
            redirectToTailscaleOidcAuthorization(start.data.result.authorizationUrl);
            return;
        }
        let response;
        if (kind === 'passkey') {
            const start = await api.loginStart(props.loginName.trim());
            if (!start.data.success) throw new Error();
            const credential = await authenticateServerPasskey(start.data.result.options);
            response = await api.loginFinish(start.data.result.requestId, credential);
        } else {
            response = await api.tailscaleLogin();
        }
        if (!response.data.success || !response.data.result.token) throw new Error();
        acceptAuthenticatedResult(response.data.result);
    } catch {
        setMessage(kind === 'tailscaleOidc' ? getTailscaleOidcErrorMessage('failed') : FALLBACK_LOGIN_ERROR_MESSAGE, 'error');
    } finally {
        setBusyState(null);
    }
}
</script>
<style scoped>
.server-login-options {
    --slo-accent: var(--f7-theme-color, rgb(var(--v-theme-primary, 198, 126, 72)));
    --slo-on-accent: var(--ebk-on-primary-color, rgb(var(--v-theme-on-primary, 255, 255, 255)));
    --slo-surface: color-mix(in srgb, currentColor 3.5%, transparent);
    --slo-surface-hover: color-mix(in srgb, currentColor 7.5%, transparent);
    --slo-border: var(--f7-border-color, color-mix(in srgb, currentColor 15%, transparent));
    --slo-border-strong: color-mix(in srgb, currentColor 24%, transparent);
    --slo-muted: var(--f7-list-item-footer-text-color, color-mix(in srgb, currentColor 66%, transparent));
    --slo-accent-soft: color-mix(in srgb, var(--slo-accent) 10%, transparent);
    --slo-accent-soft-hover: color-mix(in srgb, var(--slo-accent) 16%, transparent);
    --slo-accent-border: color-mix(in srgb, var(--slo-accent) 36%, transparent);
    --slo-danger: rgb(var(--v-theme-error, 211, 47, 47));
    --slo-danger-soft: color-mix(in srgb, var(--slo-danger) 10%, transparent);
    --slo-danger-border: color-mix(in srgb, var(--slo-danger) 30%, transparent);
    --slo-radius: 10px;
    --slo-radius-lg: 14px;
    margin: 1.125rem 0 0.5rem;
    color: inherit;
}

.slo-divider {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    margin: 0 0 0.875rem;
    font-size: 0.75rem;
    letter-spacing: 0.02em;
    color: var(--slo-muted);
}

.slo-divider::before,
.slo-divider::after {
    content: '';
    flex: 1 1 auto;
    height: 1px;
    background: var(--slo-border);
}

.slo-actions {
    display: flex;
    flex-direction: column;
    gap: 0.625rem;
}

.slo-action-btn {
    display: flex;
    align-items: center;
    gap: 0.625rem;
    width: 100%;
    min-height: 44px;
    padding: 0.625rem 0.9rem;
    box-sizing: border-box;
    background: var(--slo-surface);
    color: inherit;
    font: inherit;
    font-size: 0.875rem;
    font-weight: 500;
    line-height: 1.35;
    text-align: left;
    border: 1px solid var(--slo-border);
    border-radius: var(--slo-radius);
    cursor: pointer;
    transition: background-color 0.16s ease, border-color 0.16s ease, box-shadow 0.16s ease, transform 0.12s ease, opacity 0.16s ease;
}

.slo-action-btn:hover:not(:disabled) {
    background: var(--slo-surface-hover);
    border-color: var(--slo-border-strong);
}

.slo-action-btn:active:not(:disabled) {
    transform: translateY(0.5px);
}

.slo-action-btn--accent {
    background: var(--slo-accent-soft);
    border-color: var(--slo-accent-border);
}

.slo-action-btn--accent:hover:not(:disabled) {
    background: var(--slo-accent-soft-hover);
    border-color: var(--slo-accent);
}

.slo-action-btn--accent .slo-action-btn__icon {
    color: var(--slo-accent);
}

.slo-action-btn__icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: 0 0 auto;
    color: var(--slo-muted);
}

.slo-action-btn__label {
    flex: 1 1 auto;
    min-width: 0;
}

.slo-action-btn__chevron {
    flex: 0 0 auto;
    color: var(--slo-muted);
    opacity: 0.75;
}

.slo-hint {
    margin: 0.625rem 0 0;
    font-size: 0.78rem;
    line-height: 1.5;
    color: var(--slo-muted);
}

.slo-card {
    padding: 1.125rem;
    border: 1px solid var(--slo-border);
    border-radius: var(--slo-radius-lg);
    background: var(--slo-surface);
}

.slo-card--loading {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 0.625rem;
    padding: 1rem 1.125rem;
}

.slo-loading-text {
    font-size: 0.85rem;
    color: var(--slo-muted);
}

.slo-modal-backdrop {
    --slo-accent: var(--f7-theme-color, rgb(var(--v-theme-primary, 198, 126, 72)));
    --slo-on-accent: var(--ebk-on-primary-color, rgb(var(--v-theme-on-primary, 255, 255, 255)));
    --slo-dialog-bg: var(--f7-card-bg-color, rgb(var(--v-theme-surface, 255, 255, 255)));
    --slo-dialog-fg: var(--f7-text-color, rgb(var(--v-theme-on-surface, 34, 30, 27)));
    --slo-dialog-muted: var(--f7-list-item-footer-text-color, color-mix(in srgb, var(--slo-dialog-fg) 66%, transparent));
    --slo-dialog-panel-bg: color-mix(in srgb, var(--slo-dialog-fg) 4%, var(--slo-dialog-bg));
    --slo-dialog-input-bg: color-mix(in srgb, var(--slo-dialog-fg) 2%, var(--slo-dialog-bg));
    --slo-dialog-hover: color-mix(in srgb, var(--slo-dialog-fg) 7%, var(--slo-dialog-bg));
    --slo-dialog-border: var(--f7-border-color, color-mix(in srgb, var(--slo-dialog-fg) 14%, transparent));
    --slo-dialog-border-strong: color-mix(in srgb, var(--slo-dialog-fg) 24%, transparent);
    --slo-accent-soft: color-mix(in srgb, var(--slo-accent) 12%, transparent);
    --slo-accent-border: color-mix(in srgb, var(--slo-accent) 36%, transparent);
    --slo-danger: rgb(var(--v-theme-error, 211, 47, 47));
    --slo-danger-soft: color-mix(in srgb, var(--slo-danger) 10%, transparent);
    --slo-danger-border: color-mix(in srgb, var(--slo-danger) 30%, transparent);
    --slo-radius: 10px;
    --slo-radius-lg: 16px;
    position: fixed;
    inset: 0;
    z-index: 14000;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 1rem;
    box-sizing: border-box;
    overflow-y: auto;
    overscroll-behavior: contain;
    background: rgba(18, 15, 12, 0.48);
    backdrop-filter: blur(8px);
    -webkit-backdrop-filter: blur(8px);
    color: var(--slo-dialog-fg);
}

.slo-modal-backdrop--dark {
    --slo-dialog-bg: var(--f7-card-bg-color, rgb(var(--v-theme-surface, 28, 25, 23)));
    --slo-dialog-fg: var(--f7-text-color, rgb(var(--v-theme-on-surface, 244, 240, 235)));
    --slo-dialog-muted: var(--f7-list-item-footer-text-color, color-mix(in srgb, var(--slo-dialog-fg) 70%, transparent));
    --slo-dialog-panel-bg: color-mix(in srgb, var(--slo-dialog-fg) 6%, var(--slo-dialog-bg));
    --slo-dialog-input-bg: color-mix(in srgb, #000000 22%, var(--slo-dialog-bg));
    --slo-dialog-hover: color-mix(in srgb, var(--slo-dialog-fg) 10%, var(--slo-dialog-bg));
    --slo-dialog-border: var(--f7-border-color, rgba(255, 255, 255, 0.14));
    --slo-dialog-border-strong: rgba(255, 255, 255, 0.24);
    --slo-accent-soft: color-mix(in srgb, var(--slo-accent) 18%, transparent);
    --slo-accent-border: color-mix(in srgb, var(--slo-accent) 44%, transparent);
    background: rgba(6, 5, 4, 0.72);
    backdrop-filter: blur(10px);
    -webkit-backdrop-filter: blur(10px);
}

.slo-modal {
    position: relative;
    width: 100%;
    max-width: 440px;
    max-height: calc(100dvh - 2rem);
    overflow-y: auto;
    padding: 1.375rem;
    box-sizing: border-box;
    border-radius: var(--slo-radius-lg);
    background: var(--slo-dialog-bg);
    color: var(--slo-dialog-fg);
    border: 1px solid var(--slo-dialog-border);
    box-shadow: 0 24px 56px -14px rgba(15, 12, 10, 0.34), 0 0 0 1px var(--slo-dialog-border);
    outline: none;
    animation: slo-modal-in 0.18s cubic-bezier(0.16, 1, 0.3, 1);
}

.slo-modal-backdrop--dark .slo-modal {
    box-shadow: 0 28px 64px -12px rgba(0, 0, 0, 0.72), 0 0 0 1px rgba(255, 255, 255, 0.08);
}

.slo-modal__header {
    display: flex;
    align-items: flex-start;
    gap: 0.75rem;
    margin-bottom: 1rem;
}

.slo-modal__badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: 0 0 auto;
    width: 38px;
    height: 38px;
    border-radius: 11px;
    background: var(--slo-accent-soft);
    color: var(--slo-accent);
    border: 1px solid var(--slo-accent-border);
}

.slo-modal__heading {
    min-width: 0;
    flex: 1 1 auto;
}

.slo-modal__title {
    margin: 0;
    font-size: 1.05rem;
    font-weight: 600;
    line-height: 1.35;
    color: var(--slo-dialog-fg);
}

.slo-modal__subtitle {
    margin: 0.2rem 0 0;
    font-size: 0.8125rem;
    line-height: 1.45;
    color: var(--slo-dialog-muted);
}

.slo-modal__close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: 0 0 auto;
    width: 32px;
    height: 32px;
    margin: -0.2rem -0.25rem 0 0;
    padding: 0;
    border: 1px solid transparent;
    border-radius: 8px;
    background: transparent;
    color: var(--slo-dialog-muted);
    cursor: pointer;
    transition: background-color 0.16s ease, color 0.16s ease, border-color 0.16s ease, opacity 0.16s ease;
}

.slo-modal__close:hover:not(:disabled) {
    background: var(--slo-dialog-hover);
    color: var(--slo-dialog-fg);
}

.slo-modal__close:focus-visible {
    outline: none;
    border-color: var(--slo-accent);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--slo-accent) 28%, transparent);
}

.slo-summary {
    margin: 0 0 0.95rem;
    padding: 0.8rem 0.9rem;
    border-radius: var(--slo-radius);
    background: var(--slo-dialog-panel-bg);
    border: 1px solid var(--slo-dialog-border);
    display: flex;
    flex-direction: column;
    gap: 0.65rem;
}

.slo-summary__row {
    display: flex;
    flex-direction: column;
    gap: 0.2rem;
}

.slo-summary__row + .slo-summary__row {
    padding-top: 0.65rem;
    border-top: 1px solid var(--slo-dialog-border);
}

.slo-summary__label {
    font-size: 0.72rem;
    font-weight: 500;
    color: var(--slo-dialog-muted);
}

.slo-summary__value {
    margin: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.35rem 0.5rem;
    font-size: 0.875rem;
    line-height: 1.4;
    color: var(--slo-dialog-fg);
    overflow-wrap: anywhere;
}

.slo-summary__primary {
    font-weight: 600;
}

.slo-summary__meta {
    font-size: 0.8rem;
    color: var(--slo-dialog-muted);
}

.slo-summary__tag {
    display: inline-flex;
    align-items: center;
    padding: 0.1rem 0.45rem;
    border-radius: 999px;
    font-size: 0.75rem;
    color: var(--slo-dialog-muted);
    background: var(--slo-dialog-hover);
    border: 1px solid var(--slo-dialog-border);
}

.slo-modal__desc {
    margin: 0 0 0.9rem;
    font-size: 0.825rem;
    line-height: 1.55;
    color: var(--slo-dialog-muted);
}

.slo-field {
    margin-bottom: 0.95rem;
}

.slo-field__label {
    display: block;
    margin-bottom: 0.4rem;
    font-size: 0.8rem;
    font-weight: 500;
    color: var(--slo-dialog-fg);
}

.slo-field__input {
    display: block;
    width: 100%;
    min-height: 42px;
    padding: 0.55rem 0.75rem;
    box-sizing: border-box;
    background: var(--slo-dialog-input-bg);
    color: var(--slo-dialog-fg);
    font: inherit;
    font-size: 0.9rem;
    border: 1px solid var(--slo-dialog-border-strong);
    border-radius: var(--slo-radius);
    transition: border-color 0.16s ease, box-shadow 0.16s ease;
}

.slo-field__input::placeholder {
    color: var(--slo-dialog-muted);
    opacity: 0.85;
}

.slo-field__input:hover:not(:disabled) {
    border-color: color-mix(in srgb, var(--slo-dialog-fg) 42%, transparent);
}

.slo-field__input:focus-visible {
    outline: none;
    border-color: var(--slo-accent);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--slo-accent) 24%, transparent);
}

.slo-field__input--error {
    border-color: var(--slo-danger);
}

.slo-field__input--error:focus-visible {
    border-color: var(--slo-danger);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--slo-danger) 24%, transparent);
}

.slo-field__error {
    margin: 0.4rem 0 0;
    font-size: 0.8rem;
    line-height: 1.45;
    color: var(--slo-danger);
}

.slo-notice {
    display: flex;
    align-items: flex-start;
    gap: 0.5rem;
    padding: 0.75rem 0.875rem;
    margin-bottom: 0.95rem;
    border-radius: var(--slo-radius);
    background: var(--slo-accent-soft);
    border: 1px solid var(--slo-accent-border);
    color: var(--slo-dialog-fg);
}

.slo-notice__icon {
    flex: 0 0 auto;
    margin-top: 0.125rem;
    color: var(--slo-accent);
}

.slo-notice__text {
    margin: 0;
    font-size: 0.825rem;
    line-height: 1.55;
}

.slo-modal__actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.625rem;
}

.slo-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 0.5rem;
    min-height: 42px;
    padding: 0.55rem 1rem;
    box-sizing: border-box;
    font: inherit;
    font-size: 0.875rem;
    font-weight: 500;
    border-radius: var(--slo-radius);
    cursor: pointer;
    transition: background-color 0.16s ease, border-color 0.16s ease, box-shadow 0.16s ease, opacity 0.16s ease;
}

.slo-btn--primary {
    flex: 1 1 160px;
    background: var(--slo-accent);
    color: var(--slo-on-accent);
    border: 1px solid transparent;
}

.slo-btn--primary:hover:not(:disabled) {
    filter: brightness(1.06);
}

.slo-btn--ghost {
    flex: 0 1 auto;
    min-width: 88px;
    background: transparent;
    color: var(--slo-dialog-fg);
    border: 1px solid var(--slo-dialog-border-strong);
}

.slo-btn--ghost:hover:not(:disabled) {
    background: var(--slo-dialog-hover);
}

.slo-btn--full {
    width: 100%;
}

.slo-action-btn:disabled,
.slo-btn:disabled,
.slo-modal__close:disabled,
.slo-field__input:disabled {
    opacity: 0.5;
    cursor: not-allowed;
}

.slo-action-btn:focus-visible,
.slo-btn:focus-visible {
    outline: none;
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--slo-accent) 28%, transparent);
    border-color: var(--slo-accent);
}

.slo-banner {
    display: flex;
    align-items: flex-start;
    gap: 0.5rem;
    margin-top: 0.75rem;
    padding: 0.65rem 0.8rem;
    border-radius: var(--slo-radius);
    font-size: 0.8rem;
    line-height: 1.5;
}

.slo-banner--error {
    background: var(--slo-danger-soft);
    border: 1px solid var(--slo-danger-border);
}

.slo-banner--error .slo-banner__icon {
    color: var(--slo-danger);
}

.slo-banner--info {
    background: var(--slo-accent-soft);
    border: 1px solid var(--slo-accent-border);
}

.slo-banner--info .slo-banner__icon {
    color: var(--slo-accent);
}

.slo-banner__icon {
    flex: 0 0 auto;
    margin-top: 0.125rem;
}

.slo-banner__text {
    min-width: 0;
    overflow-wrap: anywhere;
}

.slo-spinner {
    display: inline-block;
    flex: 0 0 auto;
    width: 15px;
    height: 15px;
    border-radius: 50%;
    border: 2px solid color-mix(in srgb, currentColor 25%, transparent);
    border-top-color: currentColor;
    animation: slo-spin 0.75s linear infinite;
}

.slo-spinner--accent {
    border-color: color-mix(in srgb, var(--slo-accent) 25%, transparent);
    border-top-color: var(--slo-accent);
}

.slo-spinner--on-accent {
    border-color: color-mix(in srgb, var(--slo-on-accent) 30%, transparent);
    border-top-color: var(--slo-on-accent);
}

@keyframes slo-spin {
    to {
        transform: rotate(360deg);
    }
}

@keyframes slo-modal-in {
    from {
        opacity: 0;
        transform: translateY(8px) scale(0.985);
    }
    to {
        opacity: 1;
        transform: translateY(0) scale(1);
    }
}

@media (max-width: 480px) {
    .slo-modal {
        padding: 1.125rem;
    }
}

@media (prefers-reduced-motion: reduce) {
    .slo-modal {
        animation: none;
    }
}
</style>
