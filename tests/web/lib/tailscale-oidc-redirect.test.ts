import { afterEach, describe, expect, jest, test } from '@jest/globals';
import {
    consumeTailscaleOidcQueryParam,
    isAllowedTailscaleOidcAuthorizationUrl,
    redirectToTailscaleOidcAuthorization
} from '../../../src/web/src/lib/tailscaleOidcRedirect';

const originalWindow = globalThis.window;

afterEach(() => {
    Object.defineProperty(globalThis, 'window', {
        configurable: true,
        value: originalWindow,
        writable: true
    });
});

function setMockWindow(value: Record<string, unknown>): void {
    Object.defineProperty(globalThis, 'window', {
        configurable: true,
        value,
        writable: true
    });
}

describe('tailscaleOidcRedirect', () => {
    test('consumeTailscaleOidcQueryParam returns null when location or search is absent', () => {
        setMockWindow({});
        expect(consumeTailscaleOidcQueryParam('tailscaleOidcTicket')).toBeNull();

        setMockWindow({ location: { pathname: '/desktop.html', search: '', hash: '#/login' } });
        expect(consumeTailscaleOidcQueryParam('tailscaleOidcTicket')).toBeNull();
    });

    test('consumeTailscaleOidcQueryParam leaves URL untouched when param is absent', () => {
        const replaceState = jest.fn();
        setMockWindow({
            location: { pathname: '/desktop.html', search: '?other=1', hash: '#/login' },
            history: { state: { idx: 1 }, replaceState }
        });

        expect(consumeTailscaleOidcQueryParam('tailscaleOidcError')).toBeNull();
        expect(replaceState).not.toHaveBeenCalled();
    });

    test('consumeTailscaleOidcQueryParam strips target param while preserving other params and hash', () => {
        const replaceState = jest.fn();
        const state = { current: 2 };
        setMockWindow({
            location: {
                pathname: '/desktop.html',
                search: '?foo=bar&tailscaleOidcTicket=%20ticket-123%20&baz=9',
                hash: '#/login?desktopRequest=req42'
            },
            history: { state, replaceState }
        });

        expect(consumeTailscaleOidcQueryParam('tailscaleOidcTicket')).toBe('ticket-123');
        expect(replaceState).toHaveBeenCalledWith(state, '', '/desktop.html?foo=bar&baz=9#/login?desktopRequest=req42');
    });

    test('consumeTailscaleOidcQueryParam strips sole param, handles blank value and missing history/pathname/hash', () => {
        const replaceState = jest.fn();
        setMockWindow({
            location: {
                pathname: '/mobile.html',
                search: '?tailscaleOidcBind=success',
                hash: '#!/user/profile'
            },
            history: { state: null, replaceState }
        });

        expect(consumeTailscaleOidcQueryParam('tailscaleOidcBind')).toBe('success');
        expect(replaceState).toHaveBeenCalledWith(null, '', '/mobile.html#!/user/profile');

        setMockWindow({
            location: {
                pathname: '',
                search: '?tailscaleOidcError=%20%20',
                hash: ''
            }
        });
        expect(consumeTailscaleOidcQueryParam('tailscaleOidcError')).toBeNull();
    });

    test('consumeTailscaleOidcQueryParam consumes tailscaleOidcLink while preserving hash routes and avoids repeat triggers', () => {
        const loc = {
            pathname: '/desktop.html',
            search: '?foo=1&tailscaleOidcLink=%20link-ticket-99%20&bar=2',
            hash: '#/login?desktopRequest=req-88'
        };
        const replaceState = jest.fn((_state: unknown, _title: string, nextUrl: string) => {
            const hashIndex = nextUrl.indexOf('#');
            const withoutHash = hashIndex >= 0 ? nextUrl.slice(0, hashIndex) : nextUrl;
            const queryIndex = withoutHash.indexOf('?');
            loc.search = queryIndex >= 0 ? withoutHash.slice(queryIndex) : '';
            loc.hash = hashIndex >= 0 ? nextUrl.slice(hashIndex) : '';
        });
        const state = { page: 'login' };
        setMockWindow({ location: loc, history: { state, replaceState } });

        expect(consumeTailscaleOidcQueryParam('tailscaleOidcTicket')).toBeNull();
        expect(consumeTailscaleOidcQueryParam('tailscaleOidcLink')).toBe('link-ticket-99');
        expect(replaceState).toHaveBeenCalledTimes(1);
        expect(replaceState).toHaveBeenCalledWith(state, '', '/desktop.html?foo=1&bar=2#/login?desktopRequest=req-88');
        expect(consumeTailscaleOidcQueryParam('tailscaleOidcLink')).toBeNull();
        expect(consumeTailscaleOidcQueryParam('tailscaleOidcError')).toBeNull();
    });

    test('consumeTailscaleOidcQueryParam strips sole tailscaleOidcLink on desktop and mobile hash routes', () => {
        const desktopReplace = jest.fn();
        setMockWindow({
            location: {
                pathname: '/desktop.html',
                search: '?tailscaleOidcLink=link-desktop',
                hash: '#/login?desktopRequest=req-1'
            },
            history: { state: null, replaceState: desktopReplace }
        });
        expect(consumeTailscaleOidcQueryParam('tailscaleOidcLink')).toBe('link-desktop');
        expect(desktopReplace).toHaveBeenCalledWith(null, '', '/desktop.html#/login?desktopRequest=req-1');

        const mobileReplace = jest.fn();
        setMockWindow({
            location: {
                pathname: '/mobile.html',
                search: '?tailscaleOidcLink=link-mobile',
                hash: '#!/login'
            },
            history: { state: null, replaceState: mobileReplace }
        });
        expect(consumeTailscaleOidcQueryParam('tailscaleOidcLink')).toBe('link-mobile');
        expect(mobileReplace).toHaveBeenCalledWith(null, '', '/mobile.html#!/login');
    });

    test('isAllowedTailscaleOidcAuthorizationUrl accepts only HTTPS and loopback HTTP', () => {
        expect(isAllowedTailscaleOidcAuthorizationUrl('https://idp.tailscale.com/authorize?state=1')).toBe(true);
        expect(isAllowedTailscaleOidcAuthorizationUrl('http://localhost:8080/authorize')).toBe(true);
        expect(isAllowedTailscaleOidcAuthorizationUrl('http://127.0.0.1:9000/authorize')).toBe(true);
        expect(isAllowedTailscaleOidcAuthorizationUrl('http://[::1]:9000/authorize')).toBe(true);
        expect(isAllowedTailscaleOidcAuthorizationUrl('http://evil.example.com/authorize')).toBe(false);
        expect(isAllowedTailscaleOidcAuthorizationUrl('https://user:pass@idp.example/authorize')).toBe(false);
        expect(isAllowedTailscaleOidcAuthorizationUrl('https://user@idp.example/authorize')).toBe(false);
        expect(isAllowedTailscaleOidcAuthorizationUrl('https://:pass@idp.example/authorize')).toBe(false);
        expect(isAllowedTailscaleOidcAuthorizationUrl('http://user:pass@localhost:8080/authorize')).toBe(false);
        expect(isAllowedTailscaleOidcAuthorizationUrl('javascript:alert(1)')).toBe(false);
        expect(isAllowedTailscaleOidcAuthorizationUrl('data:text/html,hi')).toBe(false);
        expect(isAllowedTailscaleOidcAuthorizationUrl('   ')).toBe(false);
        expect(isAllowedTailscaleOidcAuthorizationUrl('not a url')).toBe(false);
    });

    test('redirectToTailscaleOidcAuthorization navigates for valid URLs and throws for invalid URLs', () => {
        const assign = jest.fn();
        setMockWindow({ location: { assign } });

        redirectToTailscaleOidcAuthorization('  https://idp.tailscale.com/authorize?client_id=1  ');
        expect(assign).toHaveBeenCalledWith('https://idp.tailscale.com/authorize?client_id=1');

        expect(() => redirectToTailscaleOidcAuthorization('javascript:alert(1)')).toThrow('Invalid Tailscale OIDC authorization URL');
        expect(() => redirectToTailscaleOidcAuthorization('http://untrusted.example.com/auth')).toThrow('Invalid Tailscale OIDC authorization URL');
        expect(assign).toHaveBeenCalledTimes(1);
    });

    test('redirectToTailscaleOidcAuthorization rejects URLs containing embedded credentials', () => {
        const assign = jest.fn();
        setMockWindow({ location: { assign } });

        expect(() => redirectToTailscaleOidcAuthorization('https://user:pass@idp.example/authorize')).toThrow('Invalid Tailscale OIDC authorization URL');
        expect(() => redirectToTailscaleOidcAuthorization('https://user@idp.example/authorize')).toThrow('Invalid Tailscale OIDC authorization URL');
        expect(() => redirectToTailscaleOidcAuthorization('https://:pass@idp.example/authorize')).toThrow('Invalid Tailscale OIDC authorization URL');
        expect(() => redirectToTailscaleOidcAuthorization('http://user:pass@localhost:8080/authorize')).toThrow('Invalid Tailscale OIDC authorization URL');
        expect(assign).not.toHaveBeenCalled();
    });
});
