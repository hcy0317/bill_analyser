import axios, { type AxiosRequestConfig } from 'axios';
import type { ApiResponse } from '@/core/api';
import type { AuthResponse } from '@/models/auth_response';
import type { RegistrationOptionsJSON, AuthenticationOptionsJSON } from '@/lib/serverPasskey';
export interface ServerCredentials {
    passkeys: { id: string; name: string }[];
    tailscaleIdentity: string | null;
    trustedTailscaleIdentity: string | null;
    passkeyAvailable: boolean;
    tailscaleOidcIdentity?: string | null;
    tailscaleOidcAvailable?: boolean;
}
export interface LoginMethods {
    passkey: boolean;
    tailscale: boolean;
    tailscaleOidc?: boolean;
}
export interface TailscaleOidcLinkInspectResult {
    email: string;
    identityLabel: string;
    existingUsername: string;
    existingDisplayName?: string;
    requiresPassword: boolean;
}
export interface TailscaleOidcLinkCancelResult {
    cancelled: boolean;
}
interface TailscaleOidcRequestConfig extends AxiosRequestConfig {
    ignoreError?: boolean;
    noAuth?: boolean;
}
const TAILSCALE_OIDC_AUTH_CONFIG: TailscaleOidcRequestConfig = {
    withCredentials: true,
    ignoreError: true,
    noAuth: true
};
export default {
    methods:()=>axios.get<ApiResponse<LoginMethods>>('auth/methods'),
    list:()=>axios.get<ApiResponse<ServerCredentials>>('profile/credentials'),
    stepUp:(password:string,passcode:string)=>axios.post<ApiResponse<{stepUpToken:string}>>('security/step-up/verify',{password,passcode}),
    registerStart:(name:string,stepUpToken:string)=>axios.post<ApiResponse<{requestId:string;options:RegistrationOptionsJSON}>>('profile/passkeys/start',{name,stepUpToken}),
    registerFinish:(requestId:string,credential:unknown)=>axios.post<ApiResponse<boolean>>('profile/passkeys/finish',{requestId,credential}),
    remove:(id:string,stepUpToken:string)=>axios.post<ApiResponse<boolean>>('profile/passkeys/remove',{id,stepUpToken}),
    loginStart:(loginName:string)=>axios.post<ApiResponse<{requestId:string;options:AuthenticationOptionsJSON}>>('auth/passkeys/start',{loginName}),
    loginFinish:(requestId:string,credential:unknown)=>axios.post<ApiResponse<AuthResponse>>('auth/passkeys/finish',{requestId,credential}),
    tailscaleLogin:()=>axios.post<ApiResponse<AuthResponse>>('auth/tailscale/login',{}),
    bind:(stepUpToken:string)=>axios.post<ApiResponse<boolean>>('profile/tailscale/bind',{stepUpToken}),
    unbind:(stepUpToken:string)=>axios.post<ApiResponse<boolean>>('profile/tailscale/unbind',{stepUpToken}),
    tailscaleOidcLoginStart:(platform:'desktop'|'mobile',desktopRequest?:string)=>axios.post<ApiResponse<{authorizationUrl:string}>>('auth/tailscale/oidc/start',desktopRequest?{platform,desktopRequest}:{platform},TAILSCALE_OIDC_AUTH_CONFIG),
    tailscaleOidcLoginComplete:(ticket:string)=>axios.post<ApiResponse<AuthResponse>>('auth/tailscale/oidc/complete',{ticket},TAILSCALE_OIDC_AUTH_CONFIG),
    tailscaleOidcLinkInspect:(ticket:string)=>axios.post<ApiResponse<TailscaleOidcLinkInspectResult>>('auth/tailscale/oidc/link',{ticket,action:'inspect'},TAILSCALE_OIDC_AUTH_CONFIG),
    tailscaleOidcLinkConfirm:(ticket:string,password:string)=>axios.post<ApiResponse<AuthResponse>>('auth/tailscale/oidc/link',{ticket,action:'confirm',password},TAILSCALE_OIDC_AUTH_CONFIG),
    tailscaleOidcLinkCancel:(ticket:string)=>axios.post<ApiResponse<TailscaleOidcLinkCancelResult>>('auth/tailscale/oidc/link',{ticket,action:'cancel'},TAILSCALE_OIDC_AUTH_CONFIG),
    tailscaleOidcBindStart:(stepUpToken:string,platform:'desktop'|'mobile')=>axios.post<ApiResponse<{authorizationUrl:string}>>('profile/tailscale/oidc/start',{stepUpToken,platform}),
    tailscaleOidcUnbind:(stepUpToken:string)=>axios.post<ApiResponse<boolean>>('profile/tailscale/oidc/unbind',{stepUpToken})
};
