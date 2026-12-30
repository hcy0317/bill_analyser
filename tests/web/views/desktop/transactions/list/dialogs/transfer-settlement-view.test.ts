import { expect, jest, test } from '@jest/globals';
const vue=jest.requireActual('vue') as any;
jest.mock('@/locales/helpers.ts',()=>({useI18n:()=>({tt:(key:string)=>key,formatAmountToLocalizedNumeralsWithCurrency:(amount:number,currency:string)=>`${currency}:${amount}`})}));
const Component=require('@/views/desktop/transactions/list/dialogs/BillTransferSettlementDetails.vue').default;
test('settlement view renders authoritative native totals and explicit historical sources without deducting again',async()=>{
    const relation={settlement:{sourceAmountMinorUnits:10000,targetAmountMinorUnits:1386,sourceCurrency:'CNY',targetCurrency:'USD',includedFeeMinorUnits:100,feeSource:'<script>fee</script>',fx:{rate:'0.14',effectiveDate:'2026-04-02',source:'bank statement'},totalPaidByCurrency:{CNY:10050,EUR:10}}};
    const html=await (jest.requireActual('vue/server-renderer') as any).renderToString(vue.createSSRApp(Component,{relation}));
    expect(html).toContain('CNY:10000');expect(html).toContain('USD:1386');expect(html).toContain('CNY:10050');expect(html).toContain('EUR:10');expect(html).toContain('2026-04-02');expect(html).toContain('0.14');
    expect(html).toContain('&lt;script&gt;');expect(html).not.toContain('<script>');expect(html).not.toContain('v-alert');
    const state=Component.setup({relation:{}},{expose:()=>undefined});
    expect(state.settlement.value).toEqual({});expect(state.fx.value).toEqual({});expect(state.totals.value).toEqual([]);expect(state.amount(NaN,'USD')).toBe('Unknown');expect(state.amount(1,'invalid')).toBe('Unknown');
});
