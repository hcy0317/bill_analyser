import { ref, computed, watch, onMounted, type Ref } from 'vue';
import services from '@/lib/services';
import type { RegistrationDefaults } from '@/models/registration_defaults';
import type { RegisterDefaultPackage } from '@/models/user';

export function useRegistrationDefaults(language: Ref<string>) {
    const defaults = ref<RegistrationDefaults>();
    const defaultsLoading = ref(false);
    const defaultsError = ref(false);
    const usePresetAccounts = ref(false);
    const usePresetCategories = ref(false);
    let request = 0;
    const defaultsReady = computed(() => !!defaults.value && !defaultsLoading.value && !defaultsError.value);
    const defaultPackage = computed<RegisterDefaultPackage | undefined>(() => usePresetCategories.value
        ? (usePresetAccounts.value ? 'standard_daily_v1' : 'standard_categories_v1')
        : (usePresetAccounts.value ? 'standard_accounts_v1' : undefined));

    async function loadDefaults(): Promise<void> {
        const current = ++request;
        defaultsLoading.value = true;
        defaultsError.value = false;
        defaults.value = undefined;
        try {
            const response = await services.getRegistrationDefaults(language.value);
            if (current !== request) return;
            if (!response.data.success || response.data.result?.version !== 'standard_daily_v1') throw new Error('Invalid registration defaults');
            defaults.value = response.data.result;
        } catch {
            if (current === request) defaultsError.value = true;
        } finally {
            if (current === request) defaultsLoading.value = false;
        }
    }
    watch(language, loadDefaults);
    onMounted(loadDefaults);
    return { defaults, defaultsLoading, defaultsError, defaultsReady, usePresetAccounts, usePresetCategories, defaultPackage, loadDefaults };
}
