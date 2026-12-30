import {jest,beforeEach,test,expect} from '@jest/globals';
const mockUser: { id?: string; username?: string } = { id: '1' };
jest.mock('@/lib/userstate',()=>({getCurrentUserInfo:()=>mockUser}));
import {
    assertNoUnconfirmedWrites,
    prepareGuardedWrite,
    recordUnknownWrite,
    listUnknownWrites,
    clearUnknownWrite,
    clearUserUnknownWrites,
    reconcileWriteOperations,
    acknowledgeWriteOperation,
    resolveWriteOperationResourceLabel,
    resolveWriteOperationTarget,
    NOT_FOUND_ACTIVE_GRACE_MS,
    WRITE_RECOVERY_EVENT,
    WRITE_RECOVERY_STORAGE_PREFIX
} from '../../../src/web/src/lib/writeRecovery';
import type { GuardedWriteConfig, WriteOperationStatusResult, WriteRecoveryApi } from '../../../src/web/src/lib/writeRecovery';
import { reconcileUnknownWritesOnStartup } from '../../../src/web/src/lib/writeRecoveryStartup';
beforeEach(()=>{const values=new Map<string,string>();Object.defineProperty(globalThis,'localStorage',{configurable:true,value:{getItem:(key:string)=>values.get(key)??null,setItem:(key:string,value:string)=>values.set(key,value),removeItem:(key:string)=>values.delete(key)}});mockUser.id='1';delete mockUser.username;});
// Expected operation paths retain the original query; undefined means no receipt.
const pathCases: Array<[string, string | undefined]> = [
 ['bills', '/api/bills'],
 ['/bills/42?mode=one', '/api/bills/42?mode=one'],
 ['/api/accounts?next=/api/bills/import', '/api/accounts?next=/api/bills/import'],
 ['/api/categories', '/api/categories'],
 ['/api/tags', '/api/tags'],
 ['/api/budgets', '/api/budgets'],
 ['/api/templates', '/api/templates'],
 ['/api/investments', '/api/investments'],
 ['/api/category-rules', '/api/category-rules'],
 ['/api/account-rules', '/api/account-rules'],
 ['/api/bill', undefined],
 ['/api/bill/42', undefined],
 ['/api/bills-extra', undefined],
 ['/api/category-ruleset', undefined],
 ['/api/bills/import', undefined],
 ['/api/bills/import/v2/confirm', undefined],
 ['/api/bills/imported', undefined],
 ['/api/profile?next=/api/bills', undefined],
];
test.each(pathCases)('receipt path for POST %s', (url, expectedPath) => {
 const config: GuardedWriteConfig = {url, method:'post', data:{}, headers:{}};
 const key = 'receipt-path-case-0001';
 prepareGuardedWrite(config, () => key);
 expect(config.billOperation?.path).toBe(expectedPath);
 expect(config.headers?.['Idempotency-Key']).toBe(expectedPath === undefined ? undefined : key);
 if (config.billOperation) clearUnknownWrite(key);
});
test('only declared JSON writes get a stable retry key and unknown outcomes stay user scoped',()=>{
 const config:any={url:'bills',method:'post',data:{amount:100},headers:{}};prepareGuardedWrite(config,()=> 'operation-key-0001');expect(config.headers['Idempotency-Key']).toBe('operation-key-0001');prepareGuardedWrite(config,()=> 'other-key');expect(config.headers['Idempotency-Key']).toBe('operation-key-0001');
 recordUnknownWrite(config);expect(listUnknownWrites()).toHaveLength(1);recordUnknownWrite(config);expect(listUnknownWrites()).toHaveLength(1);
 mockUser.id='2';expect(listUnknownWrites()).toEqual([]);mockUser.id='1';clearUnknownWrite('operation-key-0001');expect(listUnknownWrites()).toEqual([]);
 for(const url of ['auth/login','bills/import/v2/confirm','https://evil.test/api/bills','profile']){const other:any={url,method:'post',data:{},headers:{}};prepareGuardedWrite(other);expect(other.billOperation).toBeUndefined();}
 const get:any={url:'bills',method:'get',headers:{}};prepareGuardedWrite(get);expect(get.billOperation).toBeUndefined();
});
test('crash markers omit payloads and unresolved outcomes block only subsequent guarded writes',()=>{
 const config:any={url:'/api/bills?mode=one',method:'patch',data:{secret:'never-persist'}};prepareGuardedWrite(config,()=> 'operation-key-0002');
 expect(localStorage.getItem('ebk_unconfirmed_writes:id:1')).not.toContain('never-persist');expect(listUnknownWrites()).toEqual([]);
 recordUnknownWrite(config);expect(()=>prepareGuardedWrite({url:'bills',method:'post',data:{}},()=> 'operation-key-0003')).toThrow('尚未核对');
 mockUser.id='2';clearUnknownWrite(config.billOperation.key,config.billOperation.owner);mockUser.id='1';expect(listUnknownWrites()).toEqual([]);
 recordUnknownWrite(undefined);
 const bulk:any={url:'bills',method:'post',data:{text:'大'.repeat(50000)}};prepareGuardedWrite(bulk);expect(bulk.billOperation).toBeUndefined();
 for(const config of [{url:'bills',method:'post',data:new Date()},{url:'bills',method:'post',data:{},headers:{'Content-Type':'multipart/form-data'}},{}]){prepareGuardedWrite(config);expect((config as any).billOperation).toBeUndefined();}
 localStorage.setItem('ebk_unconfirmed_writes:id:1','broken');expect(listUnknownWrites()).toEqual([]);localStorage.setItem('ebk_unconfirmed_writes:id:1','{}');expect(listUnknownWrites()).toEqual([]);
 Object.defineProperty(globalThis,'localStorage',{configurable:true,value:{getItem:()=>null,setItem:()=>{throw Error('storage full');}}});const failed:any={url:'bills',method:'post',data:{}};expect(()=>prepareGuardedWrite(failed,()=> 'operation-key-0004')).toThrow('storage full');expect(failed.billOperation).toBeUndefined();
});

test('clearUserUnknownWrites removes username/id keys, clears inFlight, and dispatches recovery event', () => {
    mockUser.username = 'alice';
    mockUser.id = '42';
    const dispatchEvent = jest.fn();
    Object.defineProperty(globalThis, 'window', { configurable: true, value: { dispatchEvent } });
    const active: GuardedWriteConfig = { url: 'bills', method: 'post', data: { amount: 1 }, headers: {} };
    prepareGuardedWrite(active, () => 'inflight-logout-0001');
    localStorage.setItem(WRITE_RECOVERY_STORAGE_PREFIX + 'id:42', JSON.stringify([{
        key: 'legacy-id-write-0001', owner: 'id:42', method: 'POST', path: '/api/bills', createdAt: 1
    }]));
    localStorage.setItem(WRITE_RECOVERY_STORAGE_PREFIX + 'explicit:owner', '[]');
    clearUserUnknownWrites('explicit:owner');
    expect(localStorage.getItem(WRITE_RECOVERY_STORAGE_PREFIX + 'user:alice')).toBeNull();
    expect(localStorage.getItem(WRITE_RECOVERY_STORAGE_PREFIX + 'id:42')).toBeNull();
    expect(localStorage.getItem(WRITE_RECOVERY_STORAGE_PREFIX + 'explicit:owner')).toBeNull();
    expect(listUnknownWrites()).toEqual([]);
    expect(dispatchEvent).toHaveBeenCalledWith(expect.objectContaining({ type: WRITE_RECOVERY_EVENT }));
    // Subsequent guarded write succeeds because inFlight and storage were cleared cleanly.
    const next: GuardedWriteConfig = { url: 'bills', method: 'post', data: { amount: 2 }, headers: {} };
    prepareGuardedWrite(next, () => 'post-logout-write-001');
    expect(next.billOperation?.key).toBe('post-logout-write-001');
    clearUnknownWrite('post-logout-write-001');
});

test('reconcileWriteOperations auto-clears not-found/reviewed/4xx and preserves completed/pending/5xx/unverified', async () => {
    mockUser.username = 'reconcile-user';
    const seed = (key: string, path: string) => {
        const cfg: GuardedWriteConfig = { url: path, method: 'post', data: { a: 1 }, headers: {} };
        prepareGuardedWrite(cfg, () => key);
        return cfg;
    };
    // Empty reconcile performs no status query.
    const emptyApi: WriteRecoveryApi = {
        getPendingWriteOperations: jest.fn(async () => ({ data: { success: true, result: [] } })),
        getWriteOperationStatus: jest.fn(async () => ({ data: { success: true } })),
    };
    await expect(reconcileWriteOperations(emptyApi, { includeServerPending: true })).resolves.toEqual({
        items: [],
        autoClearedCount: 0,
        hadError: false,
        errorMessage: null
    });
    expect(emptyApi.getWriteOperationStatus).not.toHaveBeenCalled();

    // Start one active inFlight write first so reconcile proves it skips active in-flight keys.
    const inflightCfg = seed('op-active-inflight8', 'bills');
    expect(inflightCfg.billOperation?.key).toBe('op-active-inflight8');
    const ownerKey = 'user:reconcile-user';
    const localEntries = [
        inflightCfg.billOperation!,
        { key: 'op-not-found-000001', owner: ownerKey, method: 'POST', path: '/api/bills', createdAt: 10, settled: true },
        { key: 'op-reviewed-0000002', owner: ownerKey, method: 'PUT', path: '/api/accounts/1', createdAt: 20 },
        { key: 'op-rejected-4xx-003', owner: ownerKey, method: 'POST', path: '/api/budgets', createdAt: 30 },
        { key: 'op-completed-2xx-04', owner: ownerKey, method: 'POST', path: '/api/bills', createdAt: 40 },
        { key: 'op-completed-5xx-05', owner: ownerKey, method: 'PATCH', path: '/api/tags/2', createdAt: 50 },
        { key: 'op-pending-both-006', owner: ownerKey, method: 'DELETE', path: '/api/templates/3', createdAt: 60 },
        { key: 'op-unverified-err07', owner: ownerKey, method: 'POST', path: '/api/investments', createdAt: 70 }
    ];
    localStorage.setItem(WRITE_RECOVERY_STORAGE_PREFIX + ownerKey, JSON.stringify(localEntries));

    const api: WriteRecoveryApi = {
        getPendingWriteOperations: jest.fn(async () => ({
            data: {
                success: true,
                result: ['op-pending-both-006', 'op-server-only-0009', 'op-active-inflight8', 'short']
            }
        })),
        getWriteOperationStatus: jest.fn(async (key: string): Promise<{ data: { success: boolean; result: WriteOperationStatusResult } }> => {
            if (key === 'op-not-found-000001') {
                return { data: { success: true, result: { operationKey: key, state: 'not-found', reviewed: false, receipt: null } } };
            }
            if (key === 'op-reviewed-0000002') {
                return { data: { success: true, result: { operationKey: key, state: 'pending', reviewed: true, receipt: { method: 'PUT', path: '/api/accounts/1', statusCode: null } } } };
            }
            if (key === 'op-rejected-4xx-003') {
                return { data: { success: true, result: { operationKey: key, state: 'completed', reviewed: false, receipt: { method: 'POST', path: '/api/budgets', statusCode: 422 } } } };
            }
            if (key === 'op-completed-2xx-04') {
                return { data: { success: true, result: { operationKey: key, state: 'completed', reviewed: false, receipt: { method: 'POST', path: '/api/bills', statusCode: 200 } } } };
            }
            if (key === 'op-completed-5xx-05') {
                return { data: { success: true, result: { operationKey: key, state: 'completed', reviewed: false, receipt: { method: 'PATCH', path: '/api/tags/2', statusCode: 500 } } } };
            }
            if (key === 'op-pending-both-006') {
                return { data: { success: true, result: { operationKey: key, state: 'pending', reviewed: false, receipt: { method: 'DELETE', path: '/api/templates/3', statusCode: null } } } };
            }
            if (key === 'op-server-only-0009') {
                return { data: { success: true, result: { operationKey: key, state: 'pending', reviewed: false, receipt: { method: 'POST', path: '/api/categories', statusCode: null } } } };
            }
            throw { response: { data: { message: 'receipt service unavailable' } } };
        }),
        reviewWriteOperation: jest.fn(async () => ({ data: { success: true, result: true } }))
    };

    const result = await reconcileWriteOperations(api, { includeServerPending: true });
    expect(result.autoClearedCount).toBe(3);
    expect(result.hadError).toBe(true);
    expect(result.errorMessage).toBe('receipt service unavailable');
    expect(result.items.map(item => [item.key, item.state, item.statusCode, item.source])).toEqual([
        ['op-completed-2xx-04', 'completed', 200, 'local'],
        ['op-completed-5xx-05', 'completed_error', 500, 'local'],
        ['op-pending-both-006', 'pending', null, 'both'],
        ['op-unverified-err07', 'unverified', null, 'local'],
        ['op-server-only-0009', 'pending', null, 'server']
    ]);
    // Auto-cleared keys are gone from localStorage; unverified/pending/completed remain fail-closed.
    expect(listUnknownWrites().map(item => item.key)).toEqual([
        'op-completed-2xx-04',
        'op-completed-5xx-05',
        'op-pending-both-006',
        'op-unverified-err07'
    ]);

    // Acknowledge fails closed when review API missing or returns success=false.
    await expect(acknowledgeWriteOperation(result.items[0]!, {})).rejects.toThrow('Failed to confirm write receipt');
    await expect(acknowledgeWriteOperation(result.items[0]!, {
        reviewWriteOperation: async () => ({ data: { success: false } })
    })).rejects.toThrow('Failed to confirm write receipt');
    await expect(acknowledgeWriteOperation(result.items[0]!, {
        reviewWriteOperation: async () => ({ data: { success: true, result: false } })
    })).rejects.toThrow('Failed to confirm write receipt');
    await expect(acknowledgeWriteOperation(result.items[0]!, {
        reviewWriteOperation: async () => ({ data: { success: true } })
    })).rejects.toThrow('Failed to confirm write receipt');
    expect(listUnknownWrites().map(item => item.key)).toContain('op-completed-2xx-04');

    // Acknowledge clears local lock after server accepts review.
    for (const item of result.items) {
        await expect(acknowledgeWriteOperation(item, api)).resolves.toBe(true);
    }
    expect(listUnknownWrites()).toEqual([]);
    clearUnknownWrite('op-active-inflight8');

    // Pending list failure still checks local writes and reports error.
    const single: GuardedWriteConfig = { url: 'bills', method: 'post', data: { x: 1 }, headers: {} };
    prepareGuardedWrite(single, () => 'op-list-failure-001');
    recordUnknownWrite(single);
    const listFailResult = await reconcileWriteOperations({
        getPendingWriteOperations: async () => ({ data: { success: false } }),
        getWriteOperationStatus: async () => ({ data: { success: true, result: { operationKey: 'op-list-failure-001', state: 'not-found', receipt: null } } })
    }, { includeServerPending: true });
    expect(listFailResult.hadError).toBe(true);
    expect(listFailResult.autoClearedCount).toBe(1);
    expect(listUnknownWrites()).toEqual([]);

    // Invalid status payload fails closed.
    const malformed: GuardedWriteConfig = { url: 'bills', method: 'post', data: { x: 2 }, headers: {} };
    prepareGuardedWrite(malformed, () => 'op-malformed-res-01');
    recordUnknownWrite(malformed);
    const badStatus = await reconcileWriteOperations({
        getWriteOperationStatus: async () => ({ data: { success: false } })
    });
    expect(badStatus.hadError).toBe(true);
    expect(badStatus.items[0]?.state).toBe('unverified');
    expect(listUnknownWrites()).toHaveLength(1);
    // Mismatched operationKey also fails closed and does not auto-clear.
    const wrongKeyStatus = await reconcileWriteOperations({
        getWriteOperationStatus: async () => ({
            data: { success: true, result: { operationKey: 'different-key-00001', state: 'not-found', reviewed: false, receipt: null } }
        })
    });
    expect(wrongKeyStatus.hadError).toBe(true);
    expect(wrongKeyStatus.items[0]?.state).toBe('unverified');
    expect(listUnknownWrites()).toHaveLength(1);
    // Non-boolean truthy success:"false" must also fail closed and never auto-clear settled markers.
    const truthyFalsePending = await reconcileWriteOperations({
        getPendingWriteOperations: async () => ({ data: { success: 'false' as unknown as boolean, result: [] } }),
        getWriteOperationStatus: async (key) => ({
            data: { success: 'false' as unknown as boolean, result: { operationKey: key, state: 'not-found', reviewed: false, receipt: null } }
        })
    }, { includeServerPending: true });
    expect(truthyFalsePending.hadError).toBe(true);
    expect(truthyFalsePending.items[0]?.state).toBe('unverified');
    expect(listUnknownWrites()).toHaveLength(1);
    clearUnknownWrite('op-malformed-res-01');
});

test('preserves recent unsettled placeholder across tabs, guards logout+relogin late rejections, and aborts reconcile on session change', async () => {
    mockUser.username = 'multi-tab-user';
    const ownerKey = 'user:multi-tab-user';
    const t0 = 1_700_000_000_000;
    // Tab A wrote an unsettled placeholder at t0; Tab B boots 500ms later (not in Tab B's inFlight).
    localStorage.setItem(WRITE_RECOVERY_STORAGE_PREFIX + ownerKey, JSON.stringify([{
        key: 'tab-a-active-op-0001', owner: ownerKey, method: 'POST', path: '/api/bills', createdAt: t0, settled: false
    }]));
    const tabBCheck = await reconcileWriteOperations({
        getWriteOperationStatus: async (key) => ({
            data: { success: true, result: { operationKey: key, state: 'not-found', reviewed: false, receipt: null } }
        })
    }, { now: () => t0 + 500 });
    expect(tabBCheck.autoClearedCount).toBe(0);
    expect(tabBCheck.items).toHaveLength(1);
    expect(tabBCheck.items[0]?.state).toBe('pending');
    // Tab B still cannot submit a duplicate write while Tab A's active placeholder is within grace window.
    expect(() => assertNoUnconfirmedWrites({ url: 'bills', method: 'post', data: { amount: 1 } })).toThrow('尚未核对');

    // Once grace period expires (e.g. Tab A crashed), not-found auto-clears cleanly.
    const expiredCheck = await reconcileWriteOperations({
        getWriteOperationStatus: async (key) => ({
            data: { success: true, result: { operationKey: key, state: 'not-found', reviewed: false, receipt: null } }
        })
    }, { now: () => t0 + NOT_FOUND_ACTIVE_GRACE_MS + 1 });
    expect(expiredCheck.autoClearedCount).toBe(1);
    expect(listUnknownWrites()).toEqual([]);

    // Logout then same-user re-login: late error from pre-logout request cannot recreate stale lock.
    const preLogoutCfg: GuardedWriteConfig = { url: 'bills', method: 'post', data: { amount: 10 }, headers: {} };
    prepareGuardedWrite(preLogoutCfg, () => 'pre-logout-late-0001');
    clearUserUnknownWrites();
    // Same user logs back in immediately.
    mockUser.username = 'multi-tab-user';
    recordUnknownWrite(preLogoutCfg);
    expect(listUnknownWrites()).toEqual([]);

    // Reconcile aborted mid-flight by logout does not touch storage or report stale items.
    const preLogout2: GuardedWriteConfig = { url: 'bills', method: 'post', data: { amount: 20 }, headers: {} };
    prepareGuardedWrite(preLogout2, () => 'mid-reconcile-op-001');
    recordUnknownWrite(preLogout2);
    const midResult = await reconcileWriteOperations({
        getWriteOperationStatus: async (key) => {
            clearUserUnknownWrites();
            return { data: { success: true, result: { operationKey: key, state: 'completed', reviewed: false, receipt: { method: 'POST', path: '/api/bills', statusCode: 200 } } } };
        }
    });
    expect(midResult).toEqual({ items: [], autoClearedCount: 0, hadError: false, errorMessage: null });
    expect(listUnknownWrites()).toEqual([]);

    // Session logout during pending-list await aborts before querying individual keys or reporting errors.
    const statusSpy = jest.fn(async (key: string) => ({
        data: { success: true, result: { operationKey: key, state: 'not-found' as const, reviewed: false, receipt: null } }
    }));
    const preLogout3: GuardedWriteConfig = { url: 'bills', method: 'post', data: { amount: 30 }, headers: {} };
    prepareGuardedWrite(preLogout3, () => 'pending-logout-op-01');
    recordUnknownWrite(preLogout3);
    const pendingLogoutRes = await reconcileWriteOperations({
        getPendingWriteOperations: async () => {
            clearUserUnknownWrites();
            return { data: { success: true, result: ['pending-logout-op-01'] } };
        },
        getWriteOperationStatus: statusSpy
    }, { includeServerPending: true });
    expect(pendingLogoutRes).toEqual({ items: [], autoClearedCount: 0, hadError: false, errorMessage: null });
    expect(statusSpy).not.toHaveBeenCalled();

    const pendingLogoutErr = await reconcileWriteOperations({
        getPendingWriteOperations: async () => {
            clearUserUnknownWrites();
            throw new Error('late pending error');
        },
        getWriteOperationStatus: statusSpy
    }, { includeServerPending: true });
    expect(pendingLogoutErr).toEqual({ items: [], autoClearedCount: 0, hadError: false, errorMessage: null });
});

test('maps guarded write paths to resource labels and platform routes, and startup helper skips empty queues', async () => {
    const cases: Array<[string, string, string, string]> = [
        ['/api/bills/12?x=1', 'Transactions', '/transaction/list', '/transaction/list'],
        ['/api/accounts', 'Accounts', '/account/list', '/account/list'],
        ['/api/categories/5', 'Transaction Categories', '/category/list', '/category/all'],
        ['/api/tags', 'Transaction Tags', '/tag/list', '/tag/list'],
        ['/api/budgets/9', 'Budget Management', '/budget/list', '/budgets'],
        ['/api/templates', 'Transaction Templates', '/template/list', '/template/list'],
        ['/api/investments/1', 'Investment cash flow', '/statistics/investment', '/statistics/investment'],
        ['/api/category-rules/3', 'Rule Center', '/pairing/list', '/category/all'],
        ['/api/account-rules', 'Rule Center', '/pairing/list', '/account/rules'],
        ['/api/unknown', 'Transactions', '/transaction/list', '/transaction/list']
    ];
    for (const [path, label, desktopPath, mobilePath] of cases) {
        expect(resolveWriteOperationResourceLabel(path)).toBe(label);
        expect(resolveWriteOperationTarget(path, 'desktop')).toEqual({ path: desktopPath });
        expect(resolveWriteOperationTarget(path, 'mobile')).toBe(mobilePath);
    }
    await expect(reconcileUnknownWritesOnStartup()).resolves.toBeNull();
    // Non-empty local queue triggers startup reconciliation without throwing even when services fail.
    const pendingCfg: GuardedWriteConfig = { url: 'bills', method: 'post', data: { amount: 5 }, headers: {} };
    prepareGuardedWrite(pendingCfg, () => 'startup-reconcile-01');
    recordUnknownWrite(pendingCfg);
    const startupResult = await reconcileUnknownWritesOnStartup();
    expect(startupResult === null || startupResult.hadError).toBe(true);
    clearUnknownWrite('startup-reconcile-01');
});
