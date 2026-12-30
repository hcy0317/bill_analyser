import type {AxiosRequestConfig} from 'axios';
import receiptPaths from '../../../contracts/write-receipt-paths.json';
import {getCurrentUserInfo} from '@/lib/userstate';
export interface UnknownWrite {key:string;owner:string;method:string;path:string;createdAt:number;settled?:boolean}
export interface GuardedWriteConfig extends AxiosRequestConfig {billOperation?:UnknownWrite;billOperationSessionEpoch?:number}
export interface WriteOperationReceiptSummary {
    method: string;
    path: string;
    statusCode: number | null;
}
export type WriteOperationServerState = 'not-found' | 'pending' | 'completed';
export interface WriteOperationStatusResult {
    operationKey: string;
    state: WriteOperationServerState;
    reviewed?: boolean;
    receipt: WriteOperationReceiptSummary | null;
}
export type WriteRecoveryItemState = 'pending' | 'completed' | 'completed_error' | 'unverified';
export interface WriteRecoveryItem {
    key: string;
    owner: string | null;
    method: string;
    path: string;
    createdAt: number | null;
    state: WriteRecoveryItemState;
    statusCode: number | null;
    source: 'local' | 'server' | 'both';
    errorMessage: string | null;
}
export interface WriteRecoveryApi {
    getPendingWriteOperations?: () => Promise<{ data?: { success?: boolean; result?: string[] } }>;
    getWriteOperationStatus: (operationKey: string) => Promise<{ data?: { success?: boolean; result?: WriteOperationStatusResult } }>;
    reviewWriteOperation?: (operationKey: string) => Promise<{ data?: { success?: boolean; result?: boolean } }>;
}
export interface WriteRecoveryReconcileResult {
    items: WriteRecoveryItem[];
    autoClearedCount: number;
    hadError: boolean;
    errorMessage: string | null;
}
export const WRITE_RECOVERY_STORAGE_PREFIX = 'ebk_unconfirmed_writes:';
export const WRITE_RECOVERY_EVENT = 'bill-write-recovery';
export const NOT_FOUND_ACTIVE_GRACE_MS = 30_000;
const prefix = WRITE_RECOVERY_STORAGE_PREFIX;
const inFlight=new Set<string>();
let sessionEpoch = 0;
export function isValidOperationKey(key: string): boolean {
    return /^[\w-]{16,96}$/.test(key);
}
function dispatchWriteRecoveryEvent(): void {
    if (typeof window !== 'undefined' && typeof window.dispatchEvent === 'function') {
        window.dispatchEvent(new Event(WRITE_RECOVERY_EVENT));
    }
}
// Username is unique and immutable in the profile API; legacy profile responses may omit id.
function owner():string|null{try{const user=getCurrentUserInfo();return user?.username?'user:'+user.username:user?.id?'id:'+user.id:null;}catch{return null;}}
function read(user:string):UnknownWrite[]{
    try{const value:unknown=JSON.parse(localStorage.getItem(prefix+user) ?? '[]');return Array.isArray(value)?value.filter((item):item is UnknownWrite=>!!item && item.owner===user && typeof item.key==='string' && isValidOperationKey(item.key) && typeof item.path==='string' && item.path.startsWith('/api/') && typeof item.method==='string' && typeof item.createdAt==='number' && (item.settled===undefined || typeof item.settled==='boolean')):[];}catch{return [];}
}
export function listUnknownWrites():UnknownWrite[]{const user=owner();return user?read(user).filter(item=>!inFlight.has(item.key)):[];}
function save(user:string,values:UnknownWrite[]):void{
    if(values.length===0){localStorage.removeItem(prefix+user);}else{localStorage.setItem(prefix+user,JSON.stringify(values));}
    dispatchWriteRecoveryEvent();
}
export function clearUnknownWrite(key:string,user:string|null=owner()):void{
    inFlight.delete(key);
    if(!user)return;
    const current=read(user);
    if(!current.some(item=>item.key===key))return;
    save(user,current.filter(item=>item.key!==key));
}
export function clearUserUnknownWrites(explicitUser?: string | null): void {
    sessionEpoch += 1;
    inFlight.clear();
    const owners = new Set<string>();
    if (explicitUser) {
        owners.add(explicitUser);
    }
    try {
        const user = getCurrentUserInfo();
        if (user?.username) owners.add('user:' + user.username);
        if (user?.id) owners.add('id:' + user.id);
    } catch {
        // Ignore missing userstate during teardown.
    }
    for (const candidate of owners) {
        try {
            localStorage.removeItem(prefix + candidate);
        } catch {
            // Ignore storage teardown errors on logout.
        }
    }
    dispatchWriteRecoveryEvent();
}
export function recordUnknownWrite(config:GuardedWriteConfig|undefined):void{
    const operation=config?.billOperation;if(!operation)return;
    inFlight.delete(operation.key);
    if(config.billOperationSessionEpoch!==undefined && config.billOperationSessionEpoch!==sessionEpoch)return;
    if(owner()!==operation.owner)return;
    const settledOperation:UnknownWrite={...operation,settled:true};
    const current=read(operation.owner);
    save(
        operation.owner,
        current.some(item=>item.key===operation.key)
            ? current.map(item=>item.key===operation.key?settledOperation:item)
            : [...current,settledOperation]
    );
}
function resolveGuardedWriteTarget(config:GuardedWriteConfig):{user:string;method:string;path:string}|null{
    const method=(config.method??'get').toUpperCase(),url=config.url??'';
    if(!['POST','PUT','PATCH','DELETE'].includes(method) || /^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(url))return null;
    const path=url.startsWith('/api/')?url:'/api/'+url.replace(/^\//,'');const pathname=path.split('?')[0]!;
    if(receiptPaths.excludedPrefixes.some(prefix=>pathname.startsWith(prefix)) || !receiptPaths.roots.some(root=>pathname===root || pathname.startsWith(root+'/')))return null;
    if(!config.data || !['[object Object]','[object Array]'].includes(Object.prototype.toString.call(config.data)))return null;
    // Keep existing bulk APIs usable; this receipt protocol buffers only bounded JSON.
    if(new TextEncoder().encode(JSON.stringify(config.data)).byteLength>128*1024)return null;
    const contentType=config.headers?.['Content-Type']??config.headers?.['content-type'];
    if(contentType && !String(contentType).toLowerCase().startsWith('application/json'))return null;
    const user=owner();if(!user)return null;
    return {user,method,path};
}
export function assertNoUnconfirmedWrites(config:GuardedWriteConfig):void{
    if(config.billOperation)return;
    const target=resolveGuardedWriteTarget(config);
    if(!target)return;
    if(read(target.user).some(item=>!inFlight.has(item.key)))throw Error('存在尚未核对的写入结果，请先到行动中心核对，避免重复记账。');
}
export function prepareGuardedWrite(config:GuardedWriteConfig,newKey:()=>string=()=>crypto.randomUUID()):void{
    if(config.billOperation)return;
    const target=resolveGuardedWriteTarget(config);if(!target)return;
    if(read(target.user).some(item=>!inFlight.has(item.key)))throw Error('存在尚未核对的写入结果，请先到行动中心核对，避免重复记账。');
    const key=newKey();config.billOperation={key,owner:target.user,method:target.method,path:target.path,createdAt:Date.now(),settled:false};
    config.billOperationSessionEpoch=sessionEpoch;
    inFlight.add(key);try{save(target.user,[...read(target.user),config.billOperation]);}catch(error){inFlight.delete(key);delete config.billOperation;delete config.billOperationSessionEpoch;throw error;}
    config.headers??={};config.headers['Idempotency-Key']=key;config.headers['Content-Type']='application/json';
}
function extractErrorMessage(error: unknown, fallback: string): string {
    if (error && typeof error === 'object') {
        const maybeResponse = (error as { response?: { data?: { message?: unknown } } }).response;
        if (typeof maybeResponse?.data?.message === 'string' && maybeResponse.data.message.trim()) {
            return maybeResponse.data.message.trim();
        }
        const maybeMessage = (error as { message?: unknown }).message;
        if (typeof maybeMessage === 'string' && maybeMessage.trim()) {
            return maybeMessage.trim();
        }
    }
    return fallback;
}
export async function reconcileWriteOperations(
    api: WriteRecoveryApi,
    options: { includeServerPending?: boolean; now?: () => number } = {}
): Promise<WriteRecoveryReconcileResult> {
    const startEpoch = sessionEpoch;
    const startOwner = owner();
    const now = options.now ?? (() => Date.now());
    const isSameSession = () => sessionEpoch === startEpoch && owner() === startOwner;
    const localItems = listUnknownWrites();
    const candidates = new Map<string, { local?: UnknownWrite; fromServer: boolean }>();
    for (const item of localItems) {
        candidates.set(item.key, { local: item, fromServer: false });
    }
    let hadError = false;
    let errorMessage: string | null = null;
    if (options.includeServerPending && api.getPendingWriteOperations) {
        try {
            const pendingResponse = await api.getPendingWriteOperations();
            if (!isSameSession()) {
                return { items: [], autoClearedCount: 0, hadError: false, errorMessage: null };
            }
            if (pendingResponse?.data?.success !== true || !Array.isArray(pendingResponse.data.result)) {
                throw new Error('Failed to load pending write receipts');
            }
            for (const key of pendingResponse.data.result) {
                if (typeof key !== 'string' || !isValidOperationKey(key) || inFlight.has(key)) continue;
                const existing = candidates.get(key);
                candidates.set(key, { local: existing?.local, fromServer: true });
            }
        } catch (error) {
            if (!isSameSession()) {
                return { items: [], autoClearedCount: 0, hadError: false, errorMessage: null };
            }
            hadError = true;
            errorMessage = extractErrorMessage(error, 'Failed to load pending write receipts');
        }
    }
    if (candidates.size === 0) {
        return { items: [], autoClearedCount: 0, hadError, errorMessage };
    }
    let autoClearedCount = 0;
    const checked = await Promise.all([...candidates.entries()].map(async ([key, entry]): Promise<WriteRecoveryItem | null> => {
        const source: WriteRecoveryItem['source'] = entry.local && entry.fromServer ? 'both' : entry.local ? 'local' : 'server';
        try {
            const statusResponse = await api.getWriteOperationStatus(key);
            if (!isSameSession()) return null;
            const status = statusResponse?.data?.success === true ? statusResponse.data.result : null;
            if (!status || status.operationKey !== key || !['not-found', 'pending', 'completed'].includes(status.state)) {
                throw new Error('Failed to check write receipt status');
            }
            const statusCode = typeof status.receipt?.statusCode === 'number' ? status.receipt.statusCode : null;
            const notFoundSafeToClear = status.state === 'not-found'
                && (!entry.local || entry.local.settled === true || (now() - entry.local.createdAt) >= NOT_FOUND_ACTIVE_GRACE_MS);
            const reviewedSafeToClear = status.state !== 'not-found' && status.reviewed === true;
            const shouldAutoClear = notFoundSafeToClear
                || reviewedSafeToClear
                || (status.state === 'completed' && statusCode !== null && statusCode >= 400 && statusCode < 500);
            if (shouldAutoClear) {
                if (entry.local && isSameSession()) {
                    clearUnknownWrite(key, entry.local.owner);
                }
                autoClearedCount += 1;
                return null;
            }
            if (status.state === 'not-found') {
                // Keep recently created unsettled placeholder active in case another tab is still dispatching it.
                return {
                    key,
                    owner: entry.local?.owner ?? startOwner,
                    method: entry.local?.method || 'POST',
                    path: entry.local?.path || '/api/',
                    createdAt: entry.local?.createdAt ?? null,
                    state: 'pending',
                    statusCode: null,
                    source,
                    errorMessage: null
                };
            }
            const itemState: WriteRecoveryItemState = status.state === 'completed'
                ? (statusCode !== null && statusCode >= 200 && statusCode < 300 ? 'completed' : 'completed_error')
                : 'pending';
            return {
                key,
                owner: entry.local?.owner ?? startOwner,
                method: status.receipt?.method || entry.local?.method || 'POST',
                path: status.receipt?.path || entry.local?.path || '/api/',
                createdAt: entry.local?.createdAt ?? null,
                state: itemState,
                statusCode,
                source,
                errorMessage: null
            };
        } catch (error) {
            if (!isSameSession()) return null;
            hadError = true;
            const itemError = extractErrorMessage(error, 'Failed to check write receipt status');
            if (!errorMessage) errorMessage = itemError;
            return {
                key,
                owner: entry.local?.owner ?? startOwner,
                method: entry.local?.method || 'POST',
                path: entry.local?.path || '/api/',
                createdAt: entry.local?.createdAt ?? null,
                state: 'unverified',
                statusCode: null,
                source,
                errorMessage: itemError
            };
        }
    }));
    if (!isSameSession()) {
        return { items: [], autoClearedCount: 0, hadError: false, errorMessage: null };
    }
    return {
        items: checked.filter((item): item is WriteRecoveryItem => item !== null),
        autoClearedCount,
        hadError,
        errorMessage
    };
}
export async function acknowledgeWriteOperation(
    item: Pick<WriteRecoveryItem, 'key' | 'owner'>,
    api: Pick<WriteRecoveryApi, 'reviewWriteOperation'>
): Promise<boolean> {
    if (!api.reviewWriteOperation) {
        throw new Error('Failed to confirm write receipt');
    }
    const startEpoch = sessionEpoch;
    const startOwner = owner();
    const response = await api.reviewWriteOperation(item.key);
    if (response?.data?.success !== true || response?.data?.result !== true) {
        throw new Error('Failed to confirm write receipt');
    }
    if (sessionEpoch === startEpoch && owner() === startOwner) {
        clearUnknownWrite(item.key, item.owner ?? startOwner);
    }
    return true;
}
export function resolveWriteOperationResourceLabel(path: string): string {
    const pathname = path.split('?')[0] ?? '';
    if (pathname === '/api/accounts' || pathname.startsWith('/api/accounts/')) return 'Accounts';
    if (pathname === '/api/categories' || pathname.startsWith('/api/categories/')) return 'Transaction Categories';
    if (pathname === '/api/tags' || pathname.startsWith('/api/tags/')) return 'Transaction Tags';
    if (pathname === '/api/budgets' || pathname.startsWith('/api/budgets/')) return 'Budget Management';
    if (pathname === '/api/templates' || pathname.startsWith('/api/templates/')) return 'Transaction Templates';
    if (pathname === '/api/investments' || pathname.startsWith('/api/investments/')) return 'Investment cash flow';
    if (
        pathname === '/api/category-rules'
        || pathname.startsWith('/api/category-rules/')
        || pathname === '/api/account-rules'
        || pathname.startsWith('/api/account-rules/')
    ) return 'Rule Center';
    return 'Transactions';
}
export function resolveWriteOperationTarget(
    path: string,
    platform: 'desktop' | 'mobile'
): { path: string } | string {
    const pathname = path.split('?')[0] ?? '';
    let targetPath = '/transaction/list';
    if (pathname === '/api/accounts' || pathname.startsWith('/api/accounts/')) {
        targetPath = '/account/list';
    } else if (pathname === '/api/categories' || pathname.startsWith('/api/categories/')) {
        targetPath = platform === 'mobile' ? '/category/all' : '/category/list';
    } else if (pathname === '/api/tags' || pathname.startsWith('/api/tags/')) {
        targetPath = '/tag/list';
    } else if (pathname === '/api/budgets' || pathname.startsWith('/api/budgets/')) {
        targetPath = platform === 'mobile' ? '/budgets' : '/budget/list';
    } else if (pathname === '/api/templates' || pathname.startsWith('/api/templates/')) {
        targetPath = '/template/list';
    } else if (pathname === '/api/investments' || pathname.startsWith('/api/investments/')) {
        targetPath = '/statistics/investment';
    } else if (pathname === '/api/category-rules' || pathname.startsWith('/api/category-rules/')) {
        targetPath = platform === 'mobile' ? '/category/all' : '/pairing/list';
    } else if (pathname === '/api/account-rules' || pathname.startsWith('/api/account-rules/')) {
        targetPath = platform === 'mobile' ? '/account/rules' : '/pairing/list';
    }
    return platform === 'mobile' ? targetPath : { path: targetPath };
}
