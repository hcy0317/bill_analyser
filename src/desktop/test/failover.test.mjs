import {test} from 'node:test';import assert from 'node:assert/strict';
import {validateCluster,checkClusterTarget,fetchCluster,monitorMutations} from '../lib/failover.mjs';
const primary={ledgerId:'aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa',nodeId:'primary',managed:true,activeNodeId:'primary',epoch:2,inRecovery:false,writable:true,publicOrigin:'https://bill.example'};
test('standby needs a pinned ledger, writable active node and monotonic epoch',()=>{
 const profile={primary:'https://primary.example',standby:'https://standby.example'};
 assert.throws(()=>checkClusterTarget(profile,primary,'standby'));
 const pinned=checkClusterTarget(profile,primary,'primary');assert.equal(pinned.ledgerId,primary.ledgerId);
 const backup={...primary,nodeId:'standby',activeNodeId:'standby',epoch:3};assert.equal(checkClusterTarget({...profile,...pinned},backup,'standby').lastNodeId,'standby');
 for(const bad of [{...backup,ledgerId:'bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb'},{...backup,writable:false},{...backup,inRecovery:true},{...backup,epoch:1},{...backup,epoch:2},{...backup,publicOrigin:'https://other.example'},{...backup,managed:false}])assert.throws(()=>checkClusterTarget({...profile,...pinned},bad,'standby'));
 const current={...profile,...checkClusterTarget({...profile,...pinned},backup,'standby')};assert.equal(checkClusterTarget(current,backup,'standby').epoch,3);
 assert.throws(()=>validateCluster({...primary,epoch:1.5}));assert.throws(()=>validateCluster({...primary,ledgerId:'invalid'}));
});
test('cluster probe bounds data, rejects invalid envelopes and never redirects',async()=>{
 const fetcher=async(url,options)=>{assert.equal(url,'https://bill.example/api/system/cluster');assert.equal(options.redirect,'error');return new Response(JSON.stringify({success:true,result:primary}));};
 assert.deepEqual(await fetchCluster('https://bill.example',fetcher),primary);
 assert.equal(await fetchCluster('https://bill.example',async()=>new Response(null,{status:404})),null);
 for(const response of [new Response(null,{status:503}),new Response('{}'),new Response('invalid'),new Response('x'.repeat(65537))])await assert.rejects(()=>fetchCluster('https://bill.example',async()=>response));
 for(const field of ['nodeId','activeNodeId'])assert.throws(()=>validateCluster({...primary,[field]:12}));
 assert.throws(()=>validateCluster(null));
});
test('mutation monitor tracks only writes and never replays failures',()=>{
 const handlers={};const webRequest={onBeforeRequest:(_,fn)=>handlers.before=fn,onCompleted:(_,fn)=>handlers.done=fn,onErrorOccurred:(_,fn)=>handlers.error=fn};
 const monitor=monitorMutations({webRequest},'https://bill.example');let callbacks=0;
 handlers.before({id:1,method:'GET'},()=>callbacks++);handlers.done({id:1,statusCode:200});handlers.error({id:1});
 assert.deepEqual(monitor.snapshot(),{active:0,serial:0,uncertain:false});
 handlers.before({id:2,method:'POST'},()=>callbacks++);assert.equal(monitor.snapshot().active,1);
 assert.throws(()=>monitor.pause());
 handlers.done({id:2,statusCode:503});assert.equal(monitor.snapshot().uncertain,true);
 monitor.reviewed();assert.equal(monitor.snapshot().uncertain,false);
 const resume=monitor.pause();assert.throws(()=>monitor.pause());let cancelled;handlers.before({id:8,method:'POST'},value=>cancelled=value.cancel);assert.equal(cancelled,true);assert.equal(monitor.snapshot().active,0);resume();
 handlers.before({id:3,method:'DELETE'},()=>callbacks++);handlers.error({id:3});assert.equal(monitor.snapshot().uncertain,true);assert.equal(callbacks,3);
});
