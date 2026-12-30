// Run explicitly with the workspace Playwright runtime; not part of Node unit discovery.
import { _electron as electron } from '../../web/node_modules/playwright-core/index.mjs';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { createServer } from 'node:http';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
const profile=await mkdtemp(path.join(tmpdir(),'bill-electron-smoke-'));
let challenge;
const serve=node=>async(req,res)=>{
 if(req.url==='/api/system/cluster'){res.setHeader('Content-Type','application/json');res.end(JSON.stringify({success:true,result:{ledgerId:'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa',nodeId:node,activeNodeId:node,epoch:node==='primary'?1:2,managed:true,inRecovery:false,writable:true,publicOrigin:'https://bill.example'}}));return;}
 if(req.url.startsWith('/api/auth/desktop/')){
  let raw='';for await(const chunk of req)raw+=chunk;const body=JSON.parse(raw);
  if(req.url.endsWith('/start')){challenge=body.challenge;assert.equal(body.verifier,undefined);}
  else assert.equal(createHash('sha256').update(body.verifier).digest('base64url'),challenge);
  res.setHeader('Content-Type','application/json');res.end(JSON.stringify({success:true,result:req.url.endsWith('/start')?{requestId:'a'.repeat(43),userCode:'AABBCCDDEEFF'}:{approved:true}}));return;
 }
 res.setHeader('Content-Type','text/html');res.end('<!doctype html><title>Isolated ledger fixture</title><h1>Ledger fixture</h1>');
};
const server=createServer(serve('primary')),standbyServer=createServer(serve('standby'));
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
await new Promise(resolve=>standbyServer.listen(0,'127.0.0.1',resolve));
const origin='http://127.0.0.1:'+server.address().port;
const standbyOrigin='http://127.0.0.1:'+standbyServer.address().port;
let app;
try{
 const env={...process.env};delete env.ELECTRON_RUN_AS_NODE;
 const packaged=process.argv.includes('--packaged');
 app=await electron.launch({executablePath:packaged?(process.env.BILL_DESKTOP_PACKAGE_EXE||path.join(root,'../../.runtime/electron/Bill Analyser Dev-win32-x64/Bill Analyser Dev.exe')):path.join(root,'node_modules/electron/dist/electron.exe'),args:[...(packaged?[]:[root]),'--user-data-dir='+profile],env});
 const window=await app.firstWindow();await window.locator('#name').fill('Smoke ledger');await window.locator('#primary').fill(origin);
 await window.locator('#standby').fill(standbyOrigin);
 await window.locator('button[type=submit]').click();await window.getByText('服务器配置已保存',{exact:true}).waitFor();
 const remotePromise=app.waitForEvent('window');await window.getByRole('button',{name:'连接',exact:true}).click();const remote=await remotePromise;await remote.getByText('Ledger fixture',{exact:true}).waitFor();
 assert.deepEqual(await remote.evaluate(()=>({bridge:typeof window.billDesktop,require:typeof window.require,process:typeof window.process})),{bridge:'undefined',require:'undefined',process:'undefined'});
 const prefs=await app.evaluate(({BrowserWindow})=>BrowserWindow.getAllWindows().map(w=>({url:w.webContents.getURL(),prefs:w.webContents.getLastWebPreferences()})));
 const page=prefs.find(p=>p.url.startsWith(origin));assert.equal(page.prefs.sandbox,true);assert.equal(page.prefs.nodeIntegration,false);assert.equal(page.prefs.contextIsolation,true);
 if(!packaged){
 await app.evaluate(({shell})=>{shell.openExternal=async url=>{Object.assign(globalThis,{testExternalUrl:url});};});
 const nativePromise=app.waitForEvent('window');await window.getByRole('button',{name:'浏览器登录',exact:true}).click();await window.getByText('AABBCCDDEEFF',{exact:true}).waitFor();
 const native=await nativePromise;await native.waitForFunction(()=>Boolean(window.__billDesktopProof));
 const proof=await native.evaluate(()=>window.__billDesktopProof);
 assert.equal(createHash('sha256').update(proof.verifier).digest('base64url'),challenge);assert.equal(proof.requestId,'a'.repeat(43));
 assert.equal(native.url(),origin+'/desktop.html#/native-session');
 assert.equal(await app.evaluate(()=>globalThis.testExternalUrl),origin+'/desktop.html#/desktop-authorize?request='+'a'.repeat(43));
 assert.deepEqual(await native.evaluate(()=>[typeof window.require,typeof window.billDesktop]),['undefined','undefined']);
 }
 window.once('dialog',dialog=>dialog.accept());const standbyWindow=app.waitForEvent('window');await window.getByRole('button',{name:'核验备用',exact:true}).click();const backup=await standbyWindow;await backup.getByText('Ledger fixture',{exact:true}).waitFor();assert.equal(backup.url(),standbyOrigin+'/desktop.html');
 await window.setViewportSize({width:560,height:760});assert.equal(await window.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),true);
 await window.screenshot({path:path.join(root,'../../.cyaness/reports/r6-electron-launcher.png'),fullPage:true});
 console.log('PASS actual Electron launcher, saved profile, isolated remote window and no remote Node/IPC bridge');
}finally{if(app)await app.close();await new Promise(resolve=>server.close(resolve));await new Promise(resolve=>standbyServer.close(resolve));await rm(profile,{recursive:true});}
