import { test, expect } from '@playwright/test';
for(const width of [390,1440])test(`browser approval at ${width}px is explicit and neutral`,async({page},info)=>{
 await page.setViewportSize({width,height:900});
 await page.addInitScript(()=>{localStorage.setItem('ebk_user_token','synthetic');localStorage.setItem('ebk_last_login_time',String(Date.now()));localStorage.setItem('ebk_user_info',JSON.stringify({uid:'1',username:'fixture',language:'zh_Hans',defaultCurrency:'CNY'}));});
 const writes:unknown[]=[];
 await page.route('**/api/**',async route=>{
 const path=new URL(route.request().url()).pathname;let result:unknown=[];
 if(path==='/api/auth/desktop/request')result={clientName:'Bill Analyser Desktop'};
 if(path==='/api/auth/desktop/approve'){writes.push(route.request().postDataJSON());result=true;}
 await route.fulfill({json:{success:true,result,data:result}});
 });
 await page.goto('/desktop.html#/desktop-authorize?request='+'a'.repeat(43));
 await expect(page.getByRole('heading',{name:'授权桌面客户端'})).toBeVisible();
 await expect(page.getByRole('button',{name:'允许登录'})).toBeDisabled();expect(writes).toEqual([]);
 await page.getByLabel('客户端核对码').fill('AABBCCDDEEFF');
 await expect(page.getByRole('button',{name:'允许登录'})).toBeEnabled();
 await page.getByRole('heading',{name:'授权桌面客户端'}).click();
 await page.screenshot({path:info.outputPath('approval.png')});
 await page.getByRole('button',{name:'允许登录'}).click();
 await expect(page.getByRole('status').filter({hasText:'已授权'})).toBeVisible();
 expect(writes).toEqual([{requestId:'a'.repeat(43),userCode:'AABBCCDDEEFF',approve:true}]);
 expect(await page.locator('.v-alert').count()).toBe(0);
 expect(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth)).toBe(true);
});
test('browser login continuation and native in-memory proof',async({page})=>{
 await page.route('**/api/**',async route=>{
 const path=new URL(route.request().url()).pathname;let result:unknown=[];
 if(path==='/api/auth/desktop/exchange'){expect(route.request().postDataJSON()).toEqual({requestId:'a'.repeat(43),verifier:'b'.repeat(43)});result={token:'new-access',refreshToken:'new-refresh',need2FA:false,user:{uid:'1',username:'fixture',language:'zh_Hans',defaultCurrency:'CNY'}};}
 await route.fulfill({json:{success:true,result,data:result}});
 });
 await page.goto('/desktop.html#/desktop-authorize?request='+'a'.repeat(43));
 await page.getByRole('link',{name:'登录后继续'}).click();await expect(page).toHaveURL(/login\?desktopRequest=/);
 await page.goto('/desktop.html#/native-session');
 await page.evaluate(()=>{Object.assign(window,{__billDesktopProof:{requestId:'a'.repeat(43),verifier:'b'.repeat(43)}});window.dispatchEvent(new Event('bill-desktop-proof'));});
 await page.getByRole('button',{name:'继续登录',exact:true}).click();
 await expect.poll(()=>page.evaluate(()=>localStorage.getItem('ebk_user_token'))).toBe('new-access');
 expect(await page.evaluate(()=>localStorage.getItem('ebk_user_refresh_token'))).toBe('new-refresh');
 expect(await page.evaluate(()=>Object.hasOwn(window,'__billDesktopProof'))).toBe(false);
});
