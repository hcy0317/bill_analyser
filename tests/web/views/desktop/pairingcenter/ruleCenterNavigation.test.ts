import fs from 'node:fs';
import path from 'node:path';

import {
    buildRuleCenterQuery,
    normalizeRuleCenterSelection,
} from '@/views/desktop/pairingcenter/rule_center_navigation.ts';

describe('rule center navigation mapping', () => {
    test('keeps canonical domain and tab query params', () => {
        expect(normalizeRuleCenterSelection({ domain: 'duplicate', tab: 'overview' })).toEqual({
            domain: 'duplicate',
            tab: 'overview',
            ruleConfigTab: 'rules',
            shouldRewriteQuery: false,
        });

        expect(normalizeRuleCenterSelection({ domain: 'investment', tab: 'rules' })).toEqual({
            domain: 'transfer',
            tab: 'overview',
            ruleConfigTab: 'rules',
            shouldRewriteQuery: false,
        });

        expect(normalizeRuleCenterSelection({ domain: 'llm', tab: 'config' })).toMatchObject({
            domain: 'llm',
            tab: 'config',
            shouldRewriteQuery: false,
        });

        expect(normalizeRuleCenterSelection({ domain: 'llm', tab: 'ocr-config' })).toMatchObject({
            domain: 'llm',
            tab: 'ocr-config',
            shouldRewriteQuery: false,
        });

        expect(normalizeRuleCenterSelection({ domain: 'learning', tab: 'rules' })).toMatchObject({
            domain: 'learning',
            tab: 'rules',
            shouldRewriteQuery: false,
        });

        expect(normalizeRuleCenterSelection({ domain: 'transfer', tab: 'accounts' })).toEqual({
            domain: 'transfer',
            tab: 'rules',
            ruleConfigTab: 'accounts',
            shouldRewriteQuery: false,
        });

        expect(normalizeRuleCenterSelection({})).toEqual({
            domain: 'transfer',
            tab: 'overview',
            ruleConfigTab: 'rules',
            shouldRewriteQuery: false,
        });
    });

    test('builds clean canonical queries', () => {
        expect(buildRuleCenterQuery(
            { foo: 'keep', tab: 'recurring' },
            'llm',
            'config'
        )).toEqual({
            foo: 'keep',
            domain: 'llm',
            tab: 'config',
        });

        expect(buildRuleCenterQuery({}, 'transfer', 'rules', 'accounts')).toMatchObject({
            domain: 'transfer',
            tab: 'accounts',
        });
    });
});

describe('rule center UX source guards', () => {
    const readSource = (relativePath: string) => fs.readFileSync(
        path.resolve(process.cwd(), relativePath),
        'utf-8'
    );

    test('primary navigation buttons render label-only options', () => {
        const source = readSource('src/components/desktop/BtnVerticalGroup.vue');

        expect(source).toContain('button.name ?? button.label');
        expect(source).toContain('label?: string');
    });

    test('category recognition table keeps selection/filter/pagination controls stable', () => {
        const source = readSource('src/views/desktop/pairingcenter/components/RuleCenterPanel.vue');
        const filterSource = readSource('src/views/desktop/pairingcenter/components/ruleCenterFilters.ts');
        const categoryModelSource = readSource('src/views/desktop/pairingcenter/components/categoryRulesModel.ts');

        expect(source).toContain('v-if="showTabSwitcher"');
        expect(source).toContain("tt('Rows per page')");
        expect(source).toContain("tt('Rule range'");
        expect(source).toContain('const ruleTableColumnCount = 7');
        expect(source).toContain('rule-center-category-filter-menu');
        expect(source).toContain('max-height: min(500px, calc(100vh - 160px))');
        expect(filterSource).toContain('export const primaryCategoryFilterTypeOrder');
        const filterOrder = filterSource.slice(
            filterSource.indexOf('export const primaryCategoryFilterTypeOrder'),
            filterSource.indexOf('];', filterSource.indexOf('export const primaryCategoryFilterTypeOrder'))
        );
        expect(filterOrder.indexOf('CategoryType.Income')).toBeLessThan(filterOrder.indexOf('CategoryType.Expense'));
        expect(filterOrder.indexOf('CategoryType.Expense')).toBeLessThan(filterOrder.indexOf('CategoryType.Transfer'));
        expect(filterOrder.indexOf('CategoryType.Transfer')).toBeLessThan(filterOrder.indexOf('CategoryType.Investment'));
        expect(categoryModelSource).toContain('const fallbackPrimaryCategory = findPrimaryCategoryByName(');
        expect(source).toContain("const localizedCategoryLocales = Array.from(new Set([getCurrentLanguageTag(), 'zh-Hans', 'en']))");
        expect(source).not.toContain('v-if="option.icon && option.color"');
        expect(source).not.toContain('v-if="group.icon && group.color"');
        expect(source).not.toContain('v-if="item.category_icon && item.category_color"');
        expect(source).not.toContain('<v-icon v-else :icon="mdiCloseCircle" color="grey" />');
        expect(source).not.toContain('<v-icon v-else size="22" :icon="mdiCloseCircle" color="grey" />');
        expect(source).not.toContain('<v-icon v-else size="24" :icon="mdiCloseCircle" color="grey" />');
        expect(source).not.toContain("tt('Batch Manage')");
        expect(source).not.toContain('v-if="bulkMode"');
        expect(source).not.toContain('v-model="rulePrimaryCategoryFilterKey"');
        expect(source).not.toContain('v-model="ruleRegexFilter"');
        expect(source).not.toContain('v-model="ruleEnabledFilter"');
    });

    test('category and account recognition tabs own separate rule-builder surfaces', () => {
        const source = readSource('src/views/desktop/pairingcenter/components/RuleCenterPanel.vue');
        const accountSource = readSource('src/views/desktop/pairingcenter/components/AccountRulePanel.vue');
        const accountDialogsSource = readSource('src/views/desktop/pairingcenter/components/AccountRuleDialogs.vue');
        const listSource = readSource('src/views/desktop/pairingcenter/ListPage.vue');

        expect(source).toContain("type RuleCenterPanelTab = 'rules' | 'learning';");
        expect(source).not.toContain("hasTab('recurring')");
        expect(source).not.toContain("path: '/recurring/discover'");
        expect(source).toContain('CategoryRuleBuilderFields');
        expect(source).toContain('rule-center-rules-table');
        expect(source).toContain("tt('No category rules')");
        expect(accountSource).toContain('account-recognition-rule-panel');
        expect(accountSource).toContain('<account-rule-dialogs');
        expect(accountDialogsSource).toContain('CategoryRuleBuilderFields');
        expect(accountSource).toContain('section-key="accountRecognitionRules"');
        expect(accountSource).toContain('services.getAccountRules');
        expect(accountSource).toContain('services.createAccountRule');
        expect(accountSource).toContain('services.reorderAccountRules');
        expect(accountSource).toContain('services.testAccountRule');
        expect(accountSource).toContain('buildAccountRuleGroups');
        expect(accountSource).toContain('account-rule-category-row');
        expect(accountSource).toContain('account-rule-expression-item');
        expect(accountSource).not.toContain('ACCOUNT_RULE_ROLE_SCOPE_OPTIONS');
        expect(accountSource).not.toContain('ACCOUNT_RULE_TRANSACTION_SCOPE_OPTIONS');
        expect(accountSource).not.toContain('ACCOUNT_RULE_FIELD_SCOPE_OPTIONS');
        expect(accountSource).not.toContain('accountRoleScope');
        expect(accountSource).not.toContain('transactionTypeScope');
        expect(accountSource).not.toContain('fieldScope');
        expect(listSource).toContain("value: 'account-recognition'");
        expect(listSource).toContain("ruleConfigTab: 'accounts'");
        expect(listSource).toContain('<AccountRulePanel');
    });

    test('category and account recognition merge target rows without noisy account metadata', () => {
        const source = readSource('src/views/desktop/pairingcenter/components/RuleCenterPanel.vue');
        const accountSource = readSource('src/views/desktop/pairingcenter/components/AccountRulePanel.vue');
        const modelSource = readSource('src/models/account_rule.ts');

        expect(source).toContain('groupedCategoryRuleTargets');
        expect(source).toContain('rule-center-target-expression-line');
        expect(source).toContain('setCategoryRuleTargetSelected');
        expect(source).toContain('targetGroup.rules');
        expect(source).toContain('Math.ceil(orderedCategoryRuleTargets.value.length / ruleItemsPerPage.value)');
        expect(source).toContain('paginatedCategoryRuleTargets.value.flatMap(targetGroup => targetGroup.rules.map(item => item.id))');
        expect(source).toContain('for (const ruleId of visibleRuleIds.value)');
        expect(source).not.toContain('v-for="item in group.items"');

        expect(accountSource).toContain('categoryGroup.categoryIcon');
        expect(accountSource).toContain('account-rule-category-group-row');
        expect(accountSource).toContain('account-rule-target-expression-line');
        expect(accountSource).not.toContain("{{ tt('Rules') }} {{ categoryGroup.ruleCount }}");
        expect(accountSource).not.toContain("{{ tt('Matched') }} {{ categoryGroup.matchCount }}");
        expect(accountSource).not.toContain('account-rule-expression-title-row');
        expect(accountSource).not.toContain('rule.name || accountGroup.accountName');
        expect(accountSource).not.toContain("{{ tt('Priority') }} {{ rule.priority }}");
        expect(accountSource).not.toContain("rule.regexEnabled ? tt('Use Regex') : tt('Plain Text')");
        expect(accountSource).not.toContain("{{ tt('Matched') }} {{ rule.matchCount || rule.appliedCount }}");

        expect(modelSource).toContain('readonly categoryIcon: string;');
        expect(modelSource).toContain('categoryIcon: String(category?.defaultAccountIconId ?? \'\')');
    });

    test('investment recognition settings page is removed from rule configuration', () => {
        const source = readSource('src/views/desktop/pairingcenter/ListPage.vue');

        expect(source).not.toContain('InvestmentRecognitionSettingsCard');
        expect(source).not.toContain('investment-recognition-settings-card');
        expect(source).not.toContain("'investment-recognition'");
        expect(source).not.toContain("tt('Investment Recognition Settings')");
    });

    test('rule center has no alternate redirect routes', () => {
        const source = readSource('src/router/desktop.ts');

        expect(source).not.toContain("path: '/rules/center'");
        expect(source).not.toContain("path: '/learning/center'");
        expect(source).not.toContain("route.query['pairType']");
        expect(source).not.toContain("route.query['view']");
    });

    test('transaction category header names investment groups explicitly', () => {
        const source = readSource('src/views/base/transactions/TransactionListPageBase.ts');

        expect(source).toContain('case TransactionType.Investment:');
        expect(source).toContain("return tt('Investment');");
    });

    test('rule expression display splits pairing groups on startsExpression only', () => {
        const source = readSource('src/views/desktop/pairingcenter/components/ruleExpressionDisplay.ts');
        const display = readSource('src/views/desktop/pairingcenter/components/RuleExpressionDisplay.vue');

        expect(source).toContain('clause.startsExpression');
        expect(display).toContain('getHiddenExpressionTermCount');
        expect(source).not.toContain('parenthesisDepth');
        expect(source).not.toContain("clause.joiner === 'OR' && parenthesisDepth === 0");
    });

    test('rule center uses single unified header and grouped nav rail without double-row subbar', () => {
        const source = readSource('src/views/desktop/pairingcenter/ListPage.vue');
        const titleIndex = source.indexOf('{{ currentPageTitle }}');
        const chipIndex = source.indexOf('rule-center-pair-count-chip');
        const spacerIndex = source.indexOf('<v-spacer />', titleIndex);
        const learningActionsIndex = source.indexOf(':id="learningHeaderActionsTargetId"');
        const refreshIndex = source.indexOf('v-if="showHeaderRefresh"');

        expect(titleIndex).toBeGreaterThanOrEqual(0);
        expect(chipIndex).toBeGreaterThan(titleIndex);
        expect(spacerIndex).toBeGreaterThan(chipIndex);
        expect(learningActionsIndex).toBeGreaterThan(spacerIndex);
        expect(refreshIndex).toBeGreaterThan(spacerIndex);
        expect(source).toContain('rule-center-nav-rail');
        expect(source).toContain('groupedNavSections');
        expect(source).not.toContain('rule-center-subbar');
    });

    test('pairing overview shows duplicate pairs instead of investment pairs', () => {
        const source = readSource('src/views/desktop/pairingcenter/ListPage.vue');
        const tableSource = readSource('src/views/desktop/pairingcenter/components/PairsOverviewTable.vue');

        expect(source).toContain("value: 'duplicate-overview'");
        expect(source).toContain("label: tt('Duplicate Pairing')");
        expect(source).toContain("activeDomain === 'transfer' ? 'No Transfer Pairs' : 'No Duplicate Pairs'");
        expect(source).toContain("pair.pairType === 'duplicate' || pair.pairType === 'reconciliation_duplicate'");
        expect(source).not.toContain("label: tt('Investment Pairing')");
        expect(source).not.toContain("'investment-overview'");
        expect(tableSource).toContain("case 'duplicate':");
        expect(tableSource).toContain("case 'reconciliation_duplicate': return 'warning';");
        expect(tableSource).toContain('variant="tonal"');
    });

    test('rule center enforces native Vuetify styling without alien pastel badges or peach toolbar buttons', () => {
        const listVue = readSource('src/views/desktop/pairingcenter/ListPage.vue');
        const listScss = readSource('src/views/desktop/pairingcenter/ListPage.scss');
        const pairsVue = readSource('src/views/desktop/pairingcenter/components/PairsOverviewTable.vue');
        const rulePanel = readSource('src/views/desktop/pairingcenter/components/RuleCenterPanel.vue');
        const accountPanel = readSource('src/views/desktop/pairingcenter/components/AccountRulePanel.vue');
        const learningTpl = readSource('src/views/desktop/pairingcenter/components/learning-center/LearningCenterPanel.template.html');
        const learningScss = readSource('src/views/desktop/pairingcenter/components/learning-center/LearningCenterPanel.scss');
        const ocrTpl = readSource('src/views/desktop/pairingcenter/components/ocr-config/OcrConfigPanel.template.html');
        const ocrScss = readSource('src/views/desktop/pairingcenter/components/ocr-config/OcrConfigPanel.scss');

        for (const content of [listVue, pairsVue, learningTpl, ocrTpl]) {
            expect(content).not.toContain('ba-icon-badge');
            expect(content).not.toContain('ba-surface-card');
        }

        expect(listVue).toContain('width="260"');
        expect(listScss).toContain('.rule-center-nav-item--active::before');
        expect(listScss).toContain('width: 2px;');
        expect(listScss).not.toContain('border-radius: 10px;');
        expect(listScss).not.toContain('border-radius: 12px;');

        expect(rulePanel).not.toContain('#fdfcf9');
        expect(accountPanel).not.toContain('#fdfcf9');
        expect(learningScss).not.toContain('#fdfcf9');
        expect(learningScss).not.toContain('border-inline-start: 3px');
        expect(ocrScss).not.toContain('border-inline-start: 3px');
        expect(ocrScss).not.toContain('border-radius: 12px');
        expect(learningTpl).toContain('<v-card variant="outlined" class="llm-config-saved-card h-100"');
        expect(ocrTpl).toContain('variant="outlined"');
    });
});
