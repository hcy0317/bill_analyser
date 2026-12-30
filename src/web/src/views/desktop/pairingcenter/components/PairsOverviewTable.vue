<template>
    <div v-if="pairs.length > 0" class="pairs-overview-wrapper finance-workspace-panel">
        <div class="pairs-overview-subbar">
            <div class="pairs-overview-search-group">
                <v-text-field
                    v-model="searchKeyword"
                    class="pairs-overview-search"
                    density="compact"
                    variant="outlined"
                    hide-details
                    clearable
                    :prepend-inner-icon="mdiMagnify"
                    :placeholder="tt('Search pairs')"
                    :aria-label="tt('Search pairs')"
                />
            </div>
            <div class="pairs-overview-meta-group">
                <v-chip size="small" color="default" variant="outlined" class="finance-tabular">
                    {{ filteredPairs.length }} / {{ pairs.length }}
                </v-chip>
                <v-btn
                    v-if="hasSearchFilter"
                    size="small"
                    variant="text"
                    color="primary"
                    @click="clearSearch"
                >
                    {{ tt('Clear All Filters') }}
                </v-btn>
            </div>
        </div>

        <div v-if="filteredPairs.length > 0" class="pairs-flow-list">
            <article v-for="pair in filteredPairs" :key="pair.id" class="pairs-flow-row">
                <div class="pairs-flow-row__meta">
                    <div class="pairs-flow-row__tags">
                        <v-chip size="x-small" variant="tonal" :color="pairTypeColor(pair.pairType)">
                            {{ pairTypeLabel(pair.pairType) }}
                        </v-chip>
                        <v-chip size="x-small" variant="tonal" :color="pairSourceColor(pair.source)">
                            {{ pairSourceLabel(pair.source) }}
                        </v-chip>
                    </div>
                    <span class="pairs-flow-row__timestamp finance-tabular">
                        {{ pair.createdAt }}
                    </span>
                </div>

                <div class="pairs-comparison-flow">
                    <div class="pairs-bill-slot">
                        <template v-if="pair.leftBill">
                            <div class="pairs-bill-header">
                                <button
                                    type="button"
                                    class="pairs-bill-link text-body-2 font-weight-medium"
                                    :title="tt('Open in Transactions')"
                                    @click="openInTransactions(pair.leftBill.description)"
                                >
                                    <span class="text-truncate">{{ pair.leftBill.description }}</span>
                                    <v-icon :icon="mdiOpenInNew" size="14" class="pairs-bill-link__icon" />
                                </button>
                            </div>
                            <div class="pairs-bill-foot">
                                <span class="pairs-bill-amount finance-tabular">{{ formatAmount(pair.leftBill.amountCents) }}</span>
                                <span class="pairs-bill-date finance-tabular">{{ pair.leftBill.date }}</span>
                            </div>
                        </template>
                        <span v-else class="text-caption text-medium-emphasis finance-tabular">ID: {{ pair.leftBillId }}</span>
                    </div>

                    <div class="pairs-flow-connector" aria-hidden="true">
                        <v-icon :icon="mdiSwapHorizontal" size="18" class="pairs-flow-connector__icon" />
                    </div>

                    <div class="pairs-bill-slot">
                        <template v-if="pair.rightBill">
                            <div class="pairs-bill-header">
                                <button
                                    type="button"
                                    class="pairs-bill-link text-body-2 font-weight-medium"
                                    :title="tt('Open in Transactions')"
                                    @click="openInTransactions(pair.rightBill.description)"
                                >
                                    <span class="text-truncate">{{ pair.rightBill.description }}</span>
                                    <v-icon :icon="mdiOpenInNew" size="14" class="pairs-bill-link__icon" />
                                </button>
                            </div>
                            <div class="pairs-bill-foot">
                                <span class="pairs-bill-amount finance-tabular">{{ formatAmount(pair.rightBill.amountCents) }}</span>
                                <span class="pairs-bill-date finance-tabular">{{ pair.rightBill.date }}</span>
                            </div>
                        </template>
                        <span v-else class="text-caption text-medium-emphasis finance-tabular">ID: {{ pair.rightBillId }}</span>
                    </div>

                    <div class="pairs-flow-actions">
                        <v-btn icon size="small" variant="text" color="error"
                               :disabled="deletingPairId === pair.id"
                               @click="emit('delete', pair)">
                            <v-icon :icon="mdiDeleteOutline" size="18" />
                            <v-tooltip activator="parent" location="top">{{ tt('Delete') }}</v-tooltip>
                        </v-btn>
                    </div>
                </div>
            </article>
        </div>

        <div v-else class="finance-empty-stage">
            <v-icon :icon="mdiMagnify" size="36" class="finance-empty-stage__icon" aria-hidden="true" />
            <div class="finance-empty-stage__title">{{ tt('No matching pairs found') }}</div>
            <div class="finance-empty-stage__actions">
                <v-btn size="small" variant="outlined" color="default" @click="clearSearch">
                    {{ tt('Clear All Filters') }}
                </v-btn>
            </div>
        </div>
    </div>

    <div v-else class="finance-empty-stage">
        <v-icon :icon="mdiLinkOff" size="36" class="finance-empty-stage__icon" aria-hidden="true" />
        <div class="finance-empty-stage__title">{{ emptyHeadline }}</div>
        <div v-if="emptyText" class="finance-empty-stage__subtitle">{{ emptyText }}</div>
    </div>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue';
import { useRouter } from 'vue-router';
import { mdiDeleteOutline, mdiLinkOff, mdiMagnify, mdiOpenInNew, mdiSwapHorizontal } from '@mdi/js';

import type { BillMatchingPairDetail } from '@/models/bill_matching.ts';
import { useI18n } from '@/locales/helpers.ts';

const props = defineProps<{
    pairs: BillMatchingPairDetail[];
    deletingPairId: number | null;
    emptyHeadline: string;
    emptyText?: string;
}>();

const emit = defineEmits<{
    delete: [pair: BillMatchingPairDetail];
}>();

const router = useRouter();
const { tt, formatAmountToLocalizedNumerals } = useI18n();
const searchKeyword = ref<string>('');

const normalizedSearchKeyword = computed(() => (searchKeyword.value ?? '').trim().toLowerCase());
const hasSearchFilter = computed(() => normalizedSearchKeyword.value.length > 0);

const filteredPairs = computed<BillMatchingPairDetail[]>(() => {
    const query = normalizedSearchKeyword.value;
    if (!query) {
        return props.pairs;
    }

    return props.pairs.filter(pair => {
        const fields = [
            pairTypeLabel(pair.pairType),
            pair.pairType,
            pairSourceLabel(pair.source),
            pair.source,
            pair.leftBill?.description ?? '',
            pair.leftBill?.date ?? '',
            pair.rightBill?.description ?? '',
            pair.rightBill?.date ?? '',
            String(pair.leftBillId),
            String(pair.rightBillId),
        ];

        return fields.some(field => field.toLowerCase().includes(query));
    });
});

function clearSearch(): void {
    searchKeyword.value = '';
}

function pairTypeColor(pairType: string): string {
    switch (pairType) {
        case 'transfer': return 'primary';
        case 'investment': return 'success';
        case 'duplicate':
        case 'reconciliation_duplicate': return 'warning';
        case 'learning': return 'info';
        default: return 'default';
    }
}

function pairTypeLabel(pairType: string): string {
    switch (pairType) {
        case 'transfer': return tt('Transfer');
        case 'investment': return tt('Investment');
        case 'duplicate':
        case 'reconciliation_duplicate': return tt('Duplicate');
        case 'learning': return tt('Learning');
        default: return pairType;
    }
}

function pairSourceColor(source: string): string {
    switch (source) {
        case 'manual': return 'primary';
        case 'auto': return 'info';
        case 'system': return 'secondary';
        default: return 'default';
    }
}

function pairSourceLabel(source: string): string {
    switch (source) {
        case 'manual': return tt('Pair Source Manual');
        case 'auto': return tt('Pair Source Auto');
        case 'system': return tt('Pair Source System');
        default: return source;
    }
}

function formatAmount(amountCents: number): string {
    const minorUnits = Math.round(amountCents);
    return Number.isSafeInteger(minorUnits)
        ? formatAmountToLocalizedNumerals(minorUnits)
        : formatAmountToLocalizedNumerals(0);
}

function openInTransactions(description?: string | null): void {
    const keyword = (description ?? '').trim();
    if (!keyword) {
        return;
    }

    void router.push({
        path: '/transaction/list',
        query: { keyword },
    });
}
</script>

<style scoped>
.pairs-overview-subbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 10px 14px;
    padding-bottom: 14px;
    margin-bottom: 12px;
    border-bottom: 1px solid rgba(var(--v-theme-on-surface), 0.07);
}

.pairs-overview-search-group {
    flex: 1 1 260px;
    max-width: 360px;
    min-width: 0;
}

.pairs-overview-search {
    width: 100%;
}

.pairs-overview-meta-group {
    display: flex;
    align-items: center;
    gap: 8px;
}

/* Side-by-side Bill Comparison Flow */
.pairs-flow-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
}

.pairs-flow-row {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px 16px;
    border: 1px solid rgba(var(--v-border-color), var(--v-border-opacity));
    border-radius: 6px;
    background: rgb(var(--v-theme-surface));
    transition: border-color 150ms ease, background-color 150ms ease;
}

.pairs-flow-row:hover {
    border-color: rgba(var(--v-theme-primary), 0.36);
    background: rgba(var(--v-theme-on-surface), 0.015);
}

.pairs-flow-row__meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
}

.pairs-flow-row__tags {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
}

.pairs-flow-row__timestamp {
    font-size: 0.75rem;
    color: rgba(var(--v-theme-on-surface), 0.54);
}

.pairs-comparison-flow {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 36px minmax(0, 1fr) auto;
    align-items: center;
    gap: 12px;
}

.pairs-bill-slot {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
    padding: 8px 12px;
    border-radius: 6px;
    background: rgba(var(--v-theme-on-surface), 0.02);
}

.pairs-bill-header {
    display: flex;
    align-items: center;
    min-width: 0;
}

.pairs-bill-link {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: 100%;
    padding: 0;
    border: 0;
    background: transparent;
    color: rgb(var(--v-theme-on-surface));
    text-align: start;
    cursor: pointer;
    transition: color 150ms ease;
}

.pairs-bill-link:hover,
.pairs-bill-link:focus-visible {
    color: rgb(var(--v-theme-primary));
}

.pairs-bill-link__icon {
    flex: 0 0 auto;
    opacity: 0.55;
    transition: opacity 150ms ease;
}

.pairs-bill-link:hover .pairs-bill-link__icon,
.pairs-bill-link:focus-visible .pairs-bill-link__icon {
    opacity: 1;
}

.pairs-bill-foot {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 6px 12px;
}

.pairs-bill-amount {
    font-size: 0.90625rem;
    font-weight: 600;
    color: rgb(var(--v-theme-on-surface));
}

.pairs-bill-date {
    font-size: 0.75rem;
    color: rgba(var(--v-theme-on-surface), 0.56);
}

.pairs-flow-connector {
    display: flex;
    align-items: center;
    justify-content: center;
}

.pairs-flow-connector__icon {
    color: rgba(var(--v-theme-on-surface), 0.45);
}

.pairs-flow-actions {
    display: flex;
    align-items: center;
    justify-content: flex-end;
}

@media (max-width: 767px) {
    .pairs-comparison-flow {
        grid-template-columns: 1fr;
        gap: 8px;
    }

    .pairs-flow-connector {
        padding-block: 2px;
    }

    .pairs-flow-actions {
        justify-content: flex-end;
    }
}

@media (max-width: 599px) {
    .pairs-overview-search-group {
        max-width: none;
    }
}
</style>
