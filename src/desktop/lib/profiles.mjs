import { readFile, writeFile, rename } from 'node:fs/promises';
import { createHash } from 'node:crypto';

export function normalizeOrigin(value) {
    if (typeof value !== 'string' || !value.trim() || /[\\\u0000-\u001f]/.test(value)) throw Error('请输入有效的服务器根地址');
    const url = new URL(value.trim());
    const local = ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname);
    if ((url.protocol !== 'https:' && !(local && url.protocol === 'http:')) || url.username || url.password || url.search || url.hash || url.pathname !== '/') throw Error('使用 HTTPS 根地址；仅本机开发服务允许 HTTP，不接受凭据、路径或查询参数');
    return url.origin;
}
export function normalizeProfile(value) {
    if (!value || typeof value.name !== 'string' || !value.name.trim() || value.name.trim().length > 80 || !/^[0-9a-f-]{36}$/i.test(value.id)) throw Error('无效的服务器配置');
    const primary = normalizeOrigin(value.primary), standby = value.standby ? normalizeOrigin(value.standby) : '';
    if (primary === standby) throw Error('主备地址不能相同');
    const profile={ id: value.id, name: value.name.trim(), primary, standby };
    if(value.ledgerId!==undefined){
        if(!/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(value.ledgerId) || !Number.isSafeInteger(value.epoch) || value.epoch<1 || (value.lastNodeId!==null && (typeof value.lastNodeId!=='string' || !/^[\w.-]{1,80}$/.test(value.lastNodeId))))throw Error('已保存的账本身份无效');
        Object.assign(profile,{ledgerId:value.ledgerId,epoch:value.epoch,lastNodeId:value.lastNodeId,identityOrigin:value.identityOrigin?normalizeOrigin(value.identityOrigin):null});
    }
    return profile;
}
function validateProfiles(value) {
    if (!Array.isArray(value) || value.length > 20) throw Error('最多保存 20 个服务器配置');
    const result = value.map(normalizeProfile);
    if (new Set(result.map(p => p.id)).size !== result.length) throw Error('服务器配置 ID 重复');
    return result;
}
export async function readProfiles(file) {
    try { return validateProfiles(JSON.parse(await readFile(file, 'utf8'))); }
    catch (error) { if (error.code === 'ENOENT') return []; throw error; }
}
export async function saveProfiles(file, value) {
    const profiles = validateProfiles(value);
    await writeFile(file + '.tmp', JSON.stringify(profiles, null, 2), { mode: 0o600 });
    await rename(file + '.tmp', file);
}
export function partitionFor(origin) { return 'persist:bill-' + createHash('sha256').update(normalizeOrigin(origin)).digest('hex'); }
export function canNavigate(origin, target) {
    try { return new URL(target).origin === normalizeOrigin(origin); } catch { return false; }
}
