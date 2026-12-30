import { describe, expect, test } from '@jest/globals';
import fs from 'node:fs';
import path from 'node:path';

import {
    addTermToClause,
    createRuleClause,
    getRuleExpressionDisplayOperatorColor,
    insertClauseAfter,
    normalizeRuleExpressionForEditing,
    parseExpression,
    parseExpressionForEditing,
    convertLegacyRegexExpression,
    hasLegacyRegexClauses,
    RULE_EXPRESSION_LEGACY_REGEX_KEY,
    removeTermFromClause,
    serializeComposite,
    serializeForFormat,
    toExpressionDisplayClause,
    validateParentheses,
    RULE_EXPRESSION_UNBALANCED_KEY,
    RULE_EXPRESSION_UNPARSEABLE_KEY
} from '@/components/common/keywordExpression.ts';

function createIdFactory(): () => string {
    let id = 0;
    return () => {
        id += 1;
        return `clause-${id}`;
    };
}

describe('normalizeRuleExpressionForEditing', () => {
    test.each([
        ['  or={alpha\\+beta}/and={gamma}+not={refund}|regex={^coffee}  ', '  or={alpha\\+beta}/and={gamma}+not={refund}|regex={^coffee}  '],
        ['OR={\\(OR=\\{alpha\\,beta\\}+OR=\\{gamma\\}\\)}', '(OR={alpha,beta}+OR={gamma})'],
        ['OR={A\\|B}|OR={C}', 'OR={A\\|B}|OR={C}'],
    ])('canonicalizes valid composite expressions: %j', (expression, canonical) => {
        expect(normalizeRuleExpressionForEditing(expression)).toBe(canonical);
        expect(normalizeRuleExpressionForEditing(expression, parseExpression(expression, {
            idFactory: createIdFactory()
        }))).toBe(canonical);
    });

    test.each([
        '  \talpha+OR={beta}\n  ',
        '',
        ' \t\n ',
        '  OR={}  ',
        ' (OR={alpha} ',
    ])('preserves raw, empty or invalid expressions exactly: %j', (expression) => {
        expect(normalizeRuleExpressionForEditing(expression)).toBe(expression);
        expect(normalizeRuleExpressionForEditing(expression, parseExpression(expression))).toBe(expression);
    });

    test('preserves the original when a pre-parsed composite reports an error or fails serialization', () => {
        const expression = ' or={alpha} ';
        const parsed = parseExpression(expression);
        expect(normalizeRuleExpressionForEditing(expression, {
            ...parsed, errorKey: RULE_EXPRESSION_UNPARSEABLE_KEY
        })).toBe(expression);
        expect(normalizeRuleExpressionForEditing(expression, {
            sourceFormat: 'composite',
            clauses: [createRuleClause({ terms: ['alpha'], openParens: 1 })]
        })).toBe(expression);
    });
});

describe('keywordExpression helpers', () => {
    test.each([
        'alpha+OR={beta}',
        '/OR={beta}',
        '(OR={alpha}+(gamma+OR={beta}))',
        'UNKNOWN={beta}',
        '  \talpha+OR={beta}\n  ',
    ])('preserves unsupported clause prefixes as exact raw text: %j', (expression) => {
        expect(parseExpression(expression, {
            format: 'composite',
            idFactory: createIdFactory()
        })).toStrictEqual({
            clauses: [],
            sourceFormat: 'raw',
            rawExpression: expression,
            errorKey: RULE_EXPRESSION_UNPARSEABLE_KEY
        });
    });

    test('accepts lowercase structured operators without losing escaped terms', () => {
        const parsed = parseExpression('or={alpha\\+beta}/and={gamma}+not={refund}|regex={^coffee}', {
            format: 'composite',
            idFactory: createIdFactory()
        });

        expect(parsed).toStrictEqual({
            sourceFormat: 'composite',
            clauses: [
                createRuleClause({ id: 'clause-1', operator: 'OR', terms: ['alpha+beta'] }),
                createRuleClause({ id: 'clause-2', joiner: 'OR', operator: 'AND', terms: ['gamma'] }),
                createRuleClause({ id: 'clause-3', operator: 'NOT', terms: ['refund'] }),
                createRuleClause({ id: 'clause-4', joiner: 'OR', operator: 'REGEX', terms: ['^coffee'], startsExpression: true })
            ]
        });
        expect(serializeComposite(parsed.clauses)).toStrictEqual({
            expression: 'OR={alpha\\+beta}/AND={gamma}+NOT={refund}|REGEX={^coffee}'
        });
    });

    test('parses parenthesized composite expressions and roundtrips escaped terms', () => {
        const expression = '(OR={早餐\\,咖啡,星巴克}+AND={门店\\+优惠})+NOT={退款\\(退货\\)}';
        const parsed = parseExpression(expression, {
            format: 'composite',
            idFactory: createIdFactory()
        });

        expect(parsed.sourceFormat).toBe('composite');
        expect(parsed.clauses).toMatchObject([
            { operator: 'OR', terms: ['早餐,咖啡', '星巴克'], openParens: 1, closeParens: 0 },
            { operator: 'AND', terms: ['门店+优惠'], openParens: 0, closeParens: 1 },
            { operator: 'NOT', terms: ['退款(退货)'], openParens: 0, closeParens: 0 }
        ]);
        expect(serializeComposite(parsed.clauses)).toStrictEqual({ expression });
    });

    test('keeps legacy REGEX clauses readable but disallows editor serialization', () => {
        const expression = 'REGEX={^coffee.*,tea\\,milk}+NOT={refund}';
        const parsed = parseExpression(expression, {
            format: 'composite',
            idFactory: createIdFactory()
        });

        expect(parsed.sourceFormat).toBe('composite');
        expect(parsed.clauses.map(clause => clause.operator)).toStrictEqual(['REGEX', 'NOT']);
        expect(parsed.clauses[0]?.terms).toStrictEqual(['^coffee.*', 'tea,milk']);
        expect(serializeForFormat(parsed.clauses, 'composite')).toStrictEqual({
            expression: '', errorKey: RULE_EXPRESSION_LEGACY_REGEX_KEY
        });
        expect(hasLegacyRegexClauses(expression)).toBe(true);
        expect(normalizeRuleExpressionForEditing(expression)).toBe(expression);
        expect(parseExpressionForEditing(expression)).toEqual({
            clauses: [], sourceFormat: 'raw', rawExpression: expression, errorKey: RULE_EXPRESSION_LEGACY_REGEX_KEY
        });
        expect(hasLegacyRegexClauses('OR={REGEX\\=pattern}')).toBe(false);
    });

    test('only converts losslessly parsed expressions whose terms already have regex semantics', () => {
        expect(convertLegacyRegexExpression('REGEX={^coffee}', false)).toBe('OR={^coffee}');
        expect(convertLegacyRegexExpression('(REGEX={^coffee}+REGEX={tea})', false)).toBe('(OR={^coffee}+OR={tea})');
        expect(convertLegacyRegexExpression('REGEX={^coffee}+NOT={refund}', true)).toBe('OR={^coffee}+NOT={refund}');
        expect(convertLegacyRegexExpression('REGEX={^coffee}+NOT={refund}', false)).toBeNull();
        expect(convertLegacyRegexExpression('REGEX={coffee,coffee}', false)).toBeNull();
        expect(convertLegacyRegexExpression('OR={coffee}', true)).toBeNull();
    });

    test('parses and serializes expression-level OR groups for multiple expressions', () => {
        const expression = 'OR={早餐}|AND={咖啡}';
        const parsed = parseExpression(expression, {
            format: 'composite',
            idFactory: createIdFactory()
        });

        expect(parsed.sourceFormat).toBe('composite');
        expect(parsed.clauses).toMatchObject([
            { joiner: 'AND', operator: 'OR', terms: ['早餐'], startsExpression: false },
            { joiner: 'OR', operator: 'AND', terms: ['咖啡'], startsExpression: true }
        ]);
        expect(serializeForFormat(parsed.clauses, 'composite')).toStrictEqual({
            expression
        });
    });

    test('keeps slash as an in-expression OR connector separate from pipe expression boundaries', () => {
        const expression = '(OR={早餐}/OR={早饭})|AND={咖啡}';
        const parsed = parseExpression(expression, {
            format: 'composite',
            idFactory: createIdFactory()
        });

        expect(parsed.sourceFormat).toBe('composite');
        expect(parsed.clauses).toMatchObject([
            { joiner: 'AND', operator: 'OR', terms: ['早餐'], openParens: 1, startsExpression: false },
            { joiner: 'OR', operator: 'OR', terms: ['早饭'], closeParens: 1, startsExpression: false },
            { joiner: 'OR', operator: 'AND', terms: ['咖啡'], startsExpression: true }
        ]);
        expect(serializeForFormat(parsed.clauses, 'composite')).toStrictEqual({
            expression
        });
    });

    test('roundtrips multi-level parentheses for the shared-bike expression', () => {
        const expression = '(OR={共享单车,摩拜,ofo,哈啰,青桔,小蓝}/(OR={549}+NOT={大丰收的}))+OR={1123}';
        const parsed = parseExpression(expression, {
            format: 'composite',
            idFactory: createIdFactory()
        });

        expect(parsed.sourceFormat).toBe('composite');
        expect(parsed.clauses).toMatchObject([
            {
                joiner: 'AND',
                operator: 'OR',
                terms: ['共享单车', '摩拜', 'ofo', '哈啰', '青桔', '小蓝'],
                openParens: 1,
                closeParens: 0,
                startsExpression: false
            },
            {
                joiner: 'OR',
                operator: 'OR',
                terms: ['549'],
                openParens: 1,
                closeParens: 0,
                startsExpression: false
            },
            {
                joiner: 'AND',
                operator: 'NOT',
                terms: ['大丰收的'],
                openParens: 0,
                closeParens: 2,
                startsExpression: false
            },
            {
                joiner: 'AND',
                operator: 'OR',
                terms: ['1123'],
                openParens: 0,
                closeParens: 0,
                startsExpression: false
            }
        ]);
        expect(serializeForFormat(parsed.clauses, 'composite')).toStrictEqual({
            expression
        });
    });

    test.each([
        ['OR={coffee}×(NOT={refund}+OR={milk})', 'OR={coffee}×(NOT={refund}+OR={milk})', 1],
        ['OR={coffee} NOT ((NOT={refund}+OR={milk}))', 'OR={coffee}×((NOT={refund}+OR={milk}))', 2]
    ] as const)('retains the first NOT operator inside a negated group: %s', (expression, serialized, parens) => {
        const parsed = parseExpression(expression, {
            format: 'composite',
            idFactory: createIdFactory()
        });

        expect(parsed).toStrictEqual({
            sourceFormat: 'composite',
            clauses: [
                createRuleClause({ id: 'clause-1', operator: 'OR', terms: ['coffee'] }),
                createRuleClause({ id: 'clause-2', negated: true, operator: 'NOT', terms: ['refund'], openParens: parens }),
                createRuleClause({ id: 'clause-3', operator: 'OR', terms: ['milk'], closeParens: parens })
            ]
        });
        expect(serializeForFormat(parsed.clauses, 'composite')).toStrictEqual({ expression: serialized });
    });

    test('accepts visible connector aliases and preserves slash for block-level OR', () => {
        const expression = 'OR={早餐}/OR={咖啡}×NOT={退款} NOT OR={测试}';
        const parsed = parseExpression(expression, {
            format: 'composite',
            idFactory: createIdFactory()
        });

        expect(parsed.sourceFormat).toBe('composite');
        expect(parsed.clauses).toMatchObject([
            { joiner: 'AND', negated: false, operator: 'OR', terms: ['早餐'] },
            { joiner: 'OR', negated: false, operator: 'OR', terms: ['咖啡'] },
            { joiner: 'AND', negated: true, operator: 'OR', terms: ['退款'] },
            { joiner: 'AND', negated: true, operator: 'OR', terms: ['测试'] }
        ]);
        expect(serializeForFormat(parsed.clauses, 'composite')).toStrictEqual({
            expression: 'OR={早餐}/OR={咖啡}×OR={退款}×OR={测试}'
        });
    });

    test('treats bare visible multiplication connector as block-level NOT without changing inner operator', () => {
        const expression = 'OR={早餐}×OR={咖啡}';
        const parsed = parseExpression(expression, {
            format: 'composite',
            idFactory: createIdFactory()
        });

        expect(parsed.sourceFormat).toBe('composite');
        expect(parsed.clauses).toMatchObject([
            { joiner: 'AND', negated: false, operator: 'OR', terms: ['早餐'] },
            { joiner: 'AND', negated: true, operator: 'OR', terms: ['咖啡'] }
        ]);
        expect(serializeForFormat(parsed.clauses, 'composite')).toStrictEqual({
            expression
        });
    });

    test('exposes negated connector state for rule center display chips', () => {
        const parsed = parseExpression('OR={早餐}×OR={退款}', {
            format: 'composite',
            idFactory: createIdFactory()
        });

        const displayClauses = parsed.clauses.map((clause, index) => toExpressionDisplayClause(clause, {
            isFirstClause: index === 0,
            emptyLabel: 'Empty'
        }));

        expect(displayClauses).toMatchObject([
            { label: 'OR', connector: '', operator: 'OR', operatorLabel: 'OR', negated: false, terms: ['早餐'] },
            { label: 'OR', connector: '×', operator: 'OR', operatorLabel: 'OR', negated: true, terms: ['退款'] }
        ]);
        expect(displayClauses.map(clause => clause.label)).not.toContain('× OR');
        expect(getRuleExpressionDisplayOperatorColor(displayClauses[1]!)).toBe('warning');
        expect(getRuleExpressionDisplayOperatorColor(
            toExpressionDisplayClause(createRuleClause({ operator: 'NOT', terms: ['撤销'] }), {
                isFirstClause: true
            })
        )).toBe('warning');
        expect(getRuleExpressionDisplayOperatorColor(
            toExpressionDisplayClause(createRuleClause({ operator: 'REGEX', terms: ['^refund'] }), {
                isFirstClause: true
            })
        )).toBe('info');
    });

    test('keeps display connector symbols and parentheses separate from operators', () => {
        const parsed = parseExpression('(OR={共享单车}/(OR={549}+NOT={大丰收的}))+OR={1123}', {
            format: 'composite',
            idFactory: createIdFactory()
        });

        const displayClauses = parsed.clauses.map((clause, index) => toExpressionDisplayClause(clause, {
            isFirstClause: index === 0,
            emptyLabel: 'Empty'
        }));

        expect(displayClauses).toMatchObject([
            { label: 'OR', connector: '', openParenLabel: '(', closeParenLabel: '' },
            { label: 'OR', connector: '/', openParenLabel: '(', closeParenLabel: '' },
            { label: 'NOT', connector: '+', openParenLabel: '', closeParenLabel: '))' },
            { label: 'OR', connector: '+', openParenLabel: '', closeParenLabel: '' }
        ]);
        expect(displayClauses.map(clause => clause.label)).not.toContain('+ OR');
        expect(displayClauses.map(clause => clause.label)).not.toContain('+ NOT');
        expect(displayClauses.map(clause => clause.label)).not.toContain('/ OR');
    });

    test('keeps block connector and inner operator independent when serializing', () => {
        const firstClause = createRuleClause({ id: 'first', operator: 'AND', terms: ['早餐', '咖啡'] });
        const excludedClause = createRuleClause({
            id: 'excluded',
            joiner: 'AND',
            negated: true,
            operator: 'AND',
            terms: ['退款', '撤销']
        });
        const alternativeClause = createRuleClause({
            id: 'alternative',
            joiner: 'OR',
            operator: 'AND',
            terms: ['午餐', '套餐']
        });

        expect(serializeComposite([firstClause, excludedClause, alternativeClause])).toStrictEqual({
            expression: 'AND={早餐,咖啡}×AND={退款,撤销}/AND={午餐,套餐}'
        });

        const reparsed = parseExpression('AND={早餐,咖啡}×AND={退款,撤销}/AND={午餐,套餐}', {
            format: 'composite',
            idFactory: createIdFactory()
        });
        expect(reparsed.clauses).toMatchObject([
            { joiner: 'AND', negated: false, operator: 'AND', terms: ['早餐', '咖啡'] },
            { joiner: 'AND', negated: true, operator: 'AND', terms: ['退款', '撤销'] },
            { joiner: 'OR', negated: false, operator: 'AND', terms: ['午餐', '套餐'] }
        ]);

        expect(serializeComposite([
            createRuleClause({ id: 'base', operator: 'OR', terms: ['早餐'] }),
            createRuleClause({
                id: 'negated-not',
                joiner: 'AND',
                negated: true,
                operator: 'NOT',
                terms: ['退款']
            })
        ])).toStrictEqual({
            expression: 'OR={早餐}×NOT={退款}'
        });
    });

    test('keeps escaped pipe terms inside one expression while splitting top-level expressions', () => {
        const expression = 'OR={A\\|B}|OR={C}';
        const parsed = parseExpression(expression, {
            format: 'composite',
            idFactory: createIdFactory()
        });

        expect(parsed.sourceFormat).toBe('composite');
        expect(parsed.clauses).toMatchObject([
            { joiner: 'AND', operator: 'OR', terms: ['A|B'] },
            { joiner: 'OR', operator: 'OR', terms: ['C'] }
        ]);
        expect(serializeComposite(parsed.clauses)).toStrictEqual({ expression });
    });

    test('roundtrips escaped slash and multiplication literals without double escaping', () => {
        const expression = 'OR={拿铁\\/燕麦\\×热}';
        const parsed = parseExpression(expression, {
            format: 'composite',
            idFactory: createIdFactory()
        });

        expect(parsed.sourceFormat).toBe('composite');
        expect(parsed.clauses).toMatchObject([
            { joiner: 'AND', operator: 'OR', terms: ['拿铁/燕麦×热'] }
        ]);
        expect(serializeComposite(parsed.clauses)).toStrictEqual({ expression });
    });

    test('repairs escaped nested composite expressions instead of preserving malformed text terms', () => {
        const expression = 'OR={\\(OR=\\{共享单车\\,摩拜\\}+OR=\\{549\\}\\)}';
        const parsed = parseExpression(expression, {
            format: 'composite',
            idFactory: createIdFactory()
        });

        expect(parsed.sourceFormat).toBe('composite');
        expect(parsed.clauses).toMatchObject([
            { joiner: 'AND', operator: 'OR', terms: ['共享单车', '摩拜'], openParens: 1, closeParens: 0 },
            { joiner: 'AND', operator: 'OR', terms: ['549'], openParens: 0, closeParens: 1 }
        ]);
        expect(serializeComposite(parsed.clauses)).toStrictEqual({
            expression: '(OR={共享单车,摩拜}+OR={549})'
        });
    });

    test('does not repair nested composite literals under NOT wrappers', () => {
        const expression = 'NOT={\\(OR=\\{退款\\}\\)}';
        const parsed = parseExpression(expression, {
            format: 'composite',
            idFactory: createIdFactory()
        });

        expect(parsed.sourceFormat).toBe('composite');
        expect(parsed.clauses).toMatchObject([
            { joiner: 'AND', operator: 'NOT', terms: ['(OR={退款})'], openParens: 0, closeParens: 0 }
        ]);
        expect(serializeComposite(parsed.clauses)).toStrictEqual({
            expression
        });
        expect(serializeComposite(parsed.clauses)).not.toStrictEqual({
            expression: 'OR={退款}'
        });
    });

    test('does not repair nested composite literals under AND wrappers', () => {
        const expression = 'AND={\\(OR=\\{门店\\}\\)}';
        const parsed = parseExpression(expression, {
            format: 'composite',
            idFactory: createIdFactory()
        });

        expect(parsed.sourceFormat).toBe('composite');
        expect(parsed.clauses).toMatchObject([
            { joiner: 'AND', operator: 'AND', terms: ['(OR={门店})'], openParens: 0, closeParens: 0 }
        ]);
        expect(serializeComposite(parsed.clauses)).toStrictEqual({
            expression
        });
    });

    test('supports Enter-style chip creation and removable chips as clause updates', () => {
        const initialClause = createRuleClause({ id: 'clause-1', operator: 'OR', terms: ['早餐'] });
        const withEnteredChip = addTermToClause(initialClause, ' 咖啡 ');
        const afterRemovingFirstChip = removeTermFromClause(withEnteredChip, 0);

        expect(withEnteredChip.terms).toStrictEqual(['早餐', '咖啡']);
        expect(afterRemovingFirstChip.terms).toStrictEqual(['咖啡']);
        expect(serializeComposite([afterRemovingFirstChip])).toStrictEqual({
            expression: 'OR={咖啡}'
        });
    });

    test('normalizes duplicate terms so a single Enter does not serialize duplicated chips', () => {
        const clause = createRuleClause({ id: 'clause-1', operator: 'OR', terms: ['咖啡', '咖啡', ' 早餐 '] });

        expect(clause.terms).toStrictEqual(['咖啡', '早餐']);
        expect(serializeComposite([clause])).toStrictEqual({
            expression: 'OR={咖啡,早餐}'
        });
    });

    test('preserves expression OR boundary when an expression starts with an empty clause', () => {
        const clauses = [
            createRuleClause({ id: 'first', operator: 'OR', terms: ['早餐'] }),
            createRuleClause({ id: 'empty-expression-head', joiner: 'OR', operator: 'OR', terms: [] }),
            createRuleClause({ id: 'second-expression-term', joiner: 'AND', operator: 'NOT', terms: ['退款'] }),
        ];

        expect(serializeComposite(clauses)).toStrictEqual({
            expression: 'OR={早餐}|NOT={退款}'
        });
    });

    test('inserts a new default OR clause after the selected row', () => {
        const firstClause = createRuleClause({ id: 'first', operator: 'AND', terms: ['门店'] });
        const secondClause = createRuleClause({ id: 'second', operator: 'NOT', terms: ['退款'] });
        const insertedClause = createRuleClause({ id: 'inserted', operator: 'OR', terms: ['咖啡'] });

        const clauses = insertClauseAfter([firstClause, secondClause], 'first', insertedClause);

        expect(clauses.map(clause => clause.id)).toStrictEqual(['first', 'inserted', 'second']);
        expect(serializeComposite(clauses)).toStrictEqual({
            expression: 'AND={门店}+OR={咖啡}+NOT={退款}'
        });
    });

    test('reports unbalanced parentheses and blocks composite serialization', () => {
        const invalidClauses = [
            createRuleClause({ id: 'first', operator: 'OR', terms: ['早餐'], closeParens: 1 })
        ];

        expect(validateParentheses(invalidClauses)).toStrictEqual({
            valid: false,
            errorKey: RULE_EXPRESSION_UNBALANCED_KEY
        });
        expect(serializeComposite(invalidClauses)).toStrictEqual({
            expression: '',
            errorKey: RULE_EXPRESSION_UNBALANCED_KEY
        });
    });
});

describe('keyword expression component copy', () => {
    test('builder components no longer render stale helper/example copy or priority control', () => {
        const componentFiles = [
            path.resolve(process.cwd(), 'src/components/common/KeywordInput.vue'),
            path.resolve(process.cwd(), 'src/components/common/CategoryRuleBuilderFields.vue'),
        ];
        const combinedSource = componentFiles
            .map(componentPath => fs.readFileSync(componentPath, 'utf-8'))
            .join('\n');

        expect(combinedSource).not.toContain(
            'Add one or more expressions. Each expression contains rule blocks joined by AND; expressions are joined by OR.'
        );
        expect(combinedSource).not.toContain('Example: OR={早餐,咖啡}+NOT={退款}|OR={午餐}');
        expect(combinedSource).not.toContain('Rule Priority');
        expect(combinedSource).not.toContain('× NOT');
        expect(combinedSource).toContain("tt('Add Matching Expression')");
        expect(combinedSource).toContain("tt('Matching Expression Terms')");
        expect(combinedSource).toContain('incrementOpenParen');
        expect(combinedSource).toContain('decrementOpenParen');
        expect(combinedSource).toContain('incrementCloseParen');
        expect(combinedSource).toContain('decrementCloseParen');
        expect(combinedSource).toContain('category-rule-builder__header');
        expect(combinedSource).toContain('v-if="clauseIndex > 0"');
    });
});
