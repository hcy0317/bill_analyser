import { describe, expect, test } from '@jest/globals';

import { CategoryType } from '@/core/category.ts';
import {
    matchesRuleExpressionFilterText,
    parseRuleExpressionFilterQuery,
    primaryCategoryFilterTypeOrder,
} from '@/views/desktop/pairingcenter/components/ruleCenterFilters.ts';

describe('rule center filter expression contract', () => {
    test('parses include alternatives and exclusion aliases with full-width punctuation', () => {
        const parsed = parseRuleExpressionFilterQuery('咖啡|茶 NOT=（退款|撤销） ！(测试)');

        expect(matchesRuleExpressionFilterText('星巴克咖啡', parsed, false)).toBe(true);
        expect(matchesRuleExpressionFilterText('热茶 免单', parsed, false)).toBe(true);
        expect(matchesRuleExpressionFilterText('星巴克咖啡 退款', parsed, false)).toBe(false);
        expect(matchesRuleExpressionFilterText('热茶 测试', parsed, false)).toBe(false);
        expect(matchesRuleExpressionFilterText('午餐', parsed, false)).toBe(false);

        const grouped = parseRuleExpressionFilterQuery('（Coffee｜Tea） hot not=（refund｜void） !test');
        expect(matchesRuleExpressionFilterText('HOT tea', grouped, false)).toBe(true);
        expect(matchesRuleExpressionFilterText('tea', grouped, false)).toBe(false);
        expect(matchesRuleExpressionFilterText('hot coffee void', grouped, false)).toBe(false);
        expect(matchesRuleExpressionFilterText('hot coffee test', grouped, false)).toBe(false);

        for (const query of ['', '   ', '()']) {
            const empty = parseRuleExpressionFilterQuery(query);
            expect(matchesRuleExpressionFilterText('anything', empty, false)).toBe(true);
            expect(matchesRuleExpressionFilterText('anything', empty, true)).toBe(true);
        }
    });

    test('keeps regex mode bounded and fails closed for invalid patterns', () => {
        const parsed = parseRuleExpressionFilterQuery('^STAR.*KS$ NOT=(refund|void)');

        expect(matchesRuleExpressionFilterText('starbucks', parsed, true)).toBe(true);
        expect(matchesRuleExpressionFilterText('starbucks refund', parsed, true)).toBe(false);
        expect(matchesRuleExpressionFilterText('coffee shop', parsed, true)).toBe(false);

        const invalid = parseRuleExpressionFilterQuery('[');
        expect(matchesRuleExpressionFilterText('anything', invalid, true)).toBe(false);

        for (const query of ['coffee)', 'coffee）', 'coffee NOT=(refund))', '(coffee))']) {
            const malformed = parseRuleExpressionFilterQuery(query);
            expect(matchesRuleExpressionFilterText('coffee', malformed, false)).toBe(false);
            expect(matchesRuleExpressionFilterText('coffee', malformed, true)).toBe(false);
        }

        const incompleteInclude = parseRuleExpressionFilterQuery('(coffee');
        const incompleteExclude = parseRuleExpressionFilterQuery('coffee NOT=(refund');
        for (const useRegex of [false, true]) {
            expect(matchesRuleExpressionFilterText('coffee', incompleteInclude, useRegex)).toBe(true);
            expect(matchesRuleExpressionFilterText('tea', incompleteInclude, useRegex)).toBe(false);
            expect(matchesRuleExpressionFilterText('coffee', incompleteExclude, useRegex)).toBe(true);
            expect(matchesRuleExpressionFilterText('coffee refund', incompleteExclude, useRegex)).toBe(false);
        }

        const invalidExcluded = parseRuleExpressionFilterQuery('coffee NOT=(refund|[)');
        expect(matchesRuleExpressionFilterText('coffee', invalidExcluded, true)).toBe(false);
        expect(matchesRuleExpressionFilterText('coffee', invalidExcluded, false)).toBe(true);
        expect(matchesRuleExpressionFilterText('coffee [', invalidExcluded, false)).toBe(false);

        const invalidAlternative = parseRuleExpressionFilterQuery('coffee|[');
        expect(matchesRuleExpressionFilterText('coffee', invalidAlternative, true)).toBe(false);
        expect(matchesRuleExpressionFilterText('coffee', invalidAlternative, false)).toBe(true);
        expect(matchesRuleExpressionFilterText('[', invalidAlternative, false)).toBe(true);
    });

    test('keeps primary category filter ordering stable for rule center tables', () => {
        expect(primaryCategoryFilterTypeOrder).toStrictEqual([
            CategoryType.Income,
            CategoryType.Expense,
            CategoryType.Transfer,
            CategoryType.Investment,
        ]);
    });
});
