import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { randomUUID } from 'node:crypto';
import { normalizeOrigin, normalizeProfile, partitionFor, canNavigate, readProfiles, saveProfiles } from './profiles.mjs';
import { createBrowserLogin } from './browser-login.mjs';
import {fetchCluster,checkClusterTarget,monitorMutations} from './failover.mjs';

export async function startDesktop({ app, BrowserWindow, ipcMain, Menu, session, shell }, root) {
    const file = path.join(app.getPath('userData'), 'servers.json');
    const localPage = pathToFileURL(path.join(root, 'ui/index.html')).href;
    let launcher;
    const monitors=new Map(),activeOrigins=new Map(),standbyPlans=new Map();
    let configWrites=Promise.resolve();
    const updateProfiles=updater=>{
        const result=configWrites.then(async()=>{
            const list=await readProfiles(file);
            const next=updater(list);
            // Updaters replace changed profiles. Keep the serialized re-read even on a no-op.
            if(next.length!==list.length || next.some((item,index)=>item!==list[index]))await saveProfiles(file,next);
            return next;
        });
        configWrites=result.then(()=>undefined,()=>undefined);return result;
    };
    const findProfile=async id=>{const profile=(await readProfiles(file)).find(p=>p.id===id);if(!profile)throw Error('服务器配置不存在');return profile;};
    const pin=async(profile,metadata,target)=>{
        if(!metadata){if(profile.ledgerId || profile.standby)throw Error('服务器不支持同账本容灾核验');return;}
        await updateProfiles(list=>list.map(current=>{
            if(current.id!==profile.id)return current;
            if(current.primary!==profile.primary || current.standby!==profile.standby)throw Error('服务器配置已变化，请重新核验');
            const identity=checkClusterTarget(current,metadata,target,{allowReadOnly:target==='primary'});
            if(Object.entries(identity).every(([key,value])=>current[key]===value))return current;
            return {...current,...identity};
        }));
    };
    const browserLogin = createBrowserLogin({ openExternal: url => shell.openExternal(url) });
    const openRemote = async (origin, name, proof) => {
        const isolated = session.fromPartition(partitionFor(origin));
        if(!monitors.has(origin))monitors.set(origin,monitorMutations(isolated,origin));
        isolated.setPermissionRequestHandler((_webContents, _permission, callback) => callback(false));
        isolated.setPermissionCheckHandler(() => false);
        const remote = new BrowserWindow({ width: 1280, height: 900, minWidth: 800, title: name + ' · Bill Analyser', webPreferences: { partition: partitionFor(origin), contextIsolation: true, sandbox: true, nodeIntegration: false, webSecurity: true, allowRunningInsecureContent: false } });
        remote.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
        for (const eventName of ['will-navigate', 'will-redirect']) remote.webContents.on(eventName, (event, url) => { if (!canNavigate(origin, url)) event.preventDefault(); });
        remote.webContents.on('will-attach-webview', event => event.preventDefault());
        const target = origin + '/desktop.html' + (proof ? '#/native-session' : '');
        await remote.loadURL(target);
        if (proof) {
            if (remote.webContents.getURL() !== target) throw Error('客户端授权页面不匹配');
            // Only a short-lived proof enters page memory. No tokens, persistent
            // storage writes, remote preload or renderer-to-native bridge.
            await remote.webContents.executeJavaScript(`if(location.href===${JSON.stringify(target)}){window.__billDesktopProof=${JSON.stringify(proof)};window.dispatchEvent(new Event('bill-desktop-proof'));}`);
        }
    };
    const showLauncher = () => {
        if (launcher && !launcher.isDestroyed()) { launcher.show(); launcher.focus(); return launcher; }
        launcher = new BrowserWindow({ width: 840, height: 760, minWidth: 560, title: 'Bill Analyser · 服务器', webPreferences: { preload: path.join(root, 'preload.cjs'), contextIsolation: true, sandbox: true, nodeIntegration: false } });
        launcher.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
        launcher.webContents.on('will-navigate', (event, url) => { if (url !== localPage) event.preventDefault(); });
        launcher.loadURL(localPage);
        return launcher;
    };
    const authorize = event => {
        if (!launcher || event.sender !== launcher.webContents || event.senderFrame !== launcher.webContents.mainFrame || event.senderFrame.url !== localPage) throw Error('不允许的客户端请求');
    };
    const handlers = {
        'login:start': async id => {
            const profile = await findProfile(id),origin=activeOrigins.get(id)??profile.primary;
            await pin(profile,await fetchCluster(origin),origin===profile.standby?'standby':'primary');
            return browserLogin.start(origin);
        },
        'login:cancel': () => { browserLogin.cancel(); return true; },
        'login:poll': async () => {
            const result = await browserLogin.poll();
            if (result.pending) return { pending: true };
            await openRemote(result.origin, '桌面授权', result.proof);
            return { pending: false };
        },
        'profiles:list': () => readProfiles(file),
        'profiles:save': async value => {
            return updateProfiles(list=>{
                const existing=list.find(p=>p.id===value.id);
                const item=normalizeProfile({...existing,name:value.name,primary:value.primary,standby:value.standby,id:value.id||randomUUID()});
                const next=list.filter(p=>p.id!==item.id);next.push(item);return next;
            });
        },
        'profiles:remove': async id => updateProfiles(list=>list.filter(p=>p.id!==id)),
        'profiles:probe': async value => {
            const origin = normalizeOrigin(value);
            const response = await fetch(origin + '/api/health/ready', { redirect: 'error', signal: AbortSignal.timeout(5000) });
            await response.body?.cancel();
            return { ready: response.status === 200, status: response.status };
        },
        'profiles:open': async id => {
            const profile = await findProfile(id);
            await pin(profile,await fetchCluster(profile.primary),'primary');
            await openRemote(profile.primary, profile.name);
            activeOrigins.set(id,profile.primary);
            return true;
        },
        'profiles:inspect-standby': async id=>{
            standbyPlans.delete(id);const profile=await findProfile(id);
            if(!profile.standby)throw Error('未配置备用地址');
            const metadata=await fetchCluster(profile.standby);checkClusterTarget(profile,metadata,'standby',{allowReadOnly:true});
            const source=activeOrigins.get(id)??profile.primary,activity=monitors.get(source)?.snapshot()??{active:0,serial:0,uncertain:false};
            const writable=metadata.writable && !metadata.inRecovery && metadata.nodeId===metadata.activeNodeId;
            if(writable && !activity.active)standbyPlans.set(id,{metadata,source,serial:activity.serial});
            return {ledgerId:metadata.ledgerId,nodeId:metadata.nodeId,epoch:metadata.epoch,writable,activeRequests:activity.active,needsReview:activity.uncertain};
        },
        'profiles:open-standby': async value=>{
            const plan=standbyPlans.get(value?.id);
            if(value?.reviewed!==true || !plan)throw Error('请先核验备用节点并确认已核对未确定写入');
            const activity=monitors.get(plan.source)?.snapshot()??{active:0,serial:0};
            if(activity.active || activity.serial!==plan.serial)throw Error('账本请求状态已变化，请重新核验');
            standbyPlans.delete(value.id);
            const resume=monitors.get(plan.source)?.pause();
            try{
            const profile=await findProfile(value.id),metadata=await fetchCluster(profile.standby);
            if(!metadata || metadata.epoch!==plan.metadata.epoch || metadata.nodeId!==plan.metadata.nodeId)throw Error('备用节点状态已变化，请重新核验');
            await pin(profile,metadata,'standby');standbyPlans.delete(value.id);
            await openRemote(profile.standby,profile.name+' · 备用');activeOrigins.set(value.id,profile.standby);monitors.get(plan.source)?.reviewed();return true;
            }finally{resume?.();}
        }
    };
    for (const [channel, handler] of Object.entries(handlers)) ipcMain.handle(channel, (event, value) => { authorize(event); return handler(value); });
    Menu.setApplicationMenu(Menu.buildFromTemplate([
        { label: '服务器', submenu: [{ label: '选择服务器', click: showLauncher }, { role: 'quit' }] },
        { label: '编辑', submenu: [{ role: 'undo' }, { role: 'redo' }, { type: 'separator' }, { role: 'cut' }, { role: 'copy' }, { role: 'paste' }, { role: 'selectAll' }] },
        { label: '视图', submenu: [{ role: 'reload' }, { role: 'resetZoom' }, { role: 'zoomIn' }, { role: 'zoomOut' }, { role: 'togglefullscreen' }] }
    ]));
    app.on('second-instance', showLauncher);
    showLauncher();
    return { showLauncher };
}
