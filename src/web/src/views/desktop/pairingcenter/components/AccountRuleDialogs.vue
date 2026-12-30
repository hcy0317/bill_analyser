<template>
    <v-dialog
        v-model="showEditDialog"
        class="account-rule-edit-dialog"
        width="calc(100vw - 32px)"
        max-width="720"
        persistent
    >
        <v-card class="account-rule-edit-card pa-2 pa-sm-4 pa-md-8">
            <template #title>
                <div class="d-flex w-100 align-center justify-center">
                    <h4 class="text-h4">{{ editingRule ? tt('Edit Rule') : tt('Create Rule') }}</h4>
                </div>
            </template>
            <v-card-text class="account-rule-edit-dialog-content mt-md-4 pt-0">
                <v-form>
                    <v-row>
                        <v-col cols="12" md="7">
                            <v-select
                                v-model="ruleForm.accountId"
                                :items="accountOptions"
                                item-title="name"
                                item-value="id"
                                density="comfortable"
                                variant="outlined"
                                :label="tt('Account')"
                                :disabled="saving || isAccountLocked"
                            >
                                <template #item="{ props: itemProps, item }">
                                    <v-list-item v-bind="itemProps" :title="item.raw.name">
                                        <template #prepend>
                                            <ItemIcon icon-type="account" :icon-id="item.raw.icon" :color="item.raw.color" />
                                        </template>
                                    </v-list-item>
                                </template>
                            </v-select>
                        </v-col>
                        <v-col cols="12" md="5">
                            <v-text-field
                                v-model.number="ruleForm.priority"
                                type="number"
                                density="comfortable"
                                variant="outlined"
                                :label="tt('Priority')"
                                :disabled="saving"
                            />
                        </v-col>
                        <v-col cols="12">
                            <category-rule-builder-fields
                                account-matching
                                v-model="ruleBuilderModel"
                                :auto-rule-name="autoRuleName"
                                :disabled="saving"
                                title="Account Matching"
                            />
                        </v-col>
                    </v-row>
                </v-form>
            </v-card-text>
            <v-card-text class="overflow-y-visible">
                <div class="account-rule-edit-dialog-actions w-100 d-flex justify-center mt-2 mt-sm-4 mt-md-6 gap-4">
                    <v-btn variant="tonal" :disabled="saving" @click="showEditDialog = false">
                        {{ tt('Cancel') }}
                    </v-btn>
                    <v-btn color="primary" :loading="saving" :disabled="saving" @click="$emit('save')">
                        {{ tt('Save') }}
                    </v-btn>
                </div>
            </v-card-text>
        </v-card>
    </v-dialog>

    <v-dialog v-model="showTestDialog" max-width="640">
        <v-card class="account-rule-confirm-dialog">
            <v-card-title class="px-5 pt-4 pb-3">{{ tt('Test Rule') }}: {{ testRuleName }}</v-card-title>
            <v-divider />
            <v-card-text class="px-5 pt-4 pb-2">
                <div class="text-caption text-medium-emphasis mb-3">{{ tt('Rule Test Context Scope') }}</div>
                <v-row dense>
                    <v-col cols="12" sm="6">
                        <v-text-field
                            v-model="testContext.counterparty"
                            data-testid="account-rule-test-counterparty"
                            variant="outlined"
                            density="compact"
                            :label="tt('Counterparty')"
                        />
                    </v-col>
                    <v-col cols="12" sm="6">
                        <v-text-field
                            v-model="testContext.paymentMethod"
                            data-testid="account-rule-test-payment-method"
                            variant="outlined"
                            density="compact"
                            :label="tt('Payment Method')"
                        />
                    </v-col>
                    <v-col cols="12" sm="6">
                        <v-text-field
                            v-model="testContext.description"
                            data-testid="account-rule-test-description"
                            variant="outlined"
                            density="compact"
                            :label="tt('Description')"
                        />
                    </v-col>
                    <v-col cols="12" sm="6">
                        <v-text-field
                            v-model="testContext.parserLabel"
                            data-testid="account-rule-test-parser-label"
                            variant="outlined"
                            density="compact"
                            :label="tt('Parser Label')"
                        />
                    </v-col>
                    <v-col cols="12" sm="6">
                        <v-select
                            v-model="testContext.role"
                            data-testid="account-rule-test-role"
                            :items="testRoleOptions"
                            item-title="title"
                            item-value="value"
                            variant="outlined"
                            density="compact"
                            :label="tt('Account Role')"
                        />
                    </v-col>
                    <v-col cols="12" sm="6">
                        <v-select
                            v-model="testContext.transactionType"
                            data-testid="account-rule-test-transaction-type"
                            :items="testTransactionTypeOptions"
                            item-title="title"
                            item-value="value"
                            variant="outlined"
                            density="compact"
                            :label="tt('Transaction Type')"
                        />
                    </v-col>
                </v-row>
                <v-alert
                    v-if="testResult !== null"
                    data-testid="account-rule-test-result"
                    :type="testResult.matched ? 'success' : 'warning'"
                    variant="tonal"
                    class="mt-3"
                >
                    <div class="font-weight-medium">
                        {{ tt('Single-Rule Match') }}: {{ testResult.matched ? tt('Match!') : tt('No match') }}
                    </div>
                    <div v-if="testResult.matchedFields?.length" class="text-caption mt-1">
                        {{ tt('Matched fields') }}: {{ testResult.matchedFields.join(', ') }}
                    </div>
                    <div v-if="typeof testResult.priority === 'number'" class="text-caption mt-1">
                        {{ tt('Priority') }}: {{ testResult.priority }}
                        <span v-if="testResult.fallbackUsed"> · {{ tt('Fallback matched') }}</span>
                    </div>
                    <div v-else-if="testResult.fallbackUsed" class="text-caption mt-1">
                        {{ tt('Fallback matched') }}
                    </div>
                </v-alert>
                <v-alert
                    v-if="arbitrationView"
                    data-testid="account-rule-test-arbitration"
                    :type="arbitrationView.alertType"
                    variant="tonal"
                    class="mt-2"
                >
                    <div class="font-weight-medium">
                        {{ tt('Final Arbitration Result') }}: {{ arbitrationView.headline }}
                    </div>
                    <div v-if="arbitrationView.winnerLabel" class="text-caption mt-1">
                        {{ tt('Winning rule') }}: {{ arbitrationView.winnerLabel }}
                    </div>
                    <div v-if="arbitrationView.conflictReason" class="text-caption mt-1">
                        {{ arbitrationView.conflictReason }}
                    </div>
                    <div v-if="arbitrationView.matchedRulesSummary" class="text-caption mt-1">
                        {{ tt('Matched rules') }} ({{ arbitrationView.matchedRuleCount }}): {{ arbitrationView.matchedRulesSummary }}
                    </div>
                </v-alert>
            </v-card-text>
            <v-card-actions class="px-5 pb-4 pt-3 ga-2">
                <v-spacer />
                <v-btn variant="tonal" @click="showTestDialog = false">{{ tt('Close') }}</v-btn>
                <v-btn color="primary" variant="flat" :loading="testing" @click="$emit('run-test')">{{ tt('Test') }}</v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>

    <v-dialog v-model="showDeleteDialog" max-width="440">
        <v-card class="account-rule-confirm-dialog">
            <v-card-title class="px-5 pt-4 pb-3">{{ tt('Delete Rule') }}</v-card-title>
            <v-divider />
            <v-card-text class="px-5 pt-4 pb-2 text-body-2">
                {{ tt('Are you sure you want to delete rule') }} "{{ deletingRule?.name }}"?
            </v-card-text>
            <v-card-actions class="px-5 pb-4 pt-3 ga-2">
                <v-spacer />
                <v-btn variant="tonal" :disabled="deleting" @click="showDeleteDialog = false">{{ tt('Cancel') }}</v-btn>
                <v-btn color="error" variant="flat" :loading="deleting" @click="$emit('delete')">{{ tt('Delete') }}</v-btn>
            </v-card-actions>
        </v-card>
    </v-dialog>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import CategoryRuleBuilderFields from '@/components/common/CategoryRuleBuilderFields.vue';
import ItemIcon from '@/components/desktop/ItemIcon.vue';
import { useI18n } from '@/locales/helpers.ts';
import type {
    AccountRuleForm,
    AccountRuleItem,
    AccountRuleTestForm,
    AccountRuleTestResult,
} from '@/models/account_rule.ts';

interface AccountRuleAccountOption {
    id: string;
    name: string;
    icon: string;
    color: string;
}

interface RuleBuilderModel {
    priority: number;
    ruleExpression: string;
    regexEnabled: boolean;
    enabled: boolean;
}

const props = defineProps<{
    editingRule: AccountRuleItem | null;
    accountOptions: AccountRuleAccountOption[];
    autoRuleName: string;
    saving: boolean;
    isAccountLocked: boolean;
    testRuleName: string;
    testResult: AccountRuleTestResult | null;
    testing: boolean;
    deletingRule: AccountRuleItem | null;
    deleting: boolean;
}>();

defineEmits<{
    save: [];
    'run-test': [];
    delete: [];
}>();

const showEditDialog = defineModel<boolean>('showEditDialog', { required: true });
const showTestDialog = defineModel<boolean>('showTestDialog', { required: true });
const showDeleteDialog = defineModel<boolean>('showDeleteDialog', { required: true });
const ruleForm = defineModel<AccountRuleForm>('ruleForm', { required: true });
const ruleBuilderModel = defineModel<RuleBuilderModel>('ruleBuilderModel', { required: true });
const testContext = defineModel<AccountRuleTestForm>('testContext', { required: true });

const { tt } = useI18n();

const testRoleOptions = computed(() => [
    { value: 'any', title: tt('All') },
    { value: 'source', title: tt('Source Account') },
    { value: 'destination', title: tt('Destination Account') },
]);

const testTransactionTypeOptions = computed(() => [
    { value: 'all', title: tt('All') },
    { value: 'expense', title: tt('Expense') },
    { value: 'income', title: tt('Income') },
    { value: 'transfer', title: tt('Transfer') },
    { value: 'investment', title: tt('Investment') },
]);

function getAccountDisplayName(accountId: number | null | undefined): string {
    if (!accountId) return '';
    return props.accountOptions.find(option => option.id === String(accountId))?.name || `#${accountId}`;
}

const arbitrationView = computed(() => {
    const arbitration = props.testResult?.arbitration;
    if (!arbitration) return null;
    let alertType: 'success' | 'info' | 'warning' = 'info';
    let headline = tt('No rule matched in arbitration');
    if (arbitration.status === 'matched') {
        alertType = arbitration.isTargetWinner ? 'success' : 'info';
        headline = arbitration.isTargetWinner
            ? tt('Current rule wins arbitration')
            : tt('Overridden by another rule');
    } else if (arbitration.status === 'abstained') {
        alertType = 'warning';
        headline = tt('Rule conflict abstained');
    }
    const winnerLabel = arbitration.selectedRuleId !== null
        ? `#${arbitration.selectedRuleId}${arbitration.selectedAccountId ? ` (${getAccountDisplayName(arbitration.selectedAccountId)})` : ''}`
        : '';
    const matchedRulesSummary = (arbitration.matchedRules || [])
        .map(rule => `#${rule.ruleId} (${getAccountDisplayName(rule.accountId)}, P${rule.priority})`)
        .join(', ');
    return {
        alertType,
        headline,
        winnerLabel,
        conflictReason: arbitration.conflictReason || '',
        matchedRuleCount: arbitration.matchedRuleCount,
        matchedRulesSummary,
    };
});
</script>

<style scoped>
.account-rule-edit-dialog-content {
    max-height: min(64vh, 640px);
    overflow-y: auto;
}

.account-rule-edit-dialog-actions {
    align-items: center;
}
</style>
