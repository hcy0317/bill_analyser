import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createBrowserLogin } from '../lib/browser-login.mjs';

test('browser handoff keeps verifier private, binds origin, expires and cancels',async()=>{
 let now=0,opened='',approved=false,calls=[];
 const fetcher=async(url,options)=>{calls.push([url,JSON.parse(options.body)]);return {ok:true,json:async()=>({success:true,result:url.endsWith('/start')?{requestId:'b'.repeat(43),userCode:'AABBCCDDEEFF'}:{approved}})};};
 const flow=createBrowserLogin({fetcher,openExternal:async url=>opened=url,now:()=>now});
 const start=await flow.start('https://bill.example');
 assert.equal(start.userCode,'AABBCCDDEEFF');assert.equal(start.verifier,undefined);
 assert.equal(opened,'https://bill.example/desktop.html#/desktop-authorize?request='+ 'b'.repeat(43));
 await assert.rejects(()=>flow.start('https://bill.example'));
 now=3000;assert.deepEqual(await flow.poll(),{pending:true});
 assert.equal(calls[1][1].verifier.length,43);
 approved=true;now=6000;const result=await flow.poll();assert.equal(result.origin,'https://bill.example');assert.equal(result.proof.verifier,calls[1][1].verifier);
 await assert.rejects(()=>flow.poll());
 await flow.start('http://localhost:18083');flow.cancel();await assert.rejects(()=>flow.poll());
 await flow.start('https://bill.example');now+=300001;await assert.rejects(()=>flow.poll());
 await flow.start('https://bill.example');assert.deepEqual(await flow.poll(),{pending:true});flow.cancel();
});

test('browser handoff fails closed on redirects, invalid payloads and cancelled in-flight responses',async()=>{
 let resolveFetch,opened=0;
 const flow=createBrowserLogin({fetcher:()=>new Promise(resolve=>resolveFetch=resolve),openExternal:async()=>opened++});
 const pending=flow.start('https://bill.example');flow.cancel();resolveFetch({ok:true,json:async()=>({success:true,result:{requestId:'a'.repeat(43),userCode:'AABBCCDDEEFF'}})});
 await assert.rejects(()=>pending);assert.equal(opened,0);
 for(const response of [{ok:false},{ok:true,json:async()=>({success:false})},{ok:true,json:async()=>({success:true,result:{requestId:'evil'}})}]){
 const invalid=createBrowserLogin({fetcher:async(_url,options)=>{assert.equal(options.redirect,'error');return response;},openExternal:async()=>opened++});
 await assert.rejects(()=>invalid.start('https://bill.example'));
 }
});
