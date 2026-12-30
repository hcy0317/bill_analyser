import {test,expect} from '@playwright/test';
test('virtual platform authenticator enrolls then signs in through server-owned WebAuthn contracts',async({page},info)=>{
 const cdp=await page.context().newCDPSession(page);await cdp.send('WebAuthn.enable');await cdp.send('WebAuthn.addVirtualAuthenticator',{options:{protocol:'ctap2',transport:'internal',hasResidentKey:true,hasUserVerification:true,isUserVerified:true,automaticPresenceSimulation:true}});
 const user={uid:'1',username:'fixture',language:'zh_Hans',defaultCurrency:'CNY'};
 await page.addInitScript(user=>{if(sessionStorage.getItem('credential-seeded'))return;sessionStorage.setItem('credential-seeded','1');localStorage.setItem('ebk_user_token','synthetic');localStorage.setItem('ebk_last_login_time',String(Date.now()));localStorage.setItem('ebk_user_info',JSON.stringify(user));},user);
 let credentialId='',registered=false,exchanges=0;const writes:string[]=[];
 await page.route('**/api/**',async route=>{
 const request=route.request(),path=new URL(request.url()).pathname;let result:unknown=[];
 if(request.method()==='POST')writes.push(path);
 if(path==='/api/auth/methods')result={passkey:true,tailscale:false};
 else if(path==='/api/profile/credentials')result={passkeys:registered?[{id:credentialId,name:'Windows Hello'}]:[],tailscaleIdentity:null,trustedTailscaleIdentity:null,passkeyAvailable:true};
 else if(path==='/api/security/step-up/verify')result={stepUpToken:'synthetic-step'};
 else if(path==='/api/profile/passkeys/start')result={requestId:'r'.repeat(43),options:{publicKey:{challenge:'A'.repeat(43),rp:{id:'localhost',name:'Bill Analyser'},user:{id:'AQID',name:'fixture',displayName:'Fixture'},pubKeyCredParams:[{type:'public-key',alg:-7}],authenticatorSelection:{userVerification:'required'},attestation:'none'}}};
 else if(path==='/api/profile/passkeys/finish'){const body=request.postDataJSON();credentialId=body.credential.rawId;expect(body.credential.response.attestationObject).toBeTruthy();expect(body.credential.response.clientDataJSON).toBeTruthy();registered=true;result=true;}
 else if(path==='/api/auth/passkeys/start')result={requestId:'s'.repeat(43),options:{publicKey:{challenge:'B'.repeat(43),rpId:'localhost',allowCredentials:[{id:credentialId,type:'public-key'}],userVerification:'required'}}};
 else if(path==='/api/auth/passkeys/finish'){const credential=request.postDataJSON().credential;expect(credential.rawId).toBe(credentialId);expect(credential.response.signature).toBeTruthy();exchanges++;result={token:'passkey-session',refreshToken:'passkey-refresh',need2FA:false,user};}
 else if(path==='/api/profile')result=user;
 await route.fulfill({json:{success:true,result,data:result}});
 });
 await page.goto('/desktop.html#/user/settings?tab=securitySetting');const panel=page.locator('.server-credentials');await panel.getByRole('button',{name:'查看登录方式'}).click();
 expect(writes).toEqual([]);await panel.getByLabel('设备名称').fill('Windows Hello');await panel.getByLabel('当前密码',{exact:true}).fill('synthetic-password');await panel.getByRole('button',{name:'登记 Passkey / Windows Hello'}).click();
 await expect(panel.getByText('Windows Hello',{exact:true})).toBeVisible();await panel.screenshot({path:info.outputPath('credentials.png')});
 await page.evaluate(()=>{localStorage.removeItem('ebk_user_token');localStorage.removeItem('ebk_user_info');});
 await page.goto('/desktop.html#/login');await page.locator('input[autocomplete="username"]').fill('fixture');await page.getByRole('button',{name:'Passkey / Windows Hello 登录',exact:true}).click();
 await expect.poll(()=>exchanges).toBe(1);await expect.poll(()=>page.evaluate(()=>localStorage.getItem('ebk_user_token'))).toBe('passkey-session');
});

for(const mobile of [false,true])test(`${mobile?'mobile':'desktop dark'} credential removal requires explicit confirmation`,async({page},info)=>{
 await page.setViewportSize({width:mobile?390:1100,height:1000});await page.emulateMedia({colorScheme:'dark'});
 const user={uid:'1',username:'fixture',language:'zh_Hans',defaultCurrency:'CNY'};
 await page.addInitScript(user=>{localStorage.setItem('ebk_user_token','synthetic');localStorage.setItem('ebk_last_login_time',String(Date.now()));localStorage.setItem('ebk_user_info',JSON.stringify(user));},user);
 let removed=false;const writes:string[]=[];
 await page.route('**/api/**',async route=>{
 const path=new URL(route.request().url()).pathname;let result:unknown=[];
 if(route.request().method()==='POST')writes.push(path);
 if(path==='/api/profile/credentials')result={passkeys:removed?[]:[{id:'key',name:'原有设备'}],tailscaleIdentity:null,trustedTailscaleIdentity:'fixture@example.test',passkeyAvailable:true};
 else if(path==='/api/security/step-up/verify')result={stepUpToken:'step'};
 else if(path==='/api/profile/passkeys/remove'){expect(route.request().postDataJSON()).toEqual({id:'key',stepUpToken:'step'});removed=true;result=true;}
 else if(path==='/api/profile')result=user;
 await route.fulfill({json:{success:true,result,data:result}});
 });
 await page.goto(mobile?'/mobile.html#!/user/profile':'/desktop.html#/user/settings?tab=securitySetting');const panel=page.locator('.server-credentials');await panel.getByRole('button',{name:'查看登录方式'}).click();
 await panel.getByRole('button',{name:'移除',exact:true}).click();expect(writes).toEqual([]);
 await panel.getByRole('button',{name:'取消',exact:true}).click();expect(writes).toEqual([]);
 await panel.getByLabel('当前密码',{exact:true}).fill('synthetic');await panel.getByRole('button',{name:'移除',exact:true}).click();
 await panel.screenshot({path:info.outputPath('credential-confirmation.png')});await panel.getByRole('button',{name:'确认',exact:true}).click();await expect.poll(()=>removed).toBe(true);
 expect(writes).toEqual(['/api/security/step-up/verify','/api/profile/passkeys/remove']);
 expect(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth)).toBe(true);
});
