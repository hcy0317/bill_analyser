import { beforeEach, describe, expect, jest, test } from '@jest/globals';
const { effectScope, nextTick, reactive } = require('vue') as any;
import type { CategoryRuleItem } from '@/lib/services/categoryRuleEdits.ts';

const mockUser = reactive({ currentUserBasicInfo: { id: 1 as number | undefined } });
const mockUpdate = jest.fn<(...args: any[]) => Promise<any>>();
jest.mock('@/stores/user.ts', () => ({ useUserStore: () => mockUser }));
jest.mock('@/lib/services.ts', () => ({ __esModule: true, default: { updateCategoryRule: (...args: any[]) => mockUpdate(...args) } }));
jest.mock('@/locales/helpers.ts', () => ({ useI18n: () => ({ tt: (key: string) => key }) }));
const Component = require('@/views/desktop/pairingcenter/components/RuleConditionTemplates.vue').default as any;
const storage = new Map<string, string>();
const getItem = jest.fn((key: string) => storage.get(key) ?? null);
const setItem = jest.fn((key: string, value: string) => { storage.set(key, value); });
const key = 'bill-analyser:rule-condition-templates:v1:1';
function rule(id: number, expression = 'OR={shop}'): CategoryRuleItem {
    return { id, version: 5, name: 'rule ' + id, category_id: 1, category_name: null, sub_category_name: null, priority: 1, rule_expression: expression, regex_enabled: false, enabled: true, applied_count: 0 };
}
function setup() {
    const props = reactive({ rules: [rule(1), rule(2), rule(3), rule(4, 'legacy')], selectedIds: [1], disabled: false });
    const emit = jest.fn();
    const scope = effectScope();
    const b = scope.run(() => Component.setup(props, { emit, expose: () => undefined }))!;
    return { b, props, emit, stop: () => scope.stop() };
}
async function draft(b: any): Promise<void> {
    b.open(); b.name.value = '退款'; b.conditions.value.ruleExpression = 'NOT={退款,退货}'; await nextTick();
}
beforeEach(() => {
    jest.clearAllMocks(); storage.clear(); mockUser.currentUserBasicInfo.id = 1;
    Object.defineProperty(globalThis, 'localStorage', { configurable: true, value: { getItem, setItem } });
    mockUpdate.mockReset(); mockUpdate.mockResolvedValue({ data: { success: true } });
});
describe('RuleConditionTemplates component behavior', () => {
    test('renders real template preview and binds controls', async () => {
        const { createSSRApp, defineComponent, h } = require('vue') as any;
        const { renderToString } = require('vue/server-renderer') as any;
        const handlers: Record<string, Function[]> = {};
        const runtime = { ...Component, setup(props: unknown, ctx: unknown) {
            const b = Component.setup(props, ctx);
            b.open(); b.name.value = '退款'; b.conditions.value.ruleExpression = 'NOT={退款}'; b.scope.value = 'all'; b.makePreview();
            return b;
        } };
        const app = createSSRApp(runtime, { rules: [rule(1), rule(2, 'legacy')], selectedIds: [1] });
        const stub = defineComponent({ inheritAttrs: false, setup(_: unknown, { attrs, slots }: any) {
            for (const [name, fn] of Object.entries(attrs)) {
                if (name.startsWith('on') && typeof fn === 'function') (handlers[name] ??= []).push(fn);
            }
            return () => h('div', attrs, slots.default?.());
        } });
        for (const tag of ['v-btn', 'v-dialog', 'v-card', 'v-row', 'v-col', 'v-switch', 'v-divider', 'v-card-text', 'v-alert', 'v-select', 'v-text-field', 'v-combobox', 'v-radio-group', 'v-radio', 'v-table', 'v-card-actions', 'v-spacer']) app.component(tag, stub);
        app.config.warnHandler = () => undefined;
        const html = await renderToString(app);
        expect(html).toContain('calc(100vw - 32px)'); expect(html).toContain('Add Matching Expression'); expect(html).not.toContain('label="Enabled"'); expect(html).toContain('共 2 条，可追加 1 条'); expect(html).toContain('(OR={shop})+NOT={退款}');
        expect(html).toContain('非规范结构化表达式'); expect(mockUpdate).not.toHaveBeenCalled();
        for (const handler of handlers['onUpdate:modelValue'] ?? []) handler(null);
    });
    test('saves, reloads, chooses, deletes and previews scoped rules without writing', async () => {
        const { b, props, emit, stop } = setup();
        try {
            await draft(b); expect(b.visible.value).toBe(true);
            b.save(); expect(b.selected.value).toBe('退款'); expect(JSON.parse(storage.get(key)!)).toHaveLength(1);
            b.open(); b.choose('missing'); b.selected.value = '退款'; b.choose('退款'); await nextTick();
            expect(b.conditions.value.ruleExpression).toBe('NOT={退款,退货}');
            b.makePreview(); expect(b.preview.value).toHaveLength(1); expect(b.resultText(1)).toBe('');
            expect(mockUpdate).not.toHaveBeenCalled();
            props.selectedIds = [1, 2]; await nextTick(); expect(b.preview.value).toEqual([]);
            b.scope.value = 'all'; await nextTick(); b.makePreview(); expect(b.eligible.value).toBe(3);
            await b.apply(); expect(mockUpdate).toHaveBeenCalledTimes(3);
            expect(mockUpdate).toHaveBeenCalledWith(1, { expected_version: 5, rule_expression: '(OR={shop})+NOT={退款,退货}' });
            expect(emit).toHaveBeenCalledWith('refreshed'); expect(b.resultText(1)).toBe('已保存'); expect(b.resultText(4)).toContain('已跳过');
            await b.apply(); expect(mockUpdate).toHaveBeenCalledTimes(3);
            b.remove(); expect(JSON.parse(storage.get(key)!)).toEqual([]);
        } finally { stop(); }
    });
    test('previews an unnamed draft, invalidates on changes and appends only after confirmation', async () => {
        const { b, stop } = setup();
        try {
            b.open(); b.conditions.value.ruleExpression = 'OR={a}/NOT={b}'; await nextTick();
            b.makePreview(); expect(b.eligible.value).toBe(1); b.save(); expect(setItem).not.toHaveBeenCalled();
            b.conditions.value.regexEnabled = true; await nextTick(); expect(b.preview.value).toEqual([]);
            b.makePreview(); expect(b.eligible.value).toBe(0);
            b.conditions.value.regexEnabled = false; await nextTick(); b.makePreview();
            const builder = require('@/components/common/CategoryRuleBuilderFields.vue').default;
            const bindings = builder.setup({ modelValue: b.conditions.value }, { emit: jest.fn(), expose: (api: unknown) => { b.editor.value = api; } });
            bindings.expressionInput.value = { invalid: true }; await nextTick(); expect(b.preview.value).toEqual([]);
            b.makePreview(); await b.apply(); expect(mockUpdate).not.toHaveBeenCalled();
            bindings.expressionInput.value.invalid = false; await nextTick(); b.makePreview(); await b.apply();
            expect(mockUpdate).toHaveBeenCalledWith(1, { expected_version: 5, rule_expression: '(OR={shop})+(OR={a}/NOT={b})' });
        } finally { stop(); }
    });
    test('shows partial failures, conflicts and errors; never retries', async () => {
        const { b, stop } = setup();
        try {
            await draft(b); b.scope.value = 'all'; await nextTick(); b.makePreview();
            mockUpdate.mockRejectedValueOnce({ isAxiosError: true, response: { status: 409, data: { code: 'CATEGORY_RULE_VERSION_CONFLICT' } } });
            mockUpdate.mockResolvedValueOnce({ data: { success: false } });
            await b.apply(); expect(b.resultText(1)).toContain('版本冲突'); expect(b.resultText(2)).toContain('失败'); expect(b.resultText(3)).toBe('已保存');
            expect(b.resultColorClass(b.preview.value[0])).toContain('text-warning');
            expect(b.resultColorClass(b.preview.value[1])).toContain('text-error');
            expect(b.resultColorClass(b.preview.value[2])).toContain('text-success');
            expect(b.resultColorClass(b.preview.value[3])).toContain('text-medium-emphasis');
            expect(mockUpdate).toHaveBeenCalledTimes(3);
            b.open(); expect(b.preview.value).toEqual([]); b.makePreview(); await b.apply(); expect(mockUpdate).toHaveBeenCalledTimes(3);
            storage.set(key, 'bad JSON'); b.open(); expect(b.error.value).toBeTruthy();
            await draft(b); setItem.mockImplementationOnce(() => { throw new Error('storage full'); }); b.save(); expect(b.error.value).toBe('storage full');
            expect(b.selected.value).toBeNull();
        } finally { stop(); }
    });
    test('stops pending batch on user switch, even if original user returns', async () => {
        const { b, emit, stop } = setup();
        try {
            await draft(b); b.scope.value = 'all'; await nextTick(); b.makePreview();
            let resolve!: (value: any) => void;
            mockUpdate.mockImplementationOnce(() => new Promise(r => { resolve = r; }));
            const pending = b.apply(); expect(mockUpdate).toHaveBeenCalledTimes(1);
            mockUser.currentUserBasicInfo.id = 2; mockUser.currentUserBasicInfo.id = 1;
            expect(b.visible.value).toBe(false); expect(b.templates.value).toEqual([]); expect(b.preview.value).toEqual([]); b.open(); expect(b.visible.value).toBe(false);
            resolve({ data: { success: true } }); await pending;
            expect(mockUpdate).toHaveBeenCalledTimes(1); expect(emit).not.toHaveBeenCalled(); expect(b.results.value).toEqual([]);
            mockUser.currentUserBasicInfo.id = undefined; b.open(); expect(b.visible.value).toBe(false);
        } finally { stop(); }
    });
});
