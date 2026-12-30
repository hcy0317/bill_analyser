import { test,expect } from '@playwright/test';
for(const mobile of [false,true]) {
    test(`${mobile?'mobile':'desktop'} due occurrence discovery and explicit matching workflow`,async({page},info)=>{
        await page.setViewportSize({width:mobile?390:1280,height:1000});
        await page.emulateMedia({colorScheme:mobile?'dark':'light'});
        await page.addInitScript(()=>{
            localStorage.setItem('ebk_user_token','occurrence-synthetic-only'); localStorage.setItem('ebk_last_login_time',String(Date.now()));
            localStorage.setItem('ebk_user_info',JSON.stringify({uid:'1',username:'fixture',language:'zh_Hans',defaultCurrency:'CNY'}));
        });
        let exists=false,conflict=true;
        const item={id:1,templateId:1,planIdentity:1,occurrenceDate:'2026-10-01',expectedDate:'2026-10-01',amountCents:12345,status:'pending',version:1,comment:'',templateSnapshot:{name:'合成租金期次',sourceCurrency:'CNY',utcOffset:480}};
        const writes:{path:string;body:Record<string,unknown>}[]=[];
        await page.route('**/api/**',async route=>{
            const req=route.request(),url=new URL(req.url()); let result:unknown=[];
            if(req.method()!=='GET') writes.push({path:url.pathname,body:req.postDataJSON()});
            if(url.pathname==='/api/templates/occurrences/discover') { const created=exists?0:1; exists=true; result={created,nextTemplateId:null,hasDateBacklog:false,invalidPlanIds:[]}; }
            else if(url.pathname==='/api/templates/occurrences/1') {
                if(conflict) { conflict=false; item.version=2; await route.fulfill({status:409,json:{success:false,error:'Occurrence changed'}}); return; }
                const body=req.postDataJSON(); expect(body.expectedVersion).toBe(item.version);
                Object.assign(item,body,{version:item.version+1}); result=item;
            } else if(url.pathname==='/api/templates/occurrences') result=exists && (url.searchParams.get('status')===item.status || (url.searchParams.get('status')==='active' && item.status!=='skipped'))?[item]:[];
            else if(url.pathname.includes('/user/profile')) result={uid:'1',username:'fixture',language:'zh_Hans',defaultCurrency:'CNY'};
            else if(url.pathname.includes('categories')) result={};
            else if(url.pathname.includes('exchange')) result={baseCurrency:'CNY',exchangeRates:[]};
            await route.fulfill({json:{success:true,result,data:result}});
        });
        const errors:string[]=[]; page.on('pageerror',error=>errors.push(error.message));
        await page.goto(`${mobile?'/mobile.html#!':'/desktop.html#'}/schedule/list`);
        const panel=page.getByTestId('schedule-occurrences'); await expect(panel).toBeVisible();
        await panel.getByText('检查到期计划',{exact:true}).click();
        await expect(panel.getByText(/^合成租金期次/)).toBeVisible(); await expect(panel.getByText(/123.45 CNY/)).toBeVisible();
        await panel.getByText('仅修改本期',{exact:true}).click();
        const amount=panel.locator('input[inputmode="decimal"]'); await amount.fill('120.25');
        await panel.getByText('保存',{exact:true}).click();
        await expect(panel.getByRole('alert')).toBeVisible(); await expect(amount).toHaveValue('120.25');
        await panel.getByText('刷新',{exact:true}).click(); await panel.getByText('保存',{exact:true}).click();
        await expect(panel.getByText(/120.25 CNY/)).toBeVisible(); expect(item.amountCents).toBe(12025);
        if(mobile) await panel.locator('select').selectOption('pending');
        else { await panel.locator('div[role="combobox"]').click(); await page.getByRole('option',{name:'待处理',exact:true}).click(); await expect(page.getByRole('listbox')).toBeHidden(); }
        await panel.getByText('确认并待匹配',{exact:true}).click(); await expect(panel.getByText(/^合成租金期次/)).toHaveCount(0);
        if(mobile) await panel.locator('select').selectOption('to_match');
        else { await panel.locator('div[role="combobox"]').click(); await page.getByRole('option',{name:'待匹配',exact:true}).click(); }
        if(!mobile) await expect(page.getByRole('listbox')).toBeHidden();
        await expect(panel.getByText(/^合成租金期次/)).toBeVisible();
        await panel.screenshot({path:info.outputPath('awaiting-match.png')});
        await panel.getByText('跳过本期',{exact:true}).click();
        expect(item.status).toBe('skipped');
        await page.goto(`${mobile?'/mobile.html#!':'/desktop.html#'}/action-center`);
        if(mobile) await page.reload();
        await expect(panel).toBeVisible();
        if(mobile) await panel.locator('select').selectOption('skipped');
        else { await panel.locator('div[role="combobox"]').click(); await page.getByRole('option',{name:'跳过',exact:true}).click(); }
        if(!mobile) await expect(page.getByRole('listbox')).toBeHidden();
        await expect(panel.getByText(/^合成租金期次/)).toBeVisible();
        await panel.getByText('恢复本期',{exact:true}).click();
        await expect.poll(()=>item.status).toBe('pending');
        if(mobile) await panel.locator('select').selectOption('pending');
        else { await panel.locator('div[role="combobox"]').click(); await page.getByRole('option',{name:'待处理',exact:true}).click(); }
        if(!mobile) await expect(page.getByRole('listbox')).toBeHidden();
        await expect(panel.getByText(/^合成租金期次/)).toBeVisible();
        await panel.screenshot({path:info.outputPath('action-center-occurrence.png')});
        expect(writes.every(write=>write.path.startsWith('/api/templates/occurrences'))).toBe(true);
        expect(errors).toEqual([]);
        expect(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth)).toBe(true);
    });
}
