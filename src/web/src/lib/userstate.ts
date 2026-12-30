import axios from 'axios';

import type { ApplicationLockState, WebAuthnConfig } from '@/core/setting.ts';
import type { UserBasicInfo } from '@/models/user.ts';
import { normalizeUserBasicInfo } from '@/models/user.ts';
import type { TransactionDraft } from '@/models/transaction.ts';

import { isString, isObject } from './common.ts';
import { isEnableApplicationLock } from './settings.ts';
import logger from './logger.ts';
import {
    appLockStateSessionStorageKey,
    clearAxiosAuthorizationHeader,
    discardLegacyPlaintextRefreshCredential,
    encryptedRefreshTokenSessionStorageKey,
    encryptedTokenSessionStorageKey,
    getAppLockSecret,
    getDecryptedCredentialOrNull,
    getDecryptedToken,
    getEncryptedToken,
    refreshTokenLocalStorageKey,
    refreshTokenSessionStorageKey,
    restoreUnlockedCredentials,
    tokenLocalStorageKey,
    tokenSessionStorageKey
} from './userstate/credentials.ts';

const webauthnConfigLocalStorageKey: string = 'ebk_user_webauthn_config';
const userInfoLocalStorageKey: string = 'ebk_user_info';
const transactionDraftLocalStorageKey: string = 'ebk_user_draft_transaction';
const unconfirmedWritesLocalStoragePrefix: string = 'ebk_unconfirmed_writes:';

/** 中文说明：判断当前会话是否存在 access token。 */
export function isUserLogined(): boolean {
    return !!localStorage.getItem(tokenLocalStorageKey);
}

/** 中文说明：判断应用锁是否已解锁并可读取明文 token。 */
export function isUserUnlocked(): boolean {
    if (!isUserLogined()) {
        return false;
    }

    if (!isEnableApplicationLock()) {
        return true;
    }

    return !!sessionStorage.getItem(appLockStateSessionStorageKey) && !!sessionStorage.getItem(tokenSessionStorageKey);
}

/** 中文说明：判断本地是否保存了应用锁状态。 */
export function hasUserAppLockState(): boolean {
    return !!getUserAppLockState();
}

/** 中文说明：读取当前应用锁状态，缺失或解析失败时返回 null。 */
export function getUserAppLockState(): ApplicationLockState | null {
    const data = sessionStorage.getItem(appLockStateSessionStorageKey);

    if (!data) {
        return null;
    }

    const appLockState = JSON.parse(data);

    if (!appLockState || !appLockState.username || !appLockState.secret) {
        return null;
    }

    return appLockState as ApplicationLockState;
}

/** 中文说明：用 WebAuthn 认证结果恢复应用锁状态，并解密当前 access/refresh token。 */
export function unlockTokenByWebAuthn(credentialId: string, userName: string, userSecret: string): void {
    const webauthnConfigData = localStorage.getItem(webauthnConfigLocalStorageKey);

    if (!webauthnConfigData) {
        throw new Error('WebAuthn credential is not set');
    }

    const webauthnConfig = JSON.parse(webauthnConfigData) as WebAuthnConfig;

    if (webauthnConfig.credentialId !== credentialId) {
        throw new Error('WebAuthn credential is invalid');
    }

    const encryptedToken = localStorage.getItem(tokenLocalStorageKey);

    if (!encryptedToken) {
        throw new Error('No token in local storage');
    }

    const appLockState: ApplicationLockState = {
        username: userName,
        secret: userSecret
    };
    restoreUnlockedCredentials(encryptedToken, appLockState);
}

/** 中文说明：用 PIN 码恢复应用锁状态，并解密当前 access/refresh token。 */
export function unlockTokenByPinCode(userName: string, pinCode: string): void {
    const encryptedToken = localStorage.getItem(tokenLocalStorageKey);

    if (!encryptedToken) {
        throw new Error('No token in local storage');
    }

    const appLockState: ApplicationLockState = {
        username: userName,
        secret: getAppLockSecret(pinCode)
    };
    restoreUnlockedCredentials(encryptedToken, appLockState);
}

/** 中文说明：启用应用锁时重新加密当前 access/refresh token，并保存锁定状态。 */
export function encryptToken(userName: string, pinCode: string): void {
    const token = localStorage.getItem(tokenLocalStorageKey);

    if (!token) {
        throw new Error('No token in local storage');
    }

    const appLockState: ApplicationLockState = {
        username: userName,
        secret: getAppLockSecret(pinCode)
    };
    const encryptedToken = getEncryptedToken(token, appLockState);
    const refreshToken = localStorage.getItem(refreshTokenLocalStorageKey);

    sessionStorage.setItem(appLockStateSessionStorageKey, JSON.stringify(appLockState));
    sessionStorage.setItem(encryptedTokenSessionStorageKey, encryptedToken);
    sessionStorage.setItem(tokenSessionStorageKey, token);
    localStorage.setItem(tokenLocalStorageKey, encryptedToken);

    if (refreshToken) {
        const encryptedRefreshToken = getEncryptedToken(refreshToken, appLockState);
        sessionStorage.setItem(encryptedRefreshTokenSessionStorageKey, encryptedRefreshToken);
        sessionStorage.setItem(refreshTokenSessionStorageKey, refreshToken);
        localStorage.setItem(refreshTokenLocalStorageKey, encryptedRefreshToken);
    } else {
        sessionStorage.removeItem(encryptedRefreshTokenSessionStorageKey);
        sessionStorage.removeItem(refreshTokenSessionStorageKey);
    }
}

/** 中文说明：根据内存中的应用锁密钥解密 token，并把明文 token 恢复到当前会话状态。 */
export function decryptToken(): void {
    const token = sessionStorage.getItem(tokenSessionStorageKey);
    const refreshToken = sessionStorage.getItem(refreshTokenSessionStorageKey);

    if (!token) {
        throw new Error('No token in session storage');
    }

    localStorage.setItem(tokenLocalStorageKey, token);
    if (refreshToken) {
        localStorage.setItem(refreshTokenLocalStorageKey, refreshToken);
    } else {
        localStorage.removeItem(refreshTokenLocalStorageKey);
    }
    sessionStorage.removeItem(tokenSessionStorageKey);
    sessionStorage.removeItem(encryptedTokenSessionStorageKey);
    sessionStorage.removeItem(refreshTokenSessionStorageKey);
    sessionStorage.removeItem(encryptedRefreshTokenSessionStorageKey);
    sessionStorage.removeItem(appLockStateSessionStorageKey);
}

/** 中文说明：校验 PIN 是否能解开当前应用锁，用于本地解锁前的快速验证。 */
export function isCorrectPinCode(pinCode: string): boolean {
    const secret = getAppLockSecret(pinCode);
    const appLockState = getUserAppLockState();

    if (!appLockState) {
        return false;
    }

    return appLockState && secret === appLockState.secret;
}

/** 中文说明：读取当前 access token，应用锁启用时只在解锁后返回明文。 */
export function getCurrentToken(): string | null {
    const enableAppLock = isEnableApplicationLock();

    if (enableAppLock) {
        const appLockState = getUserAppLockState();
        const usedEncryptedToken = sessionStorage.getItem(encryptedTokenSessionStorageKey);
        const currentEncryptedToken = localStorage.getItem(tokenLocalStorageKey);
        const sessionToken = sessionStorage.getItem(tokenSessionStorageKey);

        logger.debug(`[getCurrentToken] AppLock mode: hasSessionEnc=${!!usedEncryptedToken}, hasLocalEnc=${!!currentEncryptedToken}, hasSessionPlain=${!!sessionToken}`);

        if (!appLockState) {
            discardLegacyPlaintextRefreshCredential();
            logger.debug('[getCurrentToken] App lock is active but the current session is locked');
            return null;
        }

        if (!usedEncryptedToken || !currentEncryptedToken) {
            // 兜底：如果应用锁已启用，但当前没有 session key，
            // 则检查 localStorage 中的 token 是否其实是明文 token（未加密）。
            // 这种情况可能发生在刚登录并强制将 settings 中的 applicationLock 设为 false 时，
            // 但 settings store 尚未更新，或者 isEnableApplicationLock() 读到了过期数据。
            // 也可能是因为当时还没有锁状态，所以保存的是明文 token。

            if (currentEncryptedToken) {
                // 改进后的启发式判断：如果它看起来像 JWT（以 eyJ 开头），那基本可以确定是明文 token。
                if (currentEncryptedToken.startsWith('eyJ')) {
                    logger.debug(`[getCurrentToken] Fallback: Returning JWT from localStorage (length=${currentEncryptedToken.length})`);
                    return currentEncryptedToken;
                }

                // 如果它看起来不像 JWT，那它可能是加密后的，也可能只是另一种格式。
                // 但直接返回 null 一定会失败（Missing Header）。
                // 返回原值至少还有成功机会（比如它是明文但不是 JWT，或者后端能处理这种格式）。
                logger.warn(`[getCurrentToken] Fallback: Returning non-JWT token from localStorage. AppLock=${enableAppLock}`);
                return currentEncryptedToken;
            }

            logger.error(`[getCurrentToken] CRITICAL: No token in localStorage! AppLock=${enableAppLock}`);
            return null;
        }

        if (usedEncryptedToken === currentEncryptedToken) {
            if (sessionToken) {
                logger.debug(`[getCurrentToken] Returning cached decrypted token from sessionStorage (length=${sessionToken.length})`);
                return sessionToken;
            } else {
                logger.warn('[getCurrentToken] Encrypted tokens match but no plain token in sessionStorage!');
            }
        }

        // 重新解密 token
        logger.debug('[getCurrentToken] Encrypted token changed, re-decrypting...');

        const token = getDecryptedToken(currentEncryptedToken, appLockState);

        sessionStorage.setItem(encryptedTokenSessionStorageKey, currentEncryptedToken);
        sessionStorage.setItem(tokenSessionStorageKey, token);

        logger.debug(`[getCurrentToken] Token re-decrypted successfully (length=${token.length})`);
        return token;
    } else {
        const token = localStorage.getItem(tokenLocalStorageKey);
        if (!token) {
            logger.debug('[getCurrentToken] No token in localStorage (normal mode)');
        } else {
            logger.debug(`[getCurrentToken] Normal mode: Returning token from localStorage (length=${token.length})`);
        }
        return token;
    }
}

/** 中文说明：更新当前 access token，并在应用锁启用时同步写入加密缓存。 */
export function updateCurrentToken(token: string): void {
    if (!isString(token)) {
        logger.error(`[updateCurrentToken] Token is not a string: ${typeof token}`);
        return;
    }

    const enableAppLock = isEnableApplicationLock();
    const hasLockState = hasUserAppLockState();
    logger.debug(`[updateCurrentToken] Storing token: length=${token.length}, AppLock=${enableAppLock}, HasLockState=${hasLockState}`);

    if (enableAppLock && hasLockState) {
        const appLockState = getUserAppLockState();
        const encryptedToken = getEncryptedToken(token, appLockState as ApplicationLockState);

        sessionStorage.setItem(encryptedTokenSessionStorageKey, encryptedToken);
        sessionStorage.setItem(tokenSessionStorageKey, token);
        localStorage.setItem(tokenLocalStorageKey, encryptedToken);
        logger.debug('[updateCurrentToken] Token encrypted and stored in localStorage + sessionStorage');
    } else {
        localStorage.setItem(tokenLocalStorageKey, token);
        logger.debug('[updateCurrentToken] Plain token stored in localStorage');
    }

    // 验证存储成功
    const stored = localStorage.getItem(tokenLocalStorageKey);
    if (!stored) {
        logger.error('[updateCurrentToken] CRITICAL: Token not found in localStorage after storage!');
    } else {
        logger.debug(`[updateCurrentToken] Verification: token stored successfully, length=${stored.length}`);

        // 关键修复：同步更新axios.defaults.headers.common
        // 这确保浏览器的CORS预检能识别Authorization头
        axios.defaults.headers.common['Authorization'] = `Bearer ${token}`;
        logger.debug('[updateCurrentToken] Updated axios.defaults.headers.common with new token');
    }
}

/** 中文说明：读取当前 refresh token，供 refresh 流程和会话恢复使用。 */
export function getCurrentRefreshToken(): string | null {
    if (!isEnableApplicationLock()) {
        return localStorage.getItem(refreshTokenLocalStorageKey);
    }

    const appLockState = getUserAppLockState();
    const currentEncryptedRefreshToken = localStorage.getItem(refreshTokenLocalStorageKey);

    if (!appLockState || !currentEncryptedRefreshToken) {
        return null;
    }

    const usedEncryptedRefreshToken = sessionStorage.getItem(encryptedRefreshTokenSessionStorageKey);
    const sessionRefreshToken = sessionStorage.getItem(refreshTokenSessionStorageKey);

    if (usedEncryptedRefreshToken === currentEncryptedRefreshToken && sessionRefreshToken) {
        return sessionRefreshToken;
    }

    const refreshToken = getDecryptedCredentialOrNull(currentEncryptedRefreshToken, appLockState);

    if (!refreshToken) {
        sessionStorage.removeItem(encryptedRefreshTokenSessionStorageKey);
        sessionStorage.removeItem(refreshTokenSessionStorageKey);
        return null;
    }

    sessionStorage.setItem(encryptedRefreshTokenSessionStorageKey, currentEncryptedRefreshToken);
    sessionStorage.setItem(refreshTokenSessionStorageKey, refreshToken);
    return refreshToken;
}

/** 中文说明：更新当前 refresh token，并在应用锁启用时同步写入加密缓存。 */
export function updateCurrentRefreshToken(refreshToken: string): void {
    if (!isString(refreshToken)) {
        return;
    }

    if (isEnableApplicationLock()) {
        const appLockState = getUserAppLockState();

        if (!appLockState) {
            logger.warn('[updateCurrentRefreshToken] App lock is active without an unlocked credential state');
            return;
        }

        const encryptedRefreshToken = getEncryptedToken(refreshToken, appLockState);
        localStorage.setItem(refreshTokenLocalStorageKey, encryptedRefreshToken);
        sessionStorage.setItem(encryptedRefreshTokenSessionStorageKey, encryptedRefreshToken);
        sessionStorage.setItem(refreshTokenSessionStorageKey, refreshToken);
        return;
    }

    localStorage.setItem(refreshTokenLocalStorageKey, refreshToken);
    sessionStorage.removeItem(encryptedRefreshTokenSessionStorageKey);
    sessionStorage.removeItem(refreshTokenSessionStorageKey);
}

/** 中文说明：判断当前用户是否已保存 WebAuthn 凭据配置。 */
export function hasWebAuthnConfig(): boolean {
    return !!getWebAuthnCredentialId();
}

/** 中文说明：读取当前用户 WebAuthn credentialId，供解锁时发起断言。 */
export function getWebAuthnCredentialId(): string | undefined {
    const webauthnConfigData = localStorage.getItem(webauthnConfigLocalStorageKey);

    if (!webauthnConfigData) {
        return undefined;
    }

    const webauthnConfig = JSON.parse(webauthnConfigData) as WebAuthnConfig;

    return webauthnConfig.credentialId;
}

/** 中文说明：保存当前用户 WebAuthn credentialId，供下次应用锁解锁时定位凭据。 */
export function saveWebAuthnConfig(credentialId: string): void {
    const webAuthnConfig: WebAuthnConfig = {
        credentialId: credentialId
    };

    localStorage.setItem(webauthnConfigLocalStorageKey, JSON.stringify(webAuthnConfig));
}

/** 中文说明：清理当前用户 WebAuthn 凭据配置。 */
export function clearWebAuthnConfig(): void {
    localStorage.removeItem(webauthnConfigLocalStorageKey);
}

/** 中文说明：读取本地缓存的当前用户 basic info。 */
export function getCurrentUserInfo(): UserBasicInfo | null {
    const data = localStorage.getItem(userInfoLocalStorageKey);

    if (!data) {
        logger.debug('[getCurrentUserInfo] 用户信息不存在于localStorage');
        return null;
    }

    // 🆕 记录原始localStorage数据，验证fiscalYearStart的来源
    logger.debug(`[getCurrentUserInfo] 原始localStorage数据: ${data.substring(0, 200)}...`);

    const userInfo = normalizeUserBasicInfo(JSON.parse(data) as UserBasicInfo);

    // 🆕 验证所有关键字段是否存在
    logger.debug('[getCurrentUserInfo] 解析后的用户信息:');
    logger.debug(`  - id: ${userInfo.id} (类型: ${typeof userInfo.id})`);
    logger.debug(`  - username: ${userInfo.username}`);
    logger.debug(`  - fiscalYearStart: ${userInfo.fiscalYearStart} (0x${userInfo.fiscalYearStart?.toString(16)}) (类型: ${typeof userInfo.fiscalYearStart})`);

    if (userInfo.fiscalYearStart) {
        const month = userInfo.fiscalYearStart >> 8;
        const day = userInfo.fiscalYearStart & 0xff;
        logger.debug(`  - 财年开始日期解码: ${month}月${day}日`);

        // fiscalYearStart 应为 month << 8 | day 的复合值；仅对明显异常值保留告警
        if (userInfo.fiscalYearStart === 1) {
            logger.warn(`[getCurrentUserInfo] ⚠️ fiscalYearStart=1异常！应该是复合值如513(0x201=2月1日)，可能是登录API未正确返回`);
        }
    } else {
        logger.warn(`[getCurrentUserInfo] ⚠️ fiscalYearStart字段不存在或为falsy值`);
    }

    return userInfo;
}

/** 中文说明：持久化当前用户 basic info，保持登录态恢复和全局用户偏好读取一致。 */
export function updateCurrentUserInfo(user: UserBasicInfo): void {
    if (isObject(user)) {
        localStorage.setItem(userInfoLocalStorageKey, JSON.stringify(normalizeUserBasicInfo(user)));
    }
}

/** 中文说明：清理本地缓存的当前用户 basic info。 */
export function clearCurrentUserInfo(): void {
    localStorage.removeItem(userInfoLocalStorageKey);
}

/** 中文说明：读取本地保存的手工交易草稿。 */
export function getUserTransactionDraft(): TransactionDraft | null {
    let data = localStorage.getItem(transactionDraftLocalStorageKey);

    if (!data) {
        return null;
    }

    if (isEnableApplicationLock()) {
        const appLockState = getUserAppLockState();

        if (!appLockState) {
            return null;
        }

        data = getDecryptedToken(data, appLockState);
    }

    return JSON.parse(data) as TransactionDraft;
}

/** 中文说明：持久化用户手工交易草稿，避免页面切换或刷新后丢失未保存录入。 */
export function updateUserTransactionDraft(transaction?: TransactionDraft | null): void {
    if (!isObject(transaction)) {
        return;
    }

    let data = JSON.stringify(transaction);

    if (isEnableApplicationLock()) {
        const appLockState = getUserAppLockState();

        if (!appLockState) {
            return;
        }

        data = getEncryptedToken(data, appLockState);
    }

    localStorage.setItem(transactionDraftLocalStorageKey, data);
}

/** 中文说明：清理本地保存的手工交易草稿。 */
export function clearUserTransactionDraft(): void {
    localStorage.removeItem(transactionDraftLocalStorageKey);
}

/** 中文说明：清理当前 session access token，保留 refresh token 和用户信息。 */
export function clearCurrentSessionToken(): void {
    sessionStorage.removeItem(tokenSessionStorageKey);
    sessionStorage.removeItem(encryptedTokenSessionStorageKey);
    sessionStorage.removeItem(refreshTokenSessionStorageKey);
    sessionStorage.removeItem(encryptedRefreshTokenSessionStorageKey);
    sessionStorage.removeItem(appLockStateSessionStorageKey);
    clearAxiosAuthorizationHeader();
}

/** 中文说明：清理当前 token、refresh token 和用户信息，并按需要同步清除应用锁状态。 */
export function clearCurrentTokenAndUserInfo(clearAppLockState: boolean): void {
    logger.debug(`[clearCurrentTokenAndUserInfo] 开始清理: clearAppLockState=${clearAppLockState}`);

    if (clearAppLockState) {
        logger.debug('[clearCurrentTokenAndUserInfo] 清理AppLock状态');
        sessionStorage.removeItem(appLockStateSessionStorageKey);
    }

    logger.debug('[clearCurrentTokenAndUserInfo] 清理sessionStorage token');
    sessionStorage.removeItem(tokenSessionStorageKey);
    sessionStorage.removeItem(encryptedTokenSessionStorageKey);
    sessionStorage.removeItem(refreshTokenSessionStorageKey);
    sessionStorage.removeItem(encryptedRefreshTokenSessionStorageKey);

    logger.debug('[clearCurrentTokenAndUserInfo] 清理localStorage token');
    localStorage.removeItem(tokenLocalStorageKey);
    localStorage.removeItem(refreshTokenLocalStorageKey);

    logger.debug('[clearCurrentTokenAndUserInfo] 清理用户草稿');
    clearUserTransactionDraft();

    try {
        const rawUserInfo = localStorage.getItem(userInfoLocalStorageKey);
        if (rawUserInfo) {
            const parsed = JSON.parse(rawUserInfo) as { username?: unknown; id?: unknown } | null;
            if (parsed && typeof parsed.username === 'string' && parsed.username) {
                localStorage.removeItem(unconfirmedWritesLocalStoragePrefix + 'user:' + parsed.username);
            }
            if (parsed && (typeof parsed.id === 'string' || typeof parsed.id === 'number') && String(parsed.id)) {
                localStorage.removeItem(unconfirmedWritesLocalStoragePrefix + 'id:' + String(parsed.id));
            }
        }
    } catch {
        // Ignore malformed user info while clearing session state.
    }
    if (typeof window !== 'undefined' && typeof window.dispatchEvent === 'function') {
        window.dispatchEvent(new Event('bill-write-recovery'));
    }

    logger.debug('[clearCurrentTokenAndUserInfo] 清理用户信息');
    clearCurrentUserInfo();

    // 关键修复：清除axios.defaults.headers.common中的Authorization
    logger.debug('[clearCurrentTokenAndUserInfo] 清理axios Authorization头');
    clearAxiosAuthorizationHeader();

    // 验证清理结果
    const tokenStillExists = localStorage.getItem(tokenLocalStorageKey);
    const axiosAuthStillExists = axios.defaults.headers.common['Authorization'];

    if (tokenStillExists || axiosAuthStillExists) {
        logger.error('[clearCurrentTokenAndUserInfo] ❌ 清理失败！', {
            tokenStillExists: !!tokenStillExists,
            axiosAuthStillExists: !!axiosAuthStillExists
        });
    } else {
        logger.debug('[clearCurrentTokenAndUserInfo] 所有token和用户信息已清理');
    }
}
