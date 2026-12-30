import { test,expect } from '@playwright/test';
for(const mobile of [false,true]) test(`${mobile?'mobile':'desktop'} does not expose or request legacy preset review`,async({page})=>{
 page.on('pageerror',error=>console.error('preset page error:',error.message));
 await page.setViewportSize({width:mobile?390:1440,height:1000});
 await page.addInitScript(()=>{localStorage.setItem('ebk_user_token','preset-review-synthetic');localStorage.setItem('ebk_last_login_time',String(Date.now()));localStorage.setItem('ebk_user_info',JSON.stringify({uid:'1',username:'fixture',language:'zh_Hans',defaultCurrency:'CNY'}));});
 const reviewRequests: string[]=[];
 await page.route('**/api/**',async route=>{
 const request=route.request(),path=new URL(request.url()).pathname;let result:unknown=[];
 if(path==='/api/categories/preset-review') reviewRequests.push(request.method());
 {expect(request.method()).toBe('GET');if(path.includes('profile')) result={uid:'1',username:'fixture',language:'zh_Hans',defaultCurrency:'CNY'};}
 await route.fulfill({json:{success:true,result,data:result}});
 });
 await page.goto(mobile?'/mobile.html#!/category/list?type=3':'/desktop.html#/category/list');
 await expect(page.getByTestId(mobile?'mobile.categories.page':'desktop.categories.action.add-primary')).toBeVisible();
 await expect(page.locator('.preset-review')).toHaveCount(0);
 expect(reviewRequests).toEqual([]);
});
