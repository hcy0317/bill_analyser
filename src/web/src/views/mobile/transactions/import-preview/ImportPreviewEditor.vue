<template>
    <f7-block-title>{{ tt('Edit') }}</f7-block-title>
    <f7-list strong inset dividers>
        <f7-list-input type="select" :label="tt('Type')" :value="draft.type" :disabled="saving" @input="draft.type = $event.target.value; draft.categoryId = ''">
            <option v-for="type in types" :key="type.value" :value="type.value">{{ tt(type.label) }}</option>
        </f7-list-input>
        <f7-list-input data-testid="mobile.import.preview.editor.category" type="select" :label="tt('Category')" :value="draft.categoryId" :disabled="saving || loading" @input="draft.categoryId = $event.target.value">
            <option value="">{{ tt('None') }}</option>
            <option v-for="category in categories" :key="category.id" :value="category.id">{{ category.name }}</option>
        </f7-list-input>
        <f7-list-input type="select" :label="tt('Source Account')" :value="draft.sourceAccountId" :disabled="saving || loading" @input="draft.sourceAccountId = $event.target.value">
            <option value="">{{ tt('None') }}</option>
            <option v-for="account in accounts" :key="account.id" :value="account.id">{{ account.name }}</option>
        </f7-list-input>
        <f7-list-input v-if="draft.type === '转账' || draft.type === '投资'" type="select" :label="tt('Destination Account')" :value="draft.destinationAccountId" :disabled="saving || loading" @input="draft.destinationAccountId = $event.target.value">
            <option value="">{{ tt('None') }}</option>
            <option v-for="account in accounts" :key="account.id" :value="account.id">{{ account.name }}</option>
        </f7-list-input>
        <f7-list-input type="textarea" :label="tt('Description')" v-model:value="draft.description" :disabled="saving"></f7-list-input>
    </f7-list>
    <f7-block v-if="error" role="status">{{ tt(error) }} <f7-link v-if="!ready" @click="loadCatalogs">{{ tt('Retry') }}</f7-link></f7-block>
    <f7-block class="grid grid-cols-2 grid-gap">
        <f7-button outline :disabled="saving" @click="emit('closed')">{{ tt('Cancel') }}</f7-button>
        <f7-button fill :disabled="saving || !ready || disabled" :preloader="saving" :loading="saving" @click="save">{{ tt('Save') }}</f7-button>
    </f7-block>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import services from '@/lib/services.ts';
import { useI18n } from '@/locales/helpers.ts';
import { useAccountsStore } from '@/stores/account.ts';
import { useTransactionCategoriesStore } from '@/stores/transactionCategory.ts';
import type { ImportPreviewRecord } from '@/models/import_preview.ts';
import type { MobileImportPreviewRow } from './types.ts';
import { buildPreviewEditPayload, createPreviewEditDraft } from './editor.ts';

const props = defineProps<{ row: MobileImportPreviewRow; sessionId: string; disabled: boolean }>();
const emit = defineEmits<{ saved: [preview: ImportPreviewRecord]; rebase: [preview: ImportPreviewRecord]; closed: []; busy: [busy: boolean] }>();
const { tt } = useI18n();
const accountStore = useAccountsStore();
const categoryStore = useTransactionCategoriesStore();
const baseline = createPreviewEditDraft(props.row.record);
const draft = ref({ ...baseline });
const saving = ref(false);
const loading = ref(false);
const ready = ref(false);
const error = ref('');
const types = [{ value: '支出', label: 'Expense', code: 3 }, { value: '收入', label: 'Income', code: 2 }, { value: '转账', label: 'Transfer', code: 4 }, { value: '投资', label: 'Investment', code: 5 }];
const accounts = computed(() => Object.values(accountStore.allAccountsMap).filter(account => !account.hidden && account.type !== 2));
const categories = computed(() => Object.values(categoryStore.allTransactionCategoriesMap)
    .filter(category => !category.hidden && category.type === types.find(type => type.value === draft.value.type)?.code)
    .map(category => ({ id: category.id, name: [categoryStore.allTransactionCategoriesMap[category.parentId]?.name, category.name].filter(Boolean).join('/') })));
async function loadCatalogs() {
    loading.value = true;
    error.value = '';
    try {
        await Promise.all([accountStore.loadAllAccounts({ force: false }), categoryStore.loadAllCategories({ force: false })]);
        ready.value = true;
    } catch {
        error.value = 'Failed to load categories and accounts';
    } finally { loading.value = false; }
}
async function save() {
    if (saving.value || !ready.value || props.disabled) return;
    saving.value = true;
    error.value = '';
    try {
        const payload = buildPreviewEditPayload(draft.value, baseline, props.row.record);
        if (!payload.isManuallyAnnotated) { emit('closed'); return; }
        emit('busy', true);
        const response = await services.updateImportPreviewItem({ sessionId: props.sessionId, payload });
        const preview = response.data.result.previewItem;
        if (!preview || Number(preview.id) !== props.row.id || !Number.isSafeInteger(preview.row_version) || preview.row_version < 1) throw new Error('Invalid preview response');
        emit('saved', preview);
    } catch (failure) {
        const conflict = services.getImportPreviewRowVersionConflict(failure);
        if (conflict && Number(conflict.previewItem.id) === props.row.id) {
            emit('rebase', conflict.previewItem);
            error.value = 'Preview changed. Review your draft before retrying.';
        } else error.value = failure instanceof Error && failure.message ? failure.message : 'Failed to save preview';
    } finally { saving.value = false; emit('busy', false); }
}
onMounted(loadCatalogs);
</script>
