import { expect, test } from '@jest/globals';
import zh from '../../../src/web/src/locales/zh_Hans.json';
import en from '../../../src/web/src/locales/en.json';

test('investment navigation and page titles use the requested funds terminology', () => {
    expect(zh['Investment cash flow']).toBe('投资资金');
    expect(en['Investment cash flow']).toBe('Investment funds');
});
