<template>
    <v-dialog
        max-width="900"
        data-testid="parser-defaults-overlay"
        :model-value="modelValue"
        :persistent="saving"
        :aria-labelledby="titleId"
        @update:model-value="onVisibilityChange"
    >
        <v-card data-testid="parser-defaults-dialog">
            <v-toolbar color="primary">
                <v-toolbar-title :id="titleId">{{ tt('Parser default accounts') }}</v-toolbar-title>
            </v-toolbar>
            <v-card-text class="d-flex flex-column ga-4">
                <p>{{ tt('The default fills missing source accounts only when creating previews for a matched dedicated parser. It does not override explicit accounts or rule matches, and is not used when rules conflict.') }}</p>
                <v-alert
                    type="info"
                    variant="tonal"
                    density="compact"
                    data-testid="parser-defaults-scope-notice"
                >
                    {{ tt('Parser account defaults apply only during initial import and do not affect reclassify.') }}
                </v-alert>
                <v-alert
                    v-if="notice"
                    :type="notice.type"
                    :role="notice.type === 'error' ? 'alert' : 'status'"
                    variant="tonal"
                    density="comfortable"
                    data-testid="parser-defaults-status"
                >
                    {{ tt(notice.key) }}
                </v-alert>

                <template v-if="registryReady && registry.length">
                    <div data-testid="parser-defaults-summary" class="finance-subbar__group">
                        <v-chip size="small" color="primary" variant="tonal" class="finance-tabular">
                            {{ tt('Current default account') }}: {{ configuredCount }}/{{ registry.length }}
                        </v-chip>
                        <v-chip size="small" color="default" variant="tonal" class="finance-tabular">
                            {{ tt('No default account') }}: {{ unconfiguredCount }}
                        </v-chip>
                        <v-chip size="small" :color="unavailableCount > 0 ? 'warning' : 'default'" variant="tonal" class="finance-tabular">
                            {{ tt('Default account unavailable') }}: {{ unavailableCount }}
                        </v-chip>
                    </div>
                    <v-table class="table-striped" hover density="comfortable" fixed-header height="440">
                        <thead><tr>
                            <th>{{ tt('Parser') }}</th>
                            <th>{{ tt('Current default account') }}</th>
                            <th>{{ tt('New default account') }}</th>
                            <th>{{ tt('Status') }}</th>
                        </tr></thead>
                        <tbody>
                            <tr v-for="parser in registry" :key="parser.parser_id" :data-testid="'parser-defaults-mapping-' + parser.parser_id">
                                <td>{{ parserOptions.find(option => option.id === parser.parser_id)?.name }}</td>
                                <td :data-testid="'parser-defaults-current-' + parser.parser_id">{{ getDefaultLabel(parser.source_account_id) }}</td>
                                <td>
                                    <v-select
                                        :data-testid="'parser-defaults-account-' + parser.parser_id"
                                        :model-value="selectedAccountId(parser)"
                                        :items="accountChoices(parser)"
                                        item-title="name"
                                        item-value="id"
                                        :label="tt('New default account')"
                                        variant="outlined"
                                        density="compact"
                                        hide-details
                                        :disabled="saving || status === 'unknown' || !accountChoices(parser).length"
                                        @update:model-value="selectAccount(parser, $event)"
                                    />
                                </td>
                                <td :data-testid="'parser-defaults-result-' + parser.parser_id">
                                    {{ rowResults.get(parser.parser_id) ? tt(rowResults.get(parser.parser_id) === 'saved' ? 'Saved' : 'The save result could not be confirmed. Refresh before making more changes.') : drafts.has(parser.parser_id) ? tt('Pending') : '' }}
                                </td>
                            </tr>
                        </tbody>
                    </v-table>
                    <p v-if="!activeAccounts.length" class="text-body-2 text-medium-emphasis">{{ tt('No active accounts') }}</p>
                </template>
            </v-card-text>
            <v-card-actions class="px-4 pb-4 flex-wrap">
                <v-btn
                    type="button"
                    variant="text"
                    data-testid="parser-defaults-refresh"
                    :disabled="saving || status === 'loading'"
                    @click="refresh(true)"
                >
                    {{ tt('Refresh') }}
                </v-btn>
                <v-spacer />
                <v-btn
                    type="button"
                    variant="tonal"
                    data-testid="parser-defaults-cancel"
                    :disabled="saving"
                    @click="onVisibilityChange(false)"
                >
                    {{ tt('Cancel') }}
                </v-btn>
                <v-btn
                    type="button"
                    color="primary"
                    variant="flat"
                    data-testid="parser-defaults-save"
                    :loading="saving"
                    :disabled="!canSave"
                    @click="save"
                >
                    {{ tt('Save All') }}
                </v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>
</template>

<script setup lang="ts">
import { computed, ref, useId, watch } from 'vue';

import services from '@/lib/services.ts';
import {
    isAssignableParserDefaultAccountId,
    isParserAccountDefaultEntry,
    type ImportParserAccountDefault
} from '@/lib/services/parserAccountDefaults.ts';
import { useI18n } from '@/locales/helpers.ts';

interface AccountOption {
    id: number;
    name: string;
}

const props = defineProps<{
    modelValue: boolean;
    accountOptions: readonly AccountOption[];
    refreshAccounts: (force: boolean) => Promise<unknown>;
}>();

const emit = defineEmits<{
    'update:modelValue': [value: boolean];
}>();

const { tt } = useI18n();
const titleId = useId();
// Keep explicit clears distinct from rows without a draft.
const clearChoiceId = 0;
const registry = ref<ImportParserAccountDefault[]>([]);
const status = ref<'loading' | 'ready' | 'load-error' | 'unknown' | 'saved'>('loading');
const drafts = ref(new Map<string, number>());
const rowResults = ref(new Map<string, 'saved' | 'unknown'>());
const saving = ref(false);
let currentRead: AbortController | undefined;

const registryReady = computed(() => status.value === 'ready' || status.value === 'saved' || status.value === 'unknown');
const activeAccounts = computed(() => props.accountOptions.filter(({ id }) => isAssignableParserDefaultAccountId(id)));
const parserOptions = computed(() => registry.value.map(parser => ({
    id: parser.parser_id,
    name: registry.value.some(other => other !== parser && other.name === parser.name)
        ? `${parser.name} (${parser.parser_id})`
        : parser.name
})));
function selectedAccountId(parser: ImportParserAccountDefault): number | null {
    return drafts.value.get(parser.parser_id)
        ?? activeAccounts.value.find(account => account.id === parser.source_account_id)?.id
        ?? null;
}

function accountChoices(parser: ImportParserAccountDefault): AccountOption[] {
    return parser.source_account_id !== null ? [{ id: clearChoiceId, name: tt('Clear default account') }, ...activeAccounts.value] : activeAccounts.value;
}

const configuredCount = computed(() => registry.value.filter(parser => activeAccounts.value.some(account => account.id === parser.source_account_id)).length);
const unconfiguredCount = computed(() => registry.value.filter(parser => parser.source_account_id === null).length);
const unavailableCount = computed(() => registry.value.length - configuredCount.value - unconfiguredCount.value);

function getDefaultLabel(id: number | null | undefined): string {
    if (id === undefined) return '';
    if (id === null) return tt('No default account');

    const account = activeAccounts.value.find(account => account.id === id);
    if (account) return account.name;

    const unavailable = tt('Default account unavailable');
    return Number.isSafeInteger(id) ? `${unavailable} (#${id})` : unavailable;
}

const canSave = computed(() => props.modelValue && registryReady.value && status.value !== 'unknown' && !saving.value && drafts.value.size > 0);

const notice = computed(() => {
    switch (status.value) {
        case 'loading': return { type: 'info', key: 'Loading parser defaults…' } as const;
        case 'load-error': return { type: 'error', key: 'Could not load parser defaults.' } as const;
        case 'unknown': return { type: 'error', key: 'The save result could not be confirmed. Refresh before making more changes.' } as const;
        case 'saved': return { type: 'success', key: 'Parser default account saved.' } as const;
        default: return registry.value.length ? null : { type: 'info', key: 'No parsers available' } as const;
    }
});

function onVisibilityChange(visible: boolean): void {
    if (!visible && !saving.value) emit('update:modelValue', false);
}

function selectAccount(parser: ImportParserAccountDefault, value: unknown): void {
    if (!registryReady.value || status.value === 'unknown' || saving.value) return;
    const choice = accountChoices(parser).find(option => option.id === value)?.id;
    if (choice === undefined || (choice === clearChoiceId ? null : choice) === parser.source_account_id) {
        drafts.value.delete(parser.parser_id);
    } else {
        drafts.value.set(parser.parser_id, choice);
    }
    rowResults.value.delete(parser.parser_id);
    status.value = 'ready';
}

async function refresh(forceAccounts: boolean): Promise<void> {
    if (!props.modelValue || saving.value) return;
    currentRead?.abort();
    const request = new AbortController();
    currentRead = request;
    registry.value = [];
    drafts.value.clear();
    rowResults.value.clear();
    status.value = 'loading';

    try {
        const [{ data }] = await Promise.all([
            services.getImportParserAccountDefaults({ abortSignal: request.signal }),
            props.refreshAccounts(forceAccounts)
        ]);
        if (request.signal.aborted) return;
        const rows = data.result;
        if (data.success !== true || !Array.isArray(rows) || !rows.every(isParserAccountDefaultEntry)
            || new Set(rows.map(parser => parser.parser_id)).size !== rows.length) {
            status.value = 'load-error';
            return;
        }
        registry.value = rows;
        status.value = 'ready';
    } catch {
        if (!request.signal.aborted) status.value = 'load-error';
    }
}

async function save(): Promise<void> {
    if (!canSave.value) return;
    // Freeze only changed rows against the authoritative registry readback.
    const changes = registry.value.flatMap(parser => {
        const choice = drafts.value.get(parser.parser_id);
        if (choice === undefined || !accountChoices(parser).some(option => option.id === choice)) return [];
        const sourceAccountId = choice === clearChoiceId ? null : choice;
        return sourceAccountId === parser.source_account_id ? [] : [{ parserId: parser.parser_id, sourceAccountId }];
    });
    saving.value = true;
    status.value = 'ready';
    let failed = false;
    try {
        for (const { parserId, sourceAccountId } of changes) {
            try {
                const { data } = await services.setImportParserAccountDefault({ parserId, sourceAccountId });
                const saved = data.result;
                if (data.success !== true || !isParserAccountDefaultEntry(saved)
                    || saved.parser_id !== parserId || saved.source_account_id !== sourceAccountId) {
                    throw new Error('Unconfirmed parser default receipt');
                }
                registry.value = registry.value.map(parser => parser.parser_id === parserId ? saved : parser);
                drafts.value.delete(parserId);
                rowResults.value.set(parserId, 'saved');
            } catch {
                failed = true;
                rowResults.value.set(parserId, 'unknown');
            }
        }
        status.value = failed ? 'unknown' : 'saved';
    } finally {
        saving.value = false;
    }
}

watch(() => props.modelValue, (visible, _, onCleanup) => {
    if (!visible) return;
    onCleanup(() => currentRead?.abort());
    // An externally hidden dialog still owns its pending write until it settles.
    if (saving.value) return;
    void refresh(false);
}, { immediate: true, flush: 'sync' });

watch(activeAccounts, accounts => {
    for (const [parserId, draft] of drafts.value) {
        if (draft !== clearChoiceId && !accounts.some(account => account.id === draft)) drafts.value.delete(parserId);
    }
}, { flush: 'sync' });
</script>
