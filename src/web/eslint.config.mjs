import pluginVue from 'eslint-plugin-vue';
import vueTsEslintConfig from '@vue/eslint-config-typescript';

const useImportService = 'Use a dedicated import service for import requests.';
const useServerSessionConfirmation = 'Use server session confirmation for imported transactions.';
const ruleEditorExpressionBoundary = {
    regex: '(?:^|/)keywordExpression(?:\\.[jt]s)?$',
    importNames: ['parseExpression', 'serializeForFormat', 'serializeComposite'],
    message: 'Use normalizeRuleExpressionForEditing for rule editor expression normalization.',
};

export default [
    ...pluginVue.configs['flat/essential'],
    ...vueTsEslintConfig(),
    {
        ignores: [
            'dist/**',
            '**/*.{js,jsx,cjs,mjs}'
        ]
    },
    {
        files: [
            '**/*.{vue,ts,tsx,mts,js,jsx,cjs,mjs}'
        ],
        rules: {
            // Keep whole-repo ESLint fast and usable for this legacy Vue app.
            // Type correctness is enforced by `vue-tsc --noEmit`; broad DTO/API
            // `any` usage is still reported as warning debt instead of blocking
            // the repository-wide lint command.
            '@typescript-eslint/no-explicit-any': 'warn',
            '@typescript-eslint/no-unused-vars': ['error', {
                argsIgnorePattern: '^_',
                varsIgnorePattern: '^_',
                caughtErrors: 'all',
                caughtErrorsIgnorePattern: '^_',
                ignoreRestSiblings: true,
            }],
            'vue/valid-v-slot': ['error', {
                allowModifiers: true
            }]
        }
    },
    {
        files: ['src/views/desktop/transactions/import/**/*.{vue,ts,tsx,mts}'],
        languageOptions: {
            globals: {
                window: 'readonly',
                self: 'readonly',
            },
        },
        rules: {
            'no-restricted-globals': ['error', {
                globals: [{ name: 'fetch', message: useImportService }],
                checkGlobalObject: true,
            }],
            'no-restricted-imports': ['error', {
                paths: [{ name: 'axios', message: useImportService }],
                patterns: [{
                    regex: '(?:^|/)importStageTransport(?:\\.[jt]s)?$',
                    importNames: ['fetchImportStage'],
                    message: useImportService,
                }],
            }],
            'no-restricted-syntax': ['error', {
                selector: 'MemberExpression[computed=false][property.name=/^(addTransactions|saveTransactions|parseImportTransaction)$/]',
                message: useServerSessionConfirmation,
            }, {
                selector: 'MemberExpression[computed=true][property.value=/^(addTransactions|saveTransactions|parseImportTransaction)$/]',
                message: useServerSessionConfirmation,
            }, {
                selector: 'ObjectPattern > Property:matches([computed=false][key.name=/^(addTransactions|saveTransactions|parseImportTransaction)$/], [key.value=/^(addTransactions|saveTransactions|parseImportTransaction)$/])',
                message: useServerSessionConfirmation,
            }],
        },
    },
    {
        files: [
            'src/components/common/accountRuleEditing.ts',
            'src/views/desktop/pairingcenter/components/RuleCenterPanel.vue',
        ],
        rules: {
            'no-restricted-imports': ['error', {
                patterns: [ruleEditorExpressionBoundary],
            }],
        },
    },
    {
        files: ['src/views/desktop/categories/list/dialogs/EditDialog.vue'],
        rules: {
            'no-restricted-imports': ['error', {
                patterns: [ruleEditorExpressionBoundary, {
                    regex: '(?:^|/)pairingcenter(?:/|$)',
                    message: 'Use shared category rule modules instead of depending on pairing center views.',
                }],
            }],
        },
    },
    {
        files: ['src/lib/services/categoryRuleEdits.ts'],
        rules: {
            'no-restricted-imports': ['error', {
                patterns: [{
                    regex: '(?:^|/)views(?:/|$)',
                    message: 'Keep the category rule edit service independent of views.',
                }],
            }],
        },
    },
    {
        files: ['src/lib/services/importPreview.ts'],
        rules: {
            'no-restricted-imports': ['error', {
                patterns: [{
                    regex: '(?:^|/)parserAccountDefaults(?:\\.[jt]s)?$',
                    caseSensitive: true,
                    message: 'Keep parser account defaults in the dedicated service.',
                }],
            }],
            'no-restricted-syntax': ['error', {
                selector: 'Literal:matches([value="bills/import/v2/parser-account-defaults"], [value="/api/bills/import/v2/parser-account-defaults"])',
                message: 'Keep parser account defaults routes in the dedicated service.',
            }, {
                selector: 'Literal:matches([value="bills/parse_import"], [value="/api/bills/parse_import"])',
                message: useServerSessionConfirmation,
            }],
        },
    },
    {
        files: ['src/lib/services/parserAccountDefaults.ts'],
        rules: {
            'no-restricted-imports': ['error', {
                patterns: [{
                    regex: '(?:^|/)views(?:/|$)|(?:^|/)(?:importPreview(?:Recurring|Selection)?|desktopImportPreviewPage|importSession|import_preview(?:_state)?)(?:\\.[jt]s)?$',
                    caseSensitive: true,
                    message: 'Keep parser account defaults independent of views and the import preview/session flow.',
                }, {
                    regex: '^(?:@/lib/|\\.\\./)services(?:\\.ts)?$',
                    caseSensitive: true,
                    message: 'Do not import the root services facade from parser account defaults.',
                }],
            }],
        },
    },
];
