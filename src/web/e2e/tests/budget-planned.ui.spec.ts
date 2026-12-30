import { test,expect } from '@playwright/test';
for(const mobile of [false,true]) {
    test(`${mobile?'mobile':'desktop'} budget keeps actual and planned currency evidence separate`,async({page},info)=>{
        await page.setViewportSize({width:mobile?390:1280,height:1000});await page.emulateMedia({colorScheme:mobile?'dark':'light'});
        await page.addInitScript(()=>{
            localStorage.setItem('ebk_user_token','budget-synthetic-only');localStorage.setItem('ebk_last_login_time',String(Date.now()));
            localStorage.setItem('ebk_user_info',JSON.stringify({uid:'1',username:'fixture',language:'zh_Hans',defaultCurrency:'CNY'}));
        });
        const now=new Date(),start=`${now.getFullYear()}-${String(now.getMonth()+1).padStart(2,'0')}-01`;
        const end=`${now.getFullYear()}-${String(now.getMonth()+1).padStart(2,'0')}-${new Date(now.getFullYear(),now.getMonth()+1,0).getDate()}`;
        const budget={id:1,name:'生活计划预算',category:'生活',sub_category:'',category_id:'1',category_info:{id:'1',name:'生活',type:3},type:3,period_type:'monthly',currency:'CNY',amount_cents:10000,start_date:start,end_date:end,enabled:true};
        const writes:string[]=[];
        await page.route('**/api/**',async route=>{
            const request=route.request(),url=new URL(request.url());let result:unknown=[];
            if(request.method()!=='GET')writes.push(url.pathname);
            if(url.pathname==='/api/budgets/'||url.pathname==='/api/budgets')result=[budget];
            else if(url.pathname==='/api/budgets/execution'){
                expect(url.searchParams.get('currency_contract')).toBe('1');
                result={items:[{...budget,budget_amount_cents:10000,spent_amount_cents:null,remaining_amount_cents:null,execution_rate:null,is_over_budget:null,actual_breakdown:{complete:false,reason:'actual_currency_incomplete',currencies:[{currency:'CNY',amount_cents:6000,count:1},{currency:'USD',amount_cents:700,count:1}],unknown_count:1,excluded_count:2,comparable_subtotal_cents:6000},planned_breakdown:{complete:false,reason:null,source_count:2,unknown_count:1,currencies:[{currency:'CNY',remaining_amount_cents:4000,source_count:1,unknown_count:0},{currency:'USD',remaining_amount_cents:null,source_count:1,unknown_count:1}],sources:[{occurrence_id:1,plan_id:1,name:'合成租金',source_kind:'occurrence',expected_date:start,currency:'CNY',remaining_amount_cents:4000}],has_more_sources:false}}],summary:{currency:'CNY',complete:false,total_budget_cents:10000,total_spent_cents:null,overall_execution_rate:null},period_start:start,period_end:end};
            }
            else if(url.pathname.includes('/user/profile'))result={uid:'1',username:'fixture',language:'zh_Hans',defaultCurrency:'CNY'};
            else if(url.pathname.includes('categories'))result={3:[{id:'1',name:'生活',type:3,subCategories:[]}]};
            else if(url.pathname.includes('exchange'))result={baseCurrency:'CNY',exchangeRates:[]};
            await route.fulfill({json:{success:true,result,data:result}});
        });
        const errors:string[]=[];page.on('pageerror',error=>errors.push(error.message));
        await page.goto(mobile?'/mobile.html#!/budgets':'/desktop.html#/budget/list');
        const actual=page.getByTestId('budget-actual-breakdown');
        await expect(actual).toBeVisible();
        await expect(actual).toContainText('CNY 60.00');
        await expect(actual).toContainText('USD 7.00');
        await expect(actual).toContainText('币种未知');
        await expect(page.getByText('60.0%',{exact:true})).toHaveCount(0);
        const panel=page.getByTestId('budget-planned-breakdown');await expect(panel).toBeVisible();
        await expect(panel.locator('summary')).toContainText('40.00 CNY');await expect(panel.locator('summary')).toContainText('— USD');
        await panel.locator('summary').click();await expect(panel.getByText('计划与历史统计预测并列展示，不叠加为总预测。',{exact:true})).toBeVisible();
        await expect(panel.getByText('计划金额尚不完整，请核对来源与统计范围',{exact:true})).toBeVisible();
        await panel.screenshot({path:info.outputPath('budget-planned.png')});
        await panel.getByText('查看定时交易',{exact:true}).click();await expect(page.getByTestId('schedule-occurrences')).toBeVisible();
        expect(writes).toEqual([]);expect(errors).toEqual([]);expect(await page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth)).toBe(true);
    });
}
