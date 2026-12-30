export type TailscaleOidcQueryParam =
    | 'tailscaleOidcTicket'
    | 'tailscaleOidcLink'
    | 'tailscaleOidcError'
    | 'tailscaleOidcBind';

const LOOPBACK_HOSTS = new Set(['localhost', '127.0.0.1', '[::1]']);

export function consumeTailscaleOidcQueryParam(paramName: TailscaleOidcQueryParam): string | null {
    const loc = window.location;
    if (!loc || !loc.search) {
        return null;
    }

    const params = new URLSearchParams(loc.search);
    const rawValue = params.get(paramName);
    if (rawValue === null) {
        return null;
    }

    params.delete(paramName);
    const nextSearch = params.toString();
    const nextUrl = `${loc.pathname || ''}${nextSearch ? `?${nextSearch}` : ''}${loc.hash || ''}`;
    window.history?.replaceState?.(window.history.state, '', nextUrl);

    const trimmed = rawValue.trim();
    return trimmed || null;
}

export function isAllowedTailscaleOidcAuthorizationUrl(rawUrl: string): boolean {
    const trimmed = rawUrl.trim();
    if (!trimmed) {
        return false;
    }

    try {
        const parsed = new URL(trimmed);
        if (parsed.username || parsed.password) {
            return false;
        }
        if (parsed.protocol === 'https:') {
            return true;
        }
        return parsed.protocol === 'http:' && LOOPBACK_HOSTS.has(parsed.hostname.toLowerCase());
    } catch {
        return false;
    }
}

export function redirectToTailscaleOidcAuthorization(url: string): void {
    const trimmed = url.trim();
    if (!isAllowedTailscaleOidcAuthorizationUrl(trimmed)) {
        throw new Error('Invalid Tailscale OIDC authorization URL');
    }
    window.location.assign(trimmed);
}
