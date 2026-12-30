import { test,expect } from '@playwright/test';
import { closureVisualVariants, prepareClosureVisual, checkClosureKeyboard } from '../helpers/closure-visual-matrix';
for(const variant of closureVisualVariants) {
    const { mobile } = variant;
    test(`${variant.name} budget workspace retains source operations`,async({page},info)=>{
        await prepareClosureVisual(page, variant);
        await page.addInitScript(()=>{localStorage.setItem('ebk_user_token','budget-workspace-synthetic');localStorage.setItem('ebk_last_login_time',String(Date.now()));localStorage.setItem('ebk_user_info',JSON.stringify({uid:'1',username:'fixture',language:'zh_Hans',defaultCurrency:'CNY'}));});
        const now=new Date(),start=`${now.getFullYear()}-${String(now.getMonth()+1).padStart(2,'0')}-01`,end=`${now.getFullYear()}-${String(now.getMonth()+1).padStart(2,'0')}-${new Date(now.getFullYear(),now.getMonth()+1,0).getDate()}`;
        const parent={id:1,name:'生活预算',category:'生活',sub_category:'',category_id:'1',type:3,period_type:'monthly',currency:'CNY',amount_cents:10000,start_date:start,end_date:end,enabled:true};
        const child={...parent,id:2,name:'房租预算',sub_category:'房租',category_id:'2',amount_cents:6000};
        let forecastCalls=0,historyCalls=0;const writes:unknown[]=[];const executionQueries:URL[]=[],forecastQueries:URL[]=[];
        await page.route('**/api/**',async route=>{
            const req=route.request(),url=new URL(req.url());let result:unknown=[];
            if(req.method()!=='GET'){expect(url.pathname).toBe('/api/budgets/import');writes.push(req.postDataJSON());result={created:1,updated:0,errors:0,error_details:[]};}
            else if(url.pathname==='/api/budgets/'||url.pathname==='/api/budgets')result=[parent,child].map(row=>({...row,period_type:url.searchParams.get('period_type')||'monthly'}));
            else if(url.pathname==='/api/budgets/execution'){executionQueries.push(url);result={items:[parent,child].map(row=>({...row,budget_amount_cents:row.amount_cents,spent_amount_cents:4000,remaining_amount_cents:row.amount_cents-4000,execution_rate:40,is_over_budget:false,actual_breakdown:{complete:true,currencies:[{currency:'CNY',amount_cents:4000,count:1}],unknown_count:0,excluded_count:0}})),summary:{currency:'CNY',complete:true,total_budget_cents:10000,total_spent_cents:4000}};}
            else if(url.pathname==='/api/budgets/forecast'){forecastCalls++;forecastQueries.push(url);result={items:[{category:'生活',category_info:{id:1},forecast_amount_cents:5000,current_spent_cents:4000,average_amount_cents:4500,budget_amount_cents:10000}],summary:{},period_start:start,period_end:end};}
            else if(url.pathname==='/api/budgets/history'){historyCalls++;result={items:[{id:1,budget_id:1,name:'生活历史',category:'生活',period_type:'monthly',currency:'CNY',period_start:start,period_end:end,budget_amount_cents:10000,spent_amount_cents:4000}],summary:{count:1}};}
            else if(url.pathname==='/api/budgets/export')result=[parent,child];
            else if(url.pathname.includes('/user/profile'))result={uid:'1',username:'fixture',language:'zh_Hans',defaultCurrency:'CNY'};
            else if(url.pathname.includes('categories'))result={3:[{id:'1',name:'生活',type:3,subCategories:[{id:'2',parentId:'1',name:'房租',type:3}]}]};
            else if(url.pathname.includes('exchange'))result={baseCurrency:'CNY',exchangeRates:[]};
            await route.fulfill({json:{success:true,result,data:result}});
        });
        const errors:string[]=[];page.on('pageerror',error=>errors.push(error.message));
        await page.goto(mobile?'/mobile.html#!/budgets':'/desktop.html#/budget/list');
        await expect(page.getByTestId(`${mobile?'mobile':'desktop'}.budgets.page`)).toBeVisible();
        if (!mobile && variant.width === 900) {
            await expect(page.locator('.budget-workspace .v-navigation-drawer')).not.toHaveClass(/v-navigation-drawer--active/);
            await expect(page.locator('.budget-workspace .v-navigation-drawer__scrim')).not.toBeVisible();
        }
        await checkClosureKeyboard(page);
        if(!mobile){await expect(page.locator('.budget-sub-row').getByText('房租',{exact:true})).toBeVisible();await page.locator('.budget-table').screenshot({path:info.outputPath('child-budget-rows.png')});expect(writes).toEqual([]);return;}
        const tools=page.getByTestId('mobile-budget-tools');await expect(tools).toBeVisible();expect(forecastCalls).toBe(0);expect(historyCalls).toBe(0);
        await tools.getByText('历史预测',{exact:true}).click();await expect(tools.getByText('50.00',{exact:true})).toBeVisible();expect(forecastCalls).toBe(1);
        await tools.locator('select').nth(1).selectOption('moving_average');await expect.poll(()=>forecastQueries.at(-1)?.searchParams.get('forecast_strategy')).toBe('moving_average');
        await tools.locator('select').nth(2).selectOption('9');await expect.poll(()=>forecastQueries.at(-1)?.searchParams.get('months_history')).toBe('9');
        await tools.getByText('预算历史',{exact:true}).click();await expect(tools.getByText(/^生活历史/)).toBeVisible();expect(historyCalls).toBe(1);
        await tools.locator('select').first().selectOption('quarterly');await tools.getByText('应用周期',{exact:true}).click();await expect.poll(()=>executionQueries.at(-1)?.searchParams.get('period_type')).toBe('quarterly');
        await page.getByTestId('mobile.budgets.action.add').click();
        const edit=page.locator('.budget-edit-sheet');await expect(edit.getByRole('link',{name:/周期类型.*季度/})).toBeVisible();
        await expect(edit.locator('input[type=date]').first()).toHaveValue(executionQueries.at(-1)!.searchParams.get('start_date')!);
        await edit.getByText('取消',{exact:true}).click();await expect(edit).toBeHidden();expect(writes).toEqual([]);
        await tools.getByText('预算执行',{exact:true}).click();
        const download=page.waitForEvent('download');await tools.getByText('导出预算',{exact:true}).click();expect((await download).suggestedFilename()).toMatch(/^budgets_export_.*\.json$/);
        await tools.locator('input[type=file]').setInputFiles({name:'budgets.json',mimeType:'application/json',buffer:Buffer.from(JSON.stringify([parent]))});
        await expect(tools.getByText('已选择的预算记录: 1',{exact:true})).toBeVisible();expect(writes).toEqual([]);
        await tools.getByText('确认导入',{exact:true}).click();await expect.poll(()=>writes.length).toBe(1);expect(writes[0]).toEqual([expect.objectContaining({amount_cents:10000,currency:'CNY'})]);
        await page.getByTestId('mobile.budgets.page').screenshot({path:info.outputPath('mobile-budget-workspace.png')});
        await page.getByText('查看交易明细',{exact:true}).click();await expect(page).toHaveURL(/transaction\/list\?.*type=3/);
        expect(errors).toEqual([]);
    });
}
