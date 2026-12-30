import { test, expect } from '@playwright/test';
for (const mobile of [false,true]) {
    test(`${mobile ? 'mobile' : 'desktop'} actual allocation conflict and explicit unlink`, async ({page},info) => {
        await page.setViewportSize({width:mobile?390:1280,height:1000});
        await page.emulateMedia({colorScheme:mobile?'dark':'light'});
        await page.addInitScript(() => {
            localStorage.setItem('ebk_user_token','allocation-synthetic-only'); localStorage.setItem('ebk_last_login_time',String(Date.now()));
            localStorage.setItem('ebk_user_info',JSON.stringify({uid:'1',username:'fixture',language:'zh_Hans',defaultCurrency:'CNY'}));
        });
        let version=1,linked=false,conflict=true;
        const writes:string[]=[];
        const amounts=()=>({matchedAmountCents:linked?6000:0,remainingAmountCents:linked?4000:10000,overpaymentCents:0});
        const report=()=>({occurrenceId:1,version,amounts:amounts(),matches:linked?[{id:1,billId:7,billIdentity:7,amountCents:6000,effect:'payment',active:true,evidenceState:'valid',billSnapshot:{description:'合成实际租金'}}]:[],hasMoreMatches:false});
        await page.route('**/api/**',async route=>{
            const req=route.request(),url=new URL(req.url()); let result:unknown=[];
            if(req.method()!=='GET') writes.push(url.pathname);
            if(url.pathname==='/api/templates/occurrences') result=[{id:1,version,status:'to_match',amountCents:10000,expectedDate:'2026-10-01',occurrenceDate:'2026-10-01',templateSnapshot:{name:'合成关联期次',sourceCurrency:'CNY'},...amounts()}];
            else if(url.pathname==='/api/templates/occurrences/1/bills') result={items:[{id:7,version:4,date:'2026-10-01',description:'合成实际租金',currency:'CNY',amountCents:6000,availableAmountCents:linked?0:6000,paymentEligible:!linked,refundEligible:false,alreadyLinked:linked}],hasMore:false};
            else if(url.pathname==='/api/templates/occurrences/1/matches') {
                if(req.method()==='POST') {
                    const body=req.postDataJSON(); expect(body.amountCents).toBe(6000); expect(body.expectedBillVersion).toBe(4); expect(body.expectedVersion).toBe(version);
                    expect(body.operationKey).toBeTruthy();
                    if(conflict) { conflict=false; version++; await route.fulfill({status:409,json:{success:false,error:'Occurrence changed'}}); return; }
                    linked=true; version++;
                }
                result=report();
            } else if(url.pathname==='/api/templates/occurrences/1/matches/1') { expect(req.method()).toBe('DELETE'); linked=false;version++;result=report(); }
            else if(url.pathname.includes('/user/profile')) result={uid:'1',username:'fixture',language:'zh_Hans',defaultCurrency:'CNY'};
            else if(url.pathname.includes('categories')) result={};
            else if(url.pathname.includes('exchange')) result={baseCurrency:'CNY',exchangeRates:[]};
            await route.fulfill({json:{success:true,result,data:result}});
        });
        const errors:string[]=[];page.on('pageerror',e=>errors.push(e.message));
        await page.goto(`${mobile?'/mobile.html#!':'/desktop.html#'}/action-center`);
        const panel=page.getByTestId('schedule-occurrences');
        await panel.getByText('实际账单关联',{exact:true}).click();
        const editor=page.getByTestId('occurrence-matches');await expect(editor).toBeVisible();
        await editor.getByText('请选择',{exact:true}).click();
        const amount=editor.locator('input[inputmode="decimal"]');await expect(amount).toHaveValue('60.00');
        await editor.getByText('关联实际账单',{exact:true}).click();
        await expect(editor.getByRole('alert')).toBeVisible();await expect(amount).toHaveValue('60.00');
        await editor.getByText('刷新',{exact:true}).click();await editor.getByText('关联实际账单',{exact:true}).click();
        await expect(editor.getByText(/计划剩余: 40.00/)).toBeVisible();
        await editor.screenshot({path:info.outputPath('actual-allocation.png')});
        await editor.getByText('解除关联',{exact:true}).click();expect(linked).toBe(true);
        await expect(editor.getByText(/实际账单将保留/)).toBeVisible();
        await editor.getByText('确认解绑',{exact:true}).click();
        await expect(editor.getByText(/计划剩余: 100.00/)).toBeVisible();
        await editor.screenshot({path:info.outputPath('allocation-unlinked.png')});
        expect(writes).toEqual(['/api/templates/occurrences/1/matches','/api/templates/occurrences/1/matches','/api/templates/occurrences/1/matches/1']);
        expect(errors).toEqual([]);expect(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth)).toBe(true);
    });
}
