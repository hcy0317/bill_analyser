<template>
    <v-btn color="default" variant="outlined" :disabled="disabled || !storageKey || applying" @click="open">条件模板</v-btn>
    <v-dialog v-model="visible" width="calc(100vw - 32px)" max-width="900" :persistent="applying" scrollable>
        <v-card class="pa-2 pa-sm-4 pa-md-8">
            <template #title>
                <h4 class="text-h4 text-center">条件模板</h4>
            </template>
            <v-card-text class="mt-md-4 pt-0">
                <p class="text-medium-emphasis mb-4">将常用条件追加到规则末尾。原匹配条件和追加条件必须同时满足，规则的正则开关保持不变。</p>
                <v-alert v-if="error" type="error" class="mb-3">{{ error }}</v-alert>
                <v-row align="center">
                    <v-col cols="12" sm="6">
                        <v-select v-model="selected" :items="templates" item-title="name" item-value="name"
                            label="已保存模板" :disabled="applying" clearable hide-details @update:model-value="choose" />
                    </v-col>
                    <v-col cols="12" sm="6">
                        <v-text-field v-model="name" label="模板名称（保存时填写）" :disabled="applying" hide-details />
                    </v-col>
                </v-row>
                <div class="d-flex flex-wrap align-center ga-2 mt-3 mb-6">
                    <span class="text-caption text-medium-emphasis me-auto">模板仅保存在当前浏览器，按用户区分。</span>
                    <v-btn variant="tonal" :disabled="!name.trim() || !draft || applying" @click="save">保存模板</v-btn>
                    <v-btn variant="text" color="error" :disabled="!selected || applying" @click="remove">删除选中模板</v-btn>
                </div>
                <category-rule-builder-fields
                    :key="selected ?? undefined"
                    ref="editor"
                    v-model="conditions"
                    auto-rule-name=""
                    title="Rule Matching Expression"
                    :show-enabled-toggle="false"
                    :disabled="applying"
                />
                <p class="text-caption text-medium-emphasis mt-2">
                    {{ conditions.regexEnabled ? '仅追加到已开启正则的规则。' : '追加到正则规则时，关键词会自动转义。' }}
                </p>
                <v-alert v-if="conditions.ruleExpression && !conditions.regexEnabled && !editor?.invalid && !draft" type="warning" variant="tonal" class="mt-2">
                    字面关键词不能以 regex: 开头，请调整关键词或开启正则。
                </v-alert>
                <v-divider class="my-4" />
                <div class="d-flex flex-wrap align-center ga-2">
                    <v-radio-group v-model="scope" :disabled="applying" inline hide-details>
                        <v-radio :label="'选中规则（' + selectedRules.length + '）'" value="selected" />
                        <v-radio :label="'全部分类规则（' + rules.length + '）'" value="all" />
                    </v-radio-group>
                    <v-btn variant="outlined" :disabled="!draft || applying || !targetRules.length" @click="makePreview">预览追加</v-btn>
                </div>
                <template v-if="preview.length">
                    <p class="mt-4 mb-2">共 {{ preview.length }} 条，可追加 {{ eligible }} 条；其余跳过。</p>
                    <v-table density="compact" class="table-striped" hover>
                        <thead><tr><th>规则</th><th>原表达式 / 追加后表达式</th><th>结果</th></tr></thead>
                        <tbody><tr v-for="row in preview" :key="row.id">
                            <td>{{ row.name }} (#{{ row.id }}) · {{ row.regex ? '正则' : '字面' }}</td>
                            <td class="text-break"><div>{{ row.before }}</div><div v-if="row.patch" class="text-primary">{{ row.patch.rule_expression }}</div></td>
                            <td :class="resultColorClass(row)">{{ resultText(row.id) || row.reason || '待确认' }}</td>
                        </tr></tbody>
                    </v-table>
                </template>
            </v-card-text>
            <v-card-actions class="justify-center flex-wrap gap-4 mt-2 mt-sm-4">
                <v-btn variant="tonal" :disabled="applying" @click="visible = false">关闭</v-btn>
                <v-btn variant="flat" color="primary" :loading="applying" :disabled="!eligible || finished || applying" @click="apply">
                    确认追加 {{ eligible }} 条
                </v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import CategoryRuleBuilderFields from '@/components/common/CategoryRuleBuilderFields.vue';
import { useUserStore } from '@/stores/user.ts';
import services from '@/lib/services.ts';
import { isCategoryRuleVersionConflict, type CategoryRuleItem } from '@/lib/services/categoryRuleEdits.ts';
import { applyRuleTemplatePreview, loadRuleTemplates, templateClauses, previewRuleTemplate, saveRuleTemplates, templateStorageKey, type RuleConditionTemplate, type RuleTemplatePreview, type RuleTemplateResult } from '@/components/common/ruleConditionTemplates.ts';
import { getRequestErrorMessage, requireApiSuccess } from './apiResultHelpers.ts';

const props = defineProps<{ rules: CategoryRuleItem[]; selectedIds: number[]; disabled?: boolean }>();
const emit = defineEmits<{ refreshed: [] }>();
const user = useUserStore();
const storageKey = computed(() => templateStorageKey(user.currentUserBasicInfo?.id));
const visible = ref(false);
const applying = ref(false);
const finished = ref(false);
const error = ref('');
const templates = ref<RuleConditionTemplate[]>([]);
const selected = ref<string | null>(null);
const name = ref('');
const editor = ref<{ invalid: boolean } | null>(null);
const emptyConditions = () => ({ ruleExpression: '', regexEnabled: false, priority: 0, enabled: true });
const conditions = ref(emptyConditions());
const scope = ref('selected');
const preview = ref<RuleTemplatePreview[]>([]);
const results = ref<RuleTemplateResult[]>([]);
const draft = computed<RuleConditionTemplate | null>(() => {
    const { ruleExpression, regexEnabled } = conditions.value;
    const mode = regexEnabled ? 'regex' : 'literal';
    if (editor.value?.invalid || !templateClauses(ruleExpression, mode)) return null;
    return { name: name.value.trim(), expression: ruleExpression, mode };
});
const selectedRules = computed(() => props.rules.filter(rule => props.selectedIds.includes(rule.id)));
const targetRules = computed(() => scope.value === 'all' ? props.rules : selectedRules.value);
const eligible = computed(() => preview.value.filter(row => row.patch).length);
function invalidate(): void { preview.value = []; results.value = []; finished.value = false; }
watch([draft, scope], () => { if (!applying.value) invalidate(); });
watch(targetRules, () => { if (!applying.value && !finished.value) invalidate(); });
let userGeneration = 0;
watch(storageKey, () => {
    userGeneration += 1;
    visible.value = false; templates.value = []; selected.value = null; name.value = ''; conditions.value = emptyConditions(); error.value = ''; invalidate();
}, { flush: 'sync' });
function open(): void {
    if (!storageKey.value || applying.value) return;
    invalidate(); error.value = ''; scope.value = 'selected';
    selected.value = null; name.value = ''; conditions.value = emptyConditions();
    try { templates.value = loadRuleTemplates(localStorage, storageKey.value); }
    catch (e) { templates.value = []; error.value = getRequestErrorMessage(e, '无法读取模板'); }
    visible.value = true;
}
function choose(value: string | null): void {
    const t = templates.value.find(item => item.name === value);
    name.value = t?.name ?? '';
    conditions.value = { ...emptyConditions(), ruleExpression: t?.expression ?? '', regexEnabled: t?.mode === 'regex' };
}
function persist(next: RuleConditionTemplate[]): boolean {
    if (!storageKey.value) return false;
    try { saveRuleTemplates(localStorage, storageKey.value, next); templates.value = next; error.value = ''; return true; }
    catch (e) { error.value = getRequestErrorMessage(e, '无法保存模板'); return false; }
}
function save(): void {
    const t = draft.value;
    if (t?.name && persist([...templates.value.filter(item => item.name !== t.name), t])) selected.value = t.name;
}
function remove(): void {
    if (persist(templates.value.filter(item => item.name !== selected.value))) selected.value = null;
}
function makePreview(): void {
    if (!draft.value) return;
    invalidate(); preview.value = previewRuleTemplate(targetRules.value, draft.value);
}
function resultText(id: number): string {
    const result = results.value.find(row => row.id === id);
    if (!result) return '';
    return ({ saved: '已保存', failed: '失败', conflict: '版本冲突（请重新预览）', skipped: '已跳过' }[result.status]) + (result.message ? '：' + result.message : '');
}
function resultColorClass(row: RuleTemplatePreview): string {
    const result = results.value.find(item => item.id === row.id);
    if (result) {
        return ({
            saved: 'text-success font-weight-medium',
            failed: 'text-error font-weight-medium',
            conflict: 'text-warning font-weight-medium',
            skipped: 'text-medium-emphasis',
        })[result.status];
    }
    return row.patch ? 'text-primary' : 'text-medium-emphasis';
}
async function apply(): Promise<void> {
    if (!eligible.value || applying.value || finished.value || !storageKey.value) return;
    const key = storageKey.value;
    const generation = userGeneration;
    const isCurrentUser = () => storageKey.value === key && generation === userGeneration;
    applying.value = true;
    try {
        const applied = await applyRuleTemplatePreview(preview.value, async (id, patch) => {
            requireApiSuccess(await services.updateCategoryRule(id, patch), '保存规则失败');
        }, err => ({ conflict: isCategoryRuleVersionConflict(err), message: getRequestErrorMessage(err, '保存规则失败') }), isCurrentUser);
        if (isCurrentUser()) {
            results.value = applied;
            finished.value = true;
            emit('refreshed');
        }
    } finally { applying.value = false; }
}
</script>
