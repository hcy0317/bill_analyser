import type { AuthResponse } from '@/models/auth_response';

export function desktopAuthorizationTarget(value: unknown) {
    return typeof value === 'string' && /^[\w-]{43}$/.test(value)
        ? { path: '/desktop-authorize', query: { request: value } } : '/';
}

export function validateExternalLogin(value: unknown, locked: boolean, unlocked: boolean, username: string | null): asserts value is AuthResponse {
    const result = value as Partial<AuthResponse> | null;
    if (!result || typeof result.token !== 'string' || !result.token || typeof result.refreshToken !== 'string' || !result.refreshToken || result.need2FA !== false || !result.user?.username) {
        throw new Error('登录响应无效，请重新授权');
    }
    if (locked && (!unlocked || username !== result.user.username)) {
        throw new Error('请先解锁当前账户；切换账户请先正常退出登录');
    }
}
