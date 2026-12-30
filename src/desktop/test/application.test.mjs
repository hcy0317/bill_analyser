import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, rm, stat, utimes } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { startDesktop } from '../lib/application.mjs';

test('remote windows have no bridge; local IPC is sender and frame bound',async()=>{
 const dir=await mkdtemp(path.join(tmpdir(),'bill-desktop-app-'));
 const windows=[],handlers={},appEvents={},sessions=[];let menu;
 class BrowserWindow {
  constructor(options){this.options=options;this.events={};this.webContents={mainFrame:{url:''},getURL:()=>this.url,executeJavaScript:async code=>this.code=code,on:(name,callback)=>this.events[name]=callback,setWindowOpenHandler:fn=>this.popup=fn};windows.push(this);}
  async loadURL(url){this.url=url;this.webContents.mainFrame.url=url;}
  isDestroyed(){return !!this.destroyed;}show(){this.shown=true;}focus(){this.focused=true;}
 }
 const electron={app:{getPath:()=>dir,on:(k,v)=>appEvents[k]=v},BrowserWindow,ipcMain:{handle:(k,v)=>handlers[k]=v},Menu:{buildFromTemplate:v=>v,setApplicationMenu:v=>menu=v},session:{fromPartition:partition=>{const s={partition,webRequest:{onBeforeRequest:(_filter,fn)=>s.before=fn,onCompleted:(_filter,fn)=>s.completed=fn,onErrorOccurred:(_filter,fn)=>s.failed=fn},setPermissionRequestHandler:fn=>s.request=fn,setPermissionCheckHandler:fn=>s.check=fn};sessions.push(s);return s;}}};
 const oldFetch=globalThis.fetch,oldNow=Date.now;let now=0,approved=false,external;
 Date.now=()=>now;
 electron.shell={openExternal:async url=>external=url};
 globalThis.fetch=async url=>url.endsWith('/api/system/cluster')?new Response(null,{status:404}):({ok:true,json:async()=>({success:true,result:url.endsWith('/start')?{requestId:'a'.repeat(43),userCode:'AABBCCDDEEFF'}:{approved}})});
 try{
 const app=await startDesktop(electron,dir),launcher=windows[0];
 const event={sender:launcher.webContents,senderFrame:launcher.webContents.mainFrame};
 assert.deepEqual(await handlers['profiles:list'](event),[]);
 for(const bad of [{},{sender:{}},{sender:launcher.webContents,senderFrame:{url:launcher.url}}])assert.throws(()=>handlers['profiles:list'](bad));
 let list=await handlers['profiles:save'](event,{name:'Local',primary:'http://localhost:18083',standby:''});
 const id=list[0].id;list=await handlers['profiles:save'](event,{...list[0],name:'Renamed'});assert.equal(list.length,1);
 await assert.rejects(()=>handlers['login:start'](event,'missing'));
 assert.equal((await handlers['login:start'](event,id)).userCode,'AABBCCDDEEFF');assert.match(external,/desktop-authorize/);
 now=3000;assert.deepEqual(await handlers['login:poll'](event),{pending:true});
 approved=true;now=6000;assert.deepEqual(await handlers['login:poll'](event),{pending:false});
 const authorized=windows.pop();assert.match(authorized.code,/__billDesktopProof/);assert.equal(authorized.options.webPreferences.preload,undefined);
 assert.equal(await handlers['login:cancel'](event),true);
 assert.equal(await handlers['profiles:open'](event,id),true);
 const remote=windows[1];assert.equal(remote.options.webPreferences.preload,undefined);assert.equal(remote.options.webPreferences.nodeIntegration,false);assert.equal(remote.options.webPreferences.sandbox,true);assert.equal(remote.options.webPreferences.contextIsolation,true);assert.equal(remote.options.webPreferences.webSecurity,true);
 assert.deepEqual(remote.popup({url:'https://evil.test'}),{action:'deny'});assert.deepEqual(launcher.popup(),{action:'deny'});
 let prevented=0;const e={preventDefault:()=>prevented++};
 remote.events['will-navigate'](e,'https://evil.test');remote.events['will-redirect'](e,'https://evil.test');remote.events['will-navigate'](e,'http://localhost:18083/desktop.html');remote.events['will-attach-webview'](e);assert.equal(prevented,3);
 launcher.events['will-navigate'](e,launcher.url);launcher.events['will-navigate'](e,'https://evil.test');assert.equal(prevented,4);
 let permission;sessions[0].request(null,'camera',v=>permission=v);assert.equal(permission,false);assert.equal(sessions[0].check(),false);
 const cluster={ledgerId:'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa',nodeId:'primary',managed:true,activeNodeId:'primary',epoch:2,inRecovery:false,writable:true,publicOrigin:'https://bill.example'};
 await assert.rejects(()=>handlers['profiles:inspect-standby'](event,id),/未配置/);
 await handlers['profiles:save'](event,{...list[0],standby:'http://localhost:18084'});
 await assert.rejects(()=>handlers['profiles:open'](event,id),/不支持/);
 let standby={...cluster,nodeId:'standby',activeNodeId:'standby',epoch:3};
 globalThis.fetch=async url=>new Response(JSON.stringify({success:true,result:url.startsWith('http://localhost:18084')?standby:cluster}));
 await handlers['profiles:open'](event,id);
 assert.equal((await handlers['profiles:list'](event))[0].ledgerId,cluster.ledgerId);
 const configFile=path.join(dir,'servers.json');
 await utimes(configFile,1,1);
 const unchangedTime=(await stat(configFile)).mtimeMs;
 await handlers['profiles:open'](event,id);
 assert.equal((await stat(configFile)).mtimeMs,unchangedTime,'unchanged cluster identity must not rewrite servers.json');
 cluster.epoch=1;
 await assert.rejects(()=>handlers['profiles:open'](event,id),/版本落后/);
 cluster.epoch=2;
 await assert.rejects(()=>handlers['profiles:open-standby'](event,{id,reviewed:true}),/先核验/);
 standby.writable=false;assert.equal((await handlers['profiles:inspect-standby'](event,id)).writable,false);
 standby.writable=true;
 sessions[0].before({id:1,method:'POST'},()=>{});
 assert.equal((await handlers['profiles:inspect-standby'](event,id)).activeRequests,1);
 sessions[0].failed({id:1});assert.equal((await handlers['profiles:inspect-standby'](event,id)).needsReview,true);
 await assert.rejects(()=>handlers['profiles:open-standby'](event,{id,reviewed:false}),/先核验/);
 sessions[0].before({id:2,method:'PATCH'},()=>{});sessions[0].completed({id:2,statusCode:200});
 await assert.rejects(()=>handlers['profiles:open-standby'](event,{id,reviewed:true}),/请求状态/);
 await handlers['profiles:inspect-standby'](event,id);standby.epoch++;
 await assert.rejects(()=>handlers['profiles:open-standby'](event,{id,reviewed:true}),/节点状态/);
 await handlers['profiles:inspect-standby'](event,id);
 assert.equal(await handlers['profiles:open-standby'](event,{id,reviewed:true}),true);
 assert.match(windows.at(-1).url,/18084/);
 assert.equal((await handlers['profiles:list'](event))[0].epoch,4);
 assert.throws(()=>handlers['profiles:list']({sender:remote.webContents,senderFrame:remote.webContents.mainFrame}));
 let cancelled=0;globalThis.fetch=async(url,options)=>{assert.equal(url,'http://localhost:18083/api/health/ready');assert.equal(options.redirect,'error');return {status:200,body:{cancel:async()=>cancelled++}};};
 assert.deepEqual(await handlers['profiles:probe'](event,'http://localhost:18083'),{ready:true,status:200});assert.equal(cancelled,1);
 globalThis.fetch=async()=>({status:503});assert.deepEqual(await handlers['profiles:probe'](event,'http://localhost:18083'),{ready:false,status:503});
 await assert.rejects(()=>handlers['profiles:open'](event,'missing'));
 assert.deepEqual(await handlers['profiles:remove'](event,id),[]);
 appEvents['second-instance']();assert.equal(launcher.shown,true);assert.equal(launcher.focused,true);menu[0].submenu[0].click();
 const count=windows.length;launcher.destroyed=true;app.showLauncher();assert.equal(windows.length,count+1);
 }finally{globalThis.fetch=oldFetch;Date.now=oldNow;await rm(dir,{recursive:true});}
});
