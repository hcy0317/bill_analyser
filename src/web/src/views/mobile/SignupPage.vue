<template>
    <f7-page>
        <f7-navbar>
            <f7-nav-left :back-link="currentStep === 'basicSetting' ? tt('Back') : false">
                <f7-link v-if="currentStep !== 'basicSetting'" @click="previousStep">{{ tt('Previous') }}</f7-link>
            </f7-nav-left>
            <f7-nav-title :title="tt('Sign Up')"></f7-nav-title>
            <f7-nav-right>
                <f7-link v-if="currentStep !== 'presetCategories'" :class="{ disabled: inputIsEmpty || submitting || completed }" @click="nextStep">{{ tt('Next') }}</f7-link>
                <f7-link v-else :class="{ disabled: submitting || completed || (presetsSelected && !defaultsReady) }" :text="tt('Submit')" @click="submit"></f7-link>
            </f7-nav-right>
        </f7-navbar>

        <template v-if="currentStep === 'basicSetting'">
        <f7-list form strong inset dividers class="margin-vertical">
            <f7-list-input
                type="text"
                autocomplete="username"
                clear-button
                :label="tt('Username')"
                :placeholder="tt('Your username')"
                v-model:value="user.username"
            ></f7-list-input>

            <f7-list-input
                type="password"
                autocomplete="new-password"
                clear-button
                :label="tt('Password')"
                :placeholder="tt('Your password, at least 6 characters')"
                v-model:value="user.password"
            ></f7-list-input>

            <f7-list-input
                type="password"
                autocomplete="new-password"
                clear-button
                :label="tt('Confirm Password')"
                :placeholder="tt('Re-enter the password')"
                v-model:value="user.confirmPassword"
            ></f7-list-input>

            <f7-list-input
                type="email"
                autocomplete="email"
                clear-button
                :label="tt('E-mail')"
                :placeholder="tt('Your email address')"
                v-model:value="user.email"
            ></f7-list-input>

            <f7-list-input
                type="text"
                autocomplete="nickname"
                clear-button
                :label="tt('Nickname')"
                :placeholder="tt('Your nickname')"
                v-model:value="user.nickname"
            ></f7-list-input>

            <f7-list-item class="ebk-list-item-error-info" v-if="inputIsInvalid" :footer="tt(inputInvalidProblemMessage)"></f7-list-item>
        </f7-list>

        <f7-list strong inset dividers class="margin-vertical">
            <f7-list-item
                class="list-item-with-header-and-title list-item-no-item-after"
                link="#"
                :header="languageTitle"
                :title="currentLanguageName"
                @click="showLanguagePopup = true"
            >
                <list-item-selection-popup value-type="item"
                                           key-field="languageTag" value-field="languageTag"
                                           title-field="nativeDisplayName" after-field="displayName"
                                           :title="languageTitle"
                                           :enable-filter="true"
                                           :filter-placeholder="tt('Language')"
                                           :filter-no-items-text="tt('No results')"
                                           :items="allLanguages"
                                           v-model:show="showLanguagePopup"
                                           v-model="currentLocale">
                </list-item-selection-popup>
            </f7-list-item>

            <f7-list-item
                class="list-item-with-header-and-title list-item-no-item-after"
                link="#"
                :header="tt('Default Currency')"
                @click="showDefaultCurrencyPopup = true"
            >
                <template #title>
                    <f7-block class="no-padding no-margin">
                        <span>{{ getCurrencyName(user.defaultCurrency) }}&nbsp;</span>
                        <small class="smaller">{{ user.defaultCurrency }}</small>
                    </f7-block>
                </template>
                <list-item-selection-popup value-type="item"
                                           key-field="currencyCode" value-field="currencyCode"
                                           title-field="displayName" after-field="currencyCode"
                                           :title="tt('Default Currency')"
                                           :enable-filter="true"
                                           :filter-placeholder="tt('Currency')"
                                           :filter-no-items-text="tt('No results')"
                                           :items="allCurrencies"
                                           v-model:show="showDefaultCurrencyPopup"
                                           v-model="user.defaultCurrency">
                </list-item-selection-popup>
            </f7-list-item>

            <f7-list-item
                link="#"
                class="list-item-with-header-and-title list-item-no-item-after"
                :header="tt('First Day of Week')"
                :title="currentDayOfWeekName"
                @click="showFirstDayOfWeekPopup = true"
            >
                <list-item-selection-popup value-type="item"
                                           key-field="type" value-field="type"
                                           title-field="displayName"
                                           :title="tt('First Day of Week')"
                                           :enable-filter="true"
                                           :filter-placeholder="tt('Date')"
                                           :filter-no-items-text="tt('No results')"
                                           :items="allWeekDays"
                                           v-model:show="showFirstDayOfWeekPopup"
                                           v-model="user.firstDayOfWeek">
                </list-item-selection-popup>
            </f7-list-item>
        </f7-list>

        <f7-block><f7-button :disabled="submitting || completed" @click="skipPresets">{{ tt('Create account without presets') }}</f7-button></f7-block>
        </template>
        <f7-block v-if="currentStep === 'presetAccounts'">
            <h2>{{ tt('Preset Accounts') }}</h2>
            <f7-list strong inset>
                <f7-list-item :title="tt('Add preset accounts and matching rules')">
                    <f7-toggle :disabled="submitting || completed" :checked="usePresetAccounts" @toggle:change="usePresetAccounts = $event" />
                </f7-list-item>
            </f7-list>
            <registration-preset-preview v-if="defaultsReady && defaults" :defaults="defaults" kind="accounts" :enabled="usePresetAccounts" />
        </f7-block>
        <f7-block v-if="currentStep === 'presetCategories'">
            <h2>{{ tt('Preset Categories') }}</h2>
            <f7-list strong inset>
                <f7-list-item :title="tt('Add preset categories and matching rules')">
                    <f7-toggle :disabled="submitting || completed" :checked="usePresetCategories" @toggle:change="usePresetCategories = $event" />
                </f7-list-item>
            </f7-list>
            <registration-preset-preview v-if="defaultsReady && defaults" :defaults="defaults" kind="categories" :enabled="usePresetCategories" />
        </f7-block>
        <f7-block v-if="defaultsLoading" role="status">{{ tt('Loading presets') }}</f7-block>
        <f7-block v-if="defaultsError" role="alert">
            <p>{{ tt('Unable to load presets. Retry or turn off both preset options to register.') }}</p>
            <f7-link @click="loadDefaults">{{ tt('Retry') }}</f7-link>
        </f7-block>
    </f7-page>
</template>

<script setup lang="ts">
import { ref, computed } from 'vue';
import type { Router } from 'framework7/types';

import type { LanguageOption } from '@/locales/index.ts';
import { useI18n } from '@/locales/helpers.ts';
import { useI18nUIComponents, showLoading, hideLoading } from '@/lib/ui/mobile.ts';
import RegistrationPresetPreview from '@/components/common/RegistrationPresetPreview.vue';
import { useRegistrationDefaults } from '@/views/base/useRegistrationDefaults';
import { useSignupPageBase } from '@/views/base/SignupPageBase.ts';

import { useRootStore } from '@/stores/index.ts';

import type { TypeAndDisplayName } from '@/core/base.ts';
import type { LocalizedCurrencyInfo } from '@/core/currency.ts';


import { findDisplayNameByType } from '@/lib/common.ts';
import { isUserLogined } from '@/lib/userstate.ts';

const props = defineProps<{
    f7router: Router.Router;
}>();

const { tt, getAllLanguageOptions, getAllCurrencies, getAllWeekDays, getCurrencyName } = useI18n();
const { showAlert, showToast } = useI18nUIComponents();

const {
    user,
    submitting,
    languageTitle,
    currentLocale,
    currentLanguageName,
    inputEmptyProblemMessage,
    inputInvalidProblemMessage,
    inputIsEmpty,
    inputIsInvalid,
    doAfterSignupSuccess
} = useSignupPageBase();

const rootStore = useRootStore();

const { defaults, defaultsReady, defaultsError, defaultsLoading, usePresetAccounts, usePresetCategories, defaultPackage, loadDefaults } = useRegistrationDefaults(currentLocale);
const currentStep = ref('basicSetting');
const presetsSelected = computed(() => usePresetAccounts.value || usePresetCategories.value);
const completed = ref(false);
const showLanguagePopup = ref<boolean>(false);
const showDefaultCurrencyPopup = ref<boolean>(false);
const showFirstDayOfWeekPopup = ref<boolean>(false);

const allLanguages = computed<LanguageOption[]>(() => getAllLanguageOptions(false));
const allCurrencies = computed<LocalizedCurrencyInfo[]>(() => getAllCurrencies());
const allWeekDays = computed<TypeAndDisplayName[]>(() => getAllWeekDays());
const currentDayOfWeekName = computed<string | null>(() => findDisplayNameByType(allWeekDays.value, user.value.firstDayOfWeek));

function nextStep(): void {
    if (submitting.value || completed.value) return;
    const problem = inputEmptyProblemMessage.value || inputInvalidProblemMessage.value;
    if (problem) { showAlert(problem); return; }
    currentStep.value = currentStep.value === 'basicSetting' ? 'presetAccounts' : 'presetCategories';
}
function previousStep(): void {
    if (submitting.value || completed.value) return;
    currentStep.value = currentStep.value === 'presetCategories' ? 'presetAccounts' : 'basicSetting';
}

function skipPresets(): void {
    if (submitting.value || completed.value) return;
    usePresetAccounts.value = false;
    usePresetCategories.value = false;
    submit();
}

function submit(): void {
    if (submitting.value || completed.value) return;
    const router = props.f7router;

    const problemMessage = inputEmptyProblemMessage.value || inputInvalidProblemMessage.value;

    if (problemMessage) {
        showAlert(problemMessage);
        return;
    }

    if (presetsSelected.value && !defaultsReady.value) {
        showToast('Unable to load presets. Retry or turn off both preset options to register.');
        return;
    }
    submitting.value = true;
    showLoading(() => submitting.value);


    rootStore.register({
        user: user.value,
        presetCategories: [],
        defaultPackage: defaultPackage.value
    }).then(response => {
        completed.value = true;
        if (!isUserLogined()) {
            submitting.value = false;
            hideLoading();

            if (usePresetCategories.value && !response.presetCategoriesSaved) {
                showToast('You have been successfully registered, but there was an failure when adding preset categories. You can re-add preset categories in settings page anytime.', 5000);
            } else if (response.needVerifyEmail) {
                showToast('You have been successfully registered. An account activation link has been sent to your email address, please activate your account first.', 5000);
            } else {
                showToast('You have been successfully registered');
            }

            router.navigate('/login');
            return;
        }

        doAfterSignupSuccess(response);
        submitting.value = false;
        hideLoading();

        if (usePresetCategories.value && !response.presetCategoriesSaved) {
            showToast('You have been successfully registered, but there was an failure when adding preset categories. You can re-add preset categories in settings page anytime.');
        } else {
            showToast('You have been successfully registered');
        }

        router.navigate('/');
    }).catch(error => {
        submitting.value = false;
        hideLoading();

        if (!error.processed) {
            showToast(error.message || error);
        }
    });
}
</script>
