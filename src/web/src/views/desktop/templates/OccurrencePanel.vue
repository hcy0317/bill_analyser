<template>
    <v-card
        class="occurrence-workspace h-100"
        :class="{ 'occurrence-workspace--compact': compact }"
        data-testid="schedule-occurrences"
    >
        <v-card-title class="finance-page-header title-and-toolbar d-flex align-center flex-wrap ga-2">
            <div class="occurrence-header__title">
                <span>{{ tt('Scheduled Occurrences') }}</span>
                <v-chip
                    v-if="!busy && items.length"
                    size="x-small"
                    color="default"
                    variant="outlined"
                    class="finance-tabular"
                >
                    {{ items.length }}
                </v-chip>
            </div>
            <v-spacer />
            <v-btn
                v-if="showScheduleLink"
                variant="text"
                size="small"
                color="default"
                to="/schedule/list"
            >
                {{ tt('Manage Scheduled Plans') }}
                <v-icon end :icon="mdiArrowRight" size="16" />
            </v-btn>
            <div class="occurrence-header__controls">
                <v-select
                    v-model="status"
                    :items="filters"
                    :label="tt('Status')"
                    variant="outlined"
                    density="compact"
                    :disabled="busy"
                    hide-details
                    class="occurrence-status-select"
                    @update:model-value="load()"
                />
                <v-btn variant="outlined" color="default" size="small" :disabled="busy" @click="discover">
                    {{ tt('Check Due Plans') }}
                </v-btn>
                <v-btn variant="text" size="small" color="default" :prepend-icon="mdiRefresh" :disabled="busy" @click="load()">
                    {{ tt('Refresh') }}
                </v-btn>
            </div>
        </v-card-title>
        <v-divider />
        <v-card-text class="occurrence-body">
            <div v-if="error" role="alert" class="finance-notice finance-notice--error mb-3">
                <span>{{ tt(error) }}</span>
            </div>
            <div v-if="discovery && (nextTemplateId || discovery.hasDateBacklog)" role="status" class="finance-notice finance-notice--info mb-3">
                <span>{{ tt('More plans or dates remain. Check due plans again to continue.') }}</span>
            </div>
            <div v-if="discovery?.invalidPlanIds.length" role="status" class="finance-notice finance-notice--warning mb-3">
                <span>{{ tt('Some plans have invalid rules or amounts. Review these plan IDs:') }} {{ discovery.invalidPlanIds.join(', ') }}</span>
            </div>
            <v-progress-linear v-if="busy" indeterminate color="primary" class="mb-2" :aria-label="tt('Loading')" />
            <div v-if="!busy && !error && !items.length" class="finance-empty-stage">
                <v-icon :icon="mdiCalendarClockOutline" size="36" class="finance-empty-stage__icon" />
                <div class="finance-empty-stage__title">{{ tt('No occurrences in this view') }}</div>
                <div class="finance-empty-stage__subtitle">
                    {{ tt('Occurrences use the saved UTC offset. Confirming only marks them for matching; no transaction is created.') }}
                </div>
                <div class="finance-empty-stage__actions">
                    <v-btn variant="outlined" color="default" size="small" :disabled="busy" @click="discover">
                        {{ tt('Check Due Plans') }}
                    </v-btn>
                </div>
            </div>
            <v-list v-if="items.length" class="occurrence-list">
                <v-list-item v-for="item in items" :key="item.id" class="occurrence-row">
                    <div class="occurrence-row__top">
                        <div class="occurrence-row__identity">
                            <span class="text-subtitle-2 font-weight-medium occurrence-row__name">{{ item.templateSnapshot.name }}</span>
                            <v-chip size="x-small" :color="statusChipColor(item)" variant="outlined">
                                {{ tt(occurrenceStatusLabel(item)) }}
                            </v-chip>
                            <span class="text-caption text-medium-emphasis finance-tabular">
                                {{ item.expectedDate }}<template v-if="item.occurrenceDate && item.occurrenceDate !== item.expectedDate"> ({{ tt('Original Date') }}: {{ item.occurrenceDate }})</template>
                            </span>
                            <span v-if="item.comment" class="text-caption text-medium-emphasis occurrence-row__comment">· {{ item.comment }}</span>
                        </div>
                        <span class="occurrence-item-amount finance-tabular">
                            {{ formatAmountToLocalizedNumerals(item.amountCents) }} {{ item.templateSnapshot.sourceCurrency || '—' }}
                        </span>
                    </div>
                    <div class="occurrence-row__bottom">
                        <div class="occurrence-row__meta">
                            <v-progress-linear
                                v-if="allocationProgress(item) !== null"
                                :model-value="allocationProgress(item)!"
                                :color="allocationProgress(item)! >= 100 ? 'success' : 'primary'"
                                height="4"
                                rounded
                                class="occurrence-row__progress"
                            />
                            <div class="occurrence-row__metrics text-caption text-medium-emphasis finance-tabular">
                                <span>{{ tt('Net Allocated') }}: <strong>{{ money(item.matchedAmountCents) }}</strong></span>
                                <span aria-hidden="true">·</span>
                                <span>{{ tt('Remaining Planned') }}: <strong>{{ money(item.remainingAmountCents) }}</strong></span>
                                <span aria-hidden="true">·</span>
                                <span :class="(item.overpaymentCents ?? 0) > 0 ? 'text-warning font-weight-medium' : ''">
                                    {{ tt('Overpayment') }}: <strong>{{ money(item.overpaymentCents) }}</strong>
                                </span>
                            </div>
                        </div>
                        <div class="occurrence-row__actions">
                            <v-btn
                                v-if="item.status === 'pending'"
                                size="small"
                                variant="outlined"
                                color="primary"
                                density="comfortable"
                                :disabled="busy"
                                @click="changeStatus(item, 'to_match')"
                            >
                                {{ tt('Confirm for Matching') }}
                            </v-btn>
                            <v-btn
                                size="small"
                                variant="outlined"
                                color="default"
                                density="comfortable"
                                :disabled="busy || !!matching"
                                @click="matching = item"
                            >
                                {{ tt('Actual Bill Allocations') }}
                            </v-btn>
                            <v-btn
                                size="small"
                                variant="text"
                                color="default"
                                density="comfortable"
                                :disabled="busy"
                                @click="edit(item, formatAmountToLocalizedNumerals)"
                            >
                                {{ tt('Edit This Occurrence') }}
                            </v-btn>
                            <v-btn
                                v-if="item.status !== 'skipped'"
                                size="small"
                                variant="text"
                                color="default"
                                density="comfortable"
                                :disabled="busy"
                                @click="changeStatus(item, 'skipped')"
                            >
                                {{ tt('Skip This Occurrence') }}
                            </v-btn>
                            <v-btn
                                v-else
                                size="small"
                                variant="outlined"
                                color="default"
                                density="comfortable"
                                :disabled="busy"
                                @click="changeStatus(item, 'pending')"
                            >
                                {{ tt('Restore Occurrence') }}
                            </v-btn>
                        </div>
                    </div>
                </v-list-item>
            </v-list>
            <v-btn v-if="hasMore" variant="text" size="small" class="mt-2 align-self-start" :disabled="busy" @click="load(true)">
                {{ tt('Load More') }}
            </v-btn>
            <div v-if="draft" class="occurrence-editor-card">
                <div class="d-flex align-center justify-space-between ga-2 mb-3">
                    <h3 class="text-subtitle-1 font-weight-medium mb-0">{{ tt('Edit This Occurrence') }}</h3>
                    <v-btn variant="text" size="small" color="default" :disabled="busy" @click="draft = null">{{ tt('Close') }}</v-btn>
                </div>
                <v-form @submit.prevent="saveDraft(parseAmountFromLocalizedNumerals)">
                    <div class="occurrence-editor-grid">
                        <v-text-field
                            v-model="draft.amountText"
                            :label="tt('Amount')"
                            inputmode="decimal"
                            variant="outlined"
                            density="compact"
                            hide-details
                            :disabled="busy"
                        />
                        <v-text-field
                            v-model="draft.expectedDate"
                            :label="tt('Expected Date')"
                            type="date"
                            variant="outlined"
                            density="compact"
                            hide-details
                            :disabled="busy"
                        />
                    </div>
                    <v-text-field
                        v-model="draft.comment"
                        :label="tt('Comment')"
                        maxlength="2000"
                        variant="outlined"
                        density="compact"
                        hide-details
                        class="mb-3"
                        :disabled="busy"
                    />
                    <div class="d-flex flex-wrap ga-2">
                        <v-btn type="submit" color="primary" variant="outlined" size="small" :disabled="busy">{{ tt('Save') }}</v-btn>
                        <v-btn variant="text" color="default" size="small" :disabled="busy" @click="draft = null">{{ tt('Cancel') }}</v-btn>
                    </div>
                </v-form>
            </div>
            <occurrence-matches
                v-if="matching"
                :occurrence-id="matching.id"
                :currency="matching.templateSnapshot.sourceCurrency"
                @changed="onOccurrenceMatchesChanged"
                @close="matching = null"
            />
        </v-card-text>
    </v-card>
</template>

<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue';
import { mdiArrowRight, mdiCalendarClockOutline, mdiRefresh } from '@mdi/js';
import { useI18n } from '@/locales/helpers.ts';
import { useBudgetStore } from '@/stores/budget.ts';
import { useScheduleOccurrences } from '@/views/base/templates/useScheduleOccurrences.ts';
import { occurrenceStatusLabel, type ScheduleOccurrence } from '@/models/schedule_occurrence.ts';
import OccurrenceMatches from './OccurrenceMatches.vue';

defineProps<{ showScheduleLink?: boolean; compact?: boolean }>();
const emit = defineEmits<{ pendingCount: [count: number] }>();

const matching = ref<ScheduleOccurrence | null>(null);
const { tt, formatAmountToLocalizedNumerals, parseAmountFromLocalizedNumerals } = useI18n();
const budgetStore = useBudgetStore();
const {
    items,
    status,
    busy,
    error,
    discovery,
    nextTemplateId,
    hasMore,
    draft,
    load,
    discover,
    edit,
    changeStatus,
    saveDraft
} = useScheduleOccurrences();

const money = (value: number | null | undefined): string => (
    typeof value === 'number' ? formatAmountToLocalizedNumerals(value) : '—'
);

function onOccurrenceMatchesChanged(): void {
    budgetStore.invalidateBudgetList();
    void load();
}

const filters = computed(() => ['active', 'completed', 'pending', 'to_match', 'skipped'].map((value, index) => ({
    value,
    title: tt(['Unresolved Occurrences', 'Fully Matched', 'Pending', 'To Match', 'Skipped'][index]!)
})));

function statusChipColor(item: ScheduleOccurrence): string {
    if (item.status === 'skipped') return 'default';
    if (item.remainingAmountCents === null) return 'warning';
    if (item.status === 'to_match' && item.remainingAmountCents === 0) return 'success';
    return item.status === 'to_match' ? 'primary' : 'warning';
}

function allocationProgress(item: ScheduleOccurrence): number | null {
    if (item.amountCents <= 0 || typeof item.matchedAmountCents !== 'number') return null;
    return Math.min(100, Math.max(0, Math.round((item.matchedAmountCents / item.amountCents) * 100)));
}

watch(
    () => [items.value, status.value, busy.value, error.value] as const,
    ([currentItems, currentStatus, isBusy, currentError]) => {
        if (isBusy || currentError) return;
        if (currentStatus === 'active' || currentStatus === 'pending') {
            emit('pendingCount', currentItems.filter(item => item.status === 'pending').length);
        }
    }
);

defineExpose({ refresh: () => load() });
onMounted(() => load());
</script>

<style scoped>
.occurrence-workspace :deep(.v-list-item__content) {
    min-width: 0;
    width: 100%;
}

.occurrence-header__title {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    min-width: 0;
}

.occurrence-header__controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 8px;
    min-width: 0;
}

.occurrence-status-select {
    flex: 0 0 144px !important;
    width: 144px;
    max-width: 144px;
}

.occurrence-body {
    padding: 12px 20px 16px !important;
    flex: 1 1 auto;
    display: flex;
    flex-direction: column;
}

.occurrence-row {
    padding: 10px 0 !important;
}

.occurrence-row__top {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 4px 12px;
}

.occurrence-row__identity {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 8px;
    min-width: 0;
    flex: 1 1 200px;
}

.occurrence-row__name,
.occurrence-row__comment {
    overflow-wrap: anywhere;
}

.occurrence-row__bottom {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 6px 12px;
    margin-top: 6px;
}

.occurrence-row__meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 10px;
    min-width: 0;
    flex: 1 1 220px;
}

.occurrence-row__progress {
    flex: 0 0 72px;
    width: 72px;
}

.occurrence-row__metrics {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 6px;
    min-width: 0;
}

.occurrence-row__actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 6px;
}

.occurrence-workspace--compact .occurrence-header__controls {
    width: 100%;
}

.occurrence-workspace--compact .occurrence-status-select {
    flex: 1 1 132px !important;
    width: auto;
    max-width: none;
}

.occurrence-workspace--compact .occurrence-row__bottom {
    flex-direction: column;
    align-items: stretch;
    gap: 8px;
}

.occurrence-workspace--compact .occurrence-row__meta {
    flex: 0 0 auto;
}

.occurrence-editor-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
    margin-bottom: 12px;
}

@media (max-width: 599px) {
    .occurrence-body {
        padding: 12px 16px 14px !important;
    }

    .occurrence-status-select {
        flex: 1 1 100%;
    }

    .occurrence-editor-grid {
        grid-template-columns: 1fr;
    }
}
</style>
