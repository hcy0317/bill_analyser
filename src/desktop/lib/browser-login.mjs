import { randomBytes, createHash } from 'node:crypto';
import { normalizeOrigin } from './profiles.mjs';

export function createBrowserLogin({ fetcher = fetch, openExternal, now = Date.now }) {
    let active;
    const cancel = () => { active?.controller.abort(); active = undefined; };
    const post = async (flow, path, body) => {
        const response = await fetcher(flow.origin + '/api/auth/desktop/' + path, {
            method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body),
            redirect: 'error', signal: AbortSignal.any([flow.controller.signal, AbortSignal.timeout(10000)])
        });
        if (!response.ok) throw Error('桌面授权不可用，请重新发起登录');
        const result = await response.json();
        if (!result.success || !result.result || active !== flow) throw Error('桌面授权已失效');
        return result.result;
    };
    return {
        cancel,
        async start(value) {
            if (active) throw Error('请先取消当前授权');
            const flow = { origin: normalizeOrigin(value), verifier: randomBytes(32).toString('base64url'), controller: new AbortController(), expires: now() + 300000, nextPoll: now() + 3000 };
            active = flow;
            try {
                const result = await post(flow, 'start', { challenge: createHash('sha256').update(flow.verifier).digest('base64url') });
                if (!/^[\w-]{43}$/.test(result.requestId) || !/^[A-F0-9]{12}$/.test(result.userCode)) throw Error('无效的授权响应');
                flow.requestId = result.requestId;
                await openExternal(flow.origin + '/desktop.html#/desktop-authorize?request=' + flow.requestId);
                return { userCode: result.userCode, expiresIn: 300 };
            } catch (error) { if (active === flow) cancel(); throw error; }
        },
        async poll() {
            const flow = active;
            if (!flow || now() >= flow.expires) { cancel(); throw Error('桌面授权已到期'); }
            if (now() < flow.nextPoll) return { pending: true };
            flow.nextPoll = now() + 3000;
            try {
                const proof = { requestId: flow.requestId, verifier: flow.verifier };
                const result = await post(flow, 'status', proof);
                if (result.approved !== true) return { pending: true };
                active = undefined;
                return { origin: flow.origin, proof };
            } catch (error) { if (active === flow) cancel(); throw error; }
        }
    };
}
