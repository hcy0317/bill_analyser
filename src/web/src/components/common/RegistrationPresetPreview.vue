<template>
    <section class="registration-presets" :aria-label="tt(kind === 'accounts' ? 'Preset Accounts' : 'Preset Categories')">
        <p v-if="kind === 'accounts'" class="registration-presets-caption">{{ tt(enabled ? 'Selected accounts and their matching rules will be created with zero opening balances.' : 'Only the following basic accounts will be created. Enable presets to add accounts and matching rules.') }}</p>
        <p v-else class="registration-presets-caption">{{ tt(enabled ? 'These categories and their matching rules will be created exactly as shown.' : 'No preset categories or category rules will be created.') }}</p>
        <p class="registration-presets-caption" v-if="kind === 'accounts' || enabled">{{ tt(kind === 'accounts' ? '{count} preset accounts' : '{count} preset categories', { count: itemCount }) }} · {{ tt('{count} matching rules', { count: ruleCount }) }}</p>
        <details v-for="item in items" :key="item.name" class="registration-preset-row" :class="{ 'registration-preset-unselected': kind === 'categories' && !enabled }">
            <summary><ItemIcon :icon-type="kind === 'accounts' ? 'account' : 'category'" :icon-id="item.icon" :color="item.color" /><strong>{{ item.name }}</strong><span v-if="'subCategories' in item">{{ item.subCategories.length }} {{ tt('Subcategories') }}</span></summary>
            <template v-if="'subCategories' in item">
                <div v-for="child in item.subCategories" :key="child.name" class="registration-preset-child">
                    <h5>{{ child.name }}</h5>
                    <p v-for="rule in child.rules" :key="rule.name" class="registration-preset-rule">{{ rule.expression }}</p>
                    <p v-if="!child.rules.length" class="registration-presets-caption">{{ tt('No keyword rule; choose this category manually.') }}</p>
                </div>
            </template>
            <p v-for="rule in item.rules" :key="rule.name" class="registration-preset-rule">{{ rule.expression }}</p>
            <p v-if="!('subCategories' in item) && !item.rules.length" class="registration-presets-caption">{{ tt('No preset matching rules') }}</p>
        </details>
    </section>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import { useI18n } from '@/locales/helpers';
import type { RegistrationDefaults, RegistrationPresetItem, RegistrationPresetCategory } from '@/models/registration_defaults';
const props = defineProps<{ defaults: RegistrationDefaults; kind: 'accounts' | 'categories'; enabled: boolean }>();
const { tt } = useI18n();
const items = computed<(RegistrationPresetItem | RegistrationPresetCategory)[]>(() => props.kind === 'categories'
    ? props.defaults.categories : props.enabled ? props.defaults.accounts : props.defaults.baseAccounts);
const itemCount = computed(() => items.value.reduce((count, item) => count + 1 + ('subCategories' in item ? item.subCategories.length : 0), 0));
const ruleCount = computed(() => items.value.reduce((count, item) => count + item.rules.length + ('subCategories' in item ? item.subCategories.reduce((total, child) => total + child.rules.length, 0) : 0), 0));
</script>

<style scoped>
.registration-presets { max-height: 45vh; overflow-y: auto; }
.registration-presets-caption { font-size: 0.8125rem; opacity: 0.72; margin: 8px 0 16px; }
.registration-preset-row { border-bottom: 1px solid currentColor; border-color: color-mix(in srgb, currentColor 12%, transparent); }
.registration-preset-row summary { display: flex; align-items: center; justify-content: space-between; gap: 16px; padding: 14px 4px; cursor: pointer; font-weight: 500; }
.registration-preset-row summary span { opacity: 0.6; font-size: 0.75rem; font-weight: normal; }
.registration-preset-row summary strong { flex: 1; font-weight: 500; }
.registration-preset-row summary::after { content: '›'; font-size: 1.25rem; opacity: 0.6; }
.registration-preset-row[open] > summary::after { transform: rotate(90deg); }
.registration-preset-child { padding: 8px 16px; }
.registration-preset-child h5 { margin: 0 0 6px; font-size: 0.875rem; }
.registration-preset-rule { margin: 4px 0 12px; font-size: 0.8125rem; overflow-wrap: anywhere; line-height: 1.65; opacity: 0.8; }
.registration-preset-unselected { opacity: 0.55; }
</style>
