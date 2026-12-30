<template>
    <section data-testid="schedule-occurrences">
        <f7-block-title>{{ tt('Scheduled Occurrences') }}</f7-block-title>
        <f7-block>
            <p>{{ tt('Occurrences use the saved UTC offset. Confirming only marks them for matching; no transaction is created.') }}</p>
            <f7-button fill :disabled="busy" @click="discover">{{ tt('Check Due Plans') }}</f7-button>
            <f7-button :disabled="busy" @click="load()">{{ tt('Refresh') }}</f7-button>
            <p v-if="error" role="alert">{{ tt(error) }}</p>
            <p v-if="discovery && (nextTemplateId || discovery.hasDateBacklog)">{{ tt('More plans or dates remain. Check due plans again to continue.') }}</p>
            <p v-if="discovery?.invalidPlanIds.length">{{ tt('Some plans have invalid rules or amounts. Review these plan IDs:') }} {{ discovery.invalidPlanIds.join(', ') }}</p>
        </f7-block>
        <f7-list strong inset>
            <f7-list-input type="select" :label="tt('Status')" v-model:value="status" :disabled="busy" @change="load()">
                <option value="active">{{ tt('Unresolved Occurrences') }}</option>
                <option value="completed">{{ tt('Fully Matched') }}</option>
                <option value="pending">{{ tt('Pending') }}</option>
                <option value="to_match">{{ tt('To Match') }}</option>
                <option value="skipped">{{ tt('Skipped') }}</option>
            </f7-list-input>
            <f7-list-item v-for="item in items" :key="item.id" :title="item.templateSnapshot.name">
                <template #footer>
                    <div>{{ item.expectedDate }} · {{ formatAmountToLocalizedNumerals(item.amountCents) }} {{ item.templateSnapshot.sourceCurrency || '—' }}</div>
                    <div>{{ tt('Original Date') }}: {{ item.occurrenceDate }} · {{ tt(occurrenceStatusLabel(item)) }}</div>
                    <div>{{ tt('Net Allocated') }}: {{ money(item.matchedAmountCents) }} · {{ tt('Remaining Planned') }}: {{ money(item.remainingAmountCents) }} · {{ tt('Overpayment') }}: {{ money(item.overpaymentCents) }}</div>
                    <f7-button :disabled="busy || !!matching" @click="matching = item">{{ tt('Actual Bill Allocations') }}</f7-button>
                    <f7-button :disabled="busy" @click="edit(item, formatAmountToLocalizedNumerals)">{{ tt('Edit This Occurrence') }}</f7-button>
                    <f7-button v-if="item.status === 'pending'" :disabled="busy" @click="changeStatus(item, 'to_match')">{{ tt('Confirm for Matching') }}</f7-button>
                    <f7-button v-if="item.status !== 'skipped'" :disabled="busy" @click="changeStatus(item, 'skipped')">{{ tt('Skip This Occurrence') }}</f7-button>
                    <f7-button v-else :disabled="busy" @click="changeStatus(item, 'pending')">{{ tt('Restore Occurrence') }}</f7-button>
                </template>
            </f7-list-item>
        </f7-list>
        <f7-block v-if="busy"><f7-preloader :aria-label="tt('Loading')" /></f7-block>
        <f7-block v-if="!busy && !error && !items.length">{{ tt('No occurrences in this view') }}</f7-block>
        <f7-block v-if="hasMore"><f7-button :disabled="busy" @click="load(true)">{{ tt('Load More') }}</f7-button></f7-block>
        <f7-block-title v-if="draft">{{ tt('Edit This Occurrence') }}</f7-block-title>
        <f7-list v-if="draft" strong inset>
            <f7-list-input type="text" inputmode="decimal" :label="tt('Amount')" v-model:value="draft.amountText" :disabled="busy" />
            <f7-list-input type="date" :label="tt('Expected Date')" v-model:value="draft.expectedDate" :disabled="busy" />
            <f7-list-input type="text" :label="tt('Comment')" v-model:value="draft.comment" maxlength="2000" :disabled="busy" />
            <f7-list-button :disabled="busy" @click="saveDraft(parseAmountFromLocalizedNumerals)">{{ tt('Save') }}</f7-list-button>
            <f7-list-button :disabled="busy" @click="draft = null">{{ tt('Cancel') }}</f7-list-button>
        </f7-list>
        <occurrence-matches v-if="matching" :occurrence-id="matching.id" :currency="matching.templateSnapshot.sourceCurrency" @changed="load()" @close="matching = null" />
    </section>
</template>
<script setup lang="ts">
import { onMounted, ref } from 'vue';
import { useI18n } from '@/locales/helpers.ts';
import { useScheduleOccurrences } from '@/views/base/templates/useScheduleOccurrences.ts';
import { occurrenceStatusLabel, type ScheduleOccurrence } from '@/models/schedule_occurrence.ts';
import OccurrenceMatches from './OccurrenceMatches.vue';
const matching = ref<ScheduleOccurrence | null>(null);
const { tt, formatAmountToLocalizedNumerals, parseAmountFromLocalizedNumerals } = useI18n();
const money = (value: number | null | undefined) => typeof value === 'number' ? formatAmountToLocalizedNumerals(value) : '—';
const { items, status, busy, error, discovery, nextTemplateId, hasMore, draft, load, discover, edit, changeStatus, saveDraft } = useScheduleOccurrences();
onMounted(() => load());
</script>
