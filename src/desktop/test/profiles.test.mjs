import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, readFile, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { normalizeOrigin, normalizeProfile, partitionFor, canNavigate, readProfiles, saveProfiles } from '../lib/profiles.mjs';

test('profiles accept HTTPS roots and local dev only, not credentials or arbitrary paths',()=>{
 assert.equal(normalizeOrigin('https://BILL.example:443/'),'https://bill.example');
 assert.equal(normalizeOrigin('http://127.0.0.1:18083'),'http://127.0.0.1:18083');
 assert.equal(normalizeOrigin('http://[::1]:18083/'),'http://[::1]:18083');
 for(const value of ['',null,{},'file:///C:/secret','javascript:alert(1)','http://remote.test','https://u:p@host','https://host/a','https://host/?key=secret','https://host/#token','https://host\\evil']) assert.throws(()=>normalizeOrigin(value));
 const p=normalizeProfile({id:'00000000-0000-4000-8000-000000000001',name:' Home ',primary:'https://bill.example',standby:'https://spare.example'});
 assert.equal(p.name,'Home');assert.equal(p.standby,'https://spare.example');
 assert.equal(normalizeProfile({...p,standby:''}).standby,'');
 for(const value of [null,{}, {...p,id:'../escape'},{...p,name:''},{...p,name:'x'.repeat(81)},{...p,standby:p.primary}])assert.throws(()=>normalizeProfile(value));
 assert.equal(partitionFor(p.primary),partitionFor(p.primary+'/'));
 assert.notEqual(partitionFor(p.primary),partitionFor(p.standby));
 assert.equal(canNavigate(p.primary,p.primary+'/desktop.html#/login'),true);
 for(const url of ['https://bill.example.evil/','https://spare.example/','file:///tmp/a','not-url'])assert.equal(canNavigate(p.primary,url),false);
});
test('profiles store only validated non-secret settings and reject corrupt files',async()=>{
 const dir=await mkdtemp(path.join(tmpdir(),'bill-profiles-')),file=path.join(dir,'profiles.json');
 try{
 assert.deepEqual(await readProfiles(file),[]);
 const p={id:'00000000-0000-4000-8000-000000000001',name:'local',primary:'http://localhost:18083',standby:''};
 await saveProfiles(file,[{...p,token:'DO-NOT-PERSIST'}]);assert.deepEqual(await readProfiles(file),[p]);assert.ok(!(await readFile(file,'utf8')).includes('DO-NOT-PERSIST'));
 await assert.rejects(()=>saveProfiles(file,[p,p]));await assert.rejects(()=>saveProfiles(file,Array(21).fill(p)));
 await writeFile(file,'bad json');await assert.rejects(()=>readProfiles(file));
 await writeFile(file,'{}');await assert.rejects(()=>readProfiles(file));
 }finally{await rm(dir,{recursive:true});}
});
