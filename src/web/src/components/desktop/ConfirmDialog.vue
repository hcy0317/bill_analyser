<template>
    <v-dialog min-width="400" max-width="600" :model-value="showState" @update:model-value="onVisibilityChange">
        <v-card @keydown.backspace.prevent="settle(false)">
            <v-toolbar :color="finalColor">
                <v-toolbar-title>{{ titleContent }}</v-toolbar-title>
            </v-toolbar>
            <v-card-text class="pa-4 pb-6">
                <p v-if="textContent">{{ textContent }}</p>

                <!-- 警告信息 -->
                <v-alert
                    v-if="warningContent"
                    type="warning"
                    variant="tonal"
                    class="mt-3"
                    density="compact"
                >
                    <template #text>
                        <div v-html="warningContent"></div>
                    </template>
                </v-alert>

                <!-- 详细信息列表 -->
                <v-list v-if="detailsContent && detailsContent.length > 0" dense class="mt-3">
                    <v-list-item v-for="(detail, index) in detailsContent" :key="index" class="px-0">
                        <template #prepend>
                            <v-icon size="small" :icon="mdiCircleSmall" />
                        </template>
                        <v-list-item-title class="text-body-2 text-wrap">{{ detail }}</v-list-item-title>
                    </v-list-item>
                </v-list>
            </v-card-text>
            <v-card-actions class="px-4 pb-4">
                <v-spacer></v-spacer>
                <v-btn type="button" color="gray" @click="settle(false)">{{ tt('Cancel') }}</v-btn>
                <v-btn type="button" :color="finalColor" @click="settle(true)">{{ tt('OK') }}</v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref } from 'vue';

import { useI18n } from '@/locales/helpers.ts';
import { mdiCircleSmall } from '@mdi/js';

import { isString, isObject } from '@/lib/common.ts';

const props = defineProps<{
    show?: boolean;
    color?: string;
    title?: string;
    text?: string;
}>();

const emit = defineEmits<{
    (e: 'update:show', value: boolean): void;
}>();

const { tt, tm } = useI18n();

const showState = ref<boolean>(false);
const titleContent = ref<string>(props.title || tt('global.app.title'));
const textContent = ref<string>(props.text || '');
const warningContent = ref<string>('');
const detailsContent = ref<string[]>([]);
const finalColor = ref<string>(props.color || 'primary');

let resolveFunc: ((value: boolean) => void) | null = null;

function open(titleOrText: string, textOrOptions?: string | Record<string, unknown>, options?: Record<string, unknown>): Promise<boolean> {
    resolveFunc?.(false);
    warningContent.value = '';
    detailsContent.value = [];

    if (!textOrOptions || isObject(textOrOptions)) { // only one parameter or second parameter is options
        titleContent.value = tt('global.app.title');

        if (!textOrOptions) {
            textContent.value = tt(titleOrText);
        } else {
            const actualOptions = textOrOptions as Record<string, unknown>;
            textContent.value = tt(titleOrText, actualOptions);

            // 提取警告和详情
            if (isString(actualOptions['warning'])) {
                warningContent.value = tm(actualOptions['warning'] as string, actualOptions);
            }
            if (Array.isArray(actualOptions['details'])) {
                detailsContent.value = (actualOptions['details'] as string[]).map(d => tm(d, actualOptions));
            }
        }
    } else if (isString(textOrOptions)) { // second parameter is text
        if (!options) {
            titleContent.value = tt(titleOrText);
            textContent.value = tt(textOrOptions);
        } else {
            titleContent.value = tt(titleOrText, options);
            textContent.value = tt(textOrOptions, options);

            // 提取警告和详情
            if (isString(options['warning'])) {
                warningContent.value = tm(options['warning'] as string, options);
            }
            if (Array.isArray(options['details'])) {
                detailsContent.value = (options['details'] as string[]).map(d => tm(d, options));
            }
        }
    }

    if (textOrOptions && isObject(textOrOptions) && isString(textOrOptions['color'])){
        finalColor.value = (textOrOptions['color'] as string) || 'primary';
    } else if (options && isString(options['color'])) {
        finalColor.value = (options['color'] as string) || 'primary';
    }

    return new Promise<boolean>(resolve => {
        resolveFunc = resolve;
        if (!showState.value) {
            showState.value = true;
            emit('update:show', true);
        }
    });
}

function settle(confirmed: boolean): void {
    const resolve = resolveFunc;
    if (!resolve) return;
    resolveFunc = null;
    showState.value = false;
    emit('update:show', false);
    resolve(confirmed);
}

function onVisibilityChange(visible: boolean): void {
    if (!visible) settle(false);
}

onBeforeUnmount(() => settle(false));

defineExpose({
    open
});
</script>
