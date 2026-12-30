import { expect, jest, test } from '@jest/globals';
import { readFileSync, readdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import vm from 'node:vm';
import { APPLICATION_THEMES, APPLICATION_THEME_ORDER, resolveThemePreference } from '@/core/theme.ts';

const source = resolve(__dirname, '../../../src/web/src');

test('scoped styles never emit a page-wide selector via :global', () => {
    const { parse } = jest.requireActual('@vue/compiler-sfc') as {
        parse(content: string, options: { filename: string }): {
            descriptor: { styles: { scoped?: boolean; src?: string; content: string }[] };
        };
    };
    const files = readdirSync(source, { recursive: true, encoding: 'utf8' }).filter(file => file.endsWith('.vue'));
    expect(files.length).toBeGreaterThan(0);
    const offenders = files.filter(filename => {
        const { descriptor } = parse(readFileSync(join(source, filename), 'utf8'), { filename });
        return descriptor.styles.some(style => {
            if (!style.scoped) return false;
            const css = style.src
                ? readFileSync(resolve(dirname(join(source, filename)), style.src), 'utf8')
                : style.content;
            return /:global\(/i.test(css.replace(/\/\*[\s\S]*?\*\//g, ''));
        });
    });
    expect(offenders).toEqual([]);
});

const html = readFileSync(join(source, 'desktop.html'), 'utf8');

test('desktop startup permits viewport zoom and paints dark roots before mounting', () => {
    const viewport = html.match(/<meta\b[^>]*\bname\s*=\s*["']viewport["'][^>]*>/i)?.[0];
    expect(viewport).toBeDefined();
    expect(viewport).not.toMatch(/maximum-scale\s*=\s*1(?:\.0+)?(?![\d.])|user-scalable\s*=\s*no\b/i);
    expect(html).toMatch(/@media\s*\(prefers-color-scheme:\s*dark\)\s*\{\s*html,\s*body\s*\{[^}]*background-color:\s*#060504\b/i);
    expect(html).toContain('var(--ebk-boot-bg, #060504)');
    expect(html).toContain('var(--ebk-boot-bg, #faf8f4)');
});

type StorageValue = string | null | Error;

function checkBoot(raw: StorageValue, prefersDark: boolean | undefined, name: string, mode: string, bg: string) {
    const script = html.match(/<script>([\s\S]*?)<\/script>/i)?.[1];
    if (!script) throw new Error('Desktop theme bootstrap script missing');
    const attributes: Record<string, string> = {};
    const properties: Record<string, string> = {};
    const meta: Record<string, string> = {};
    const root = {
        setAttribute(key: string, value: string) { attributes[key] = value; },
        style: {
            setProperty(key: string, value: string) { properties[key] = value; },
            backgroundColor: '', colorScheme: ''
        }
    };
    vm.runInNewContext(script, {
        document: {
            documentElement: root,
            querySelector: (selector: string) => selector === 'meta[name="theme-color"]'
                ? { setAttribute(key: string, value: string) { meta[key] = value; } } : null
        },
        localStorage: {
            getItem(key: string) {
                if (raw instanceof Error) throw raw;
                return key === 'ebk_app_settings' ? raw : null;
            }
        },
        window: prefersDark === undefined ? {} : {
            matchMedia: (query: string) => ({ matches: query === '(prefers-color-scheme: dark)' && prefersDark })
        }
    });
    expect(attributes['data-ebk-theme']).toBe(mode);
    expect(attributes['data-ebk-theme-name']).toBe(name);
    expect(properties['--ebk-boot-bg']).toBe(bg);
    expect(root.style.backgroundColor).toBe(bg);
    expect(root.style.colorScheme).toBe(mode);
    expect(meta['content']).toBe(bg);
}

test('desktop startup covers all 18 themes', () => {
    expect(Object.keys(APPLICATION_THEMES)).toHaveLength(18);
});

test.each(Object.entries(APPLICATION_THEMES))('desktop startup applies %s over system preference', (theme, def) => {
    const bg = def.vuetify.colors['background'];
    if (!bg) throw new Error(`Missing background for ${theme}`);
    checkBoot(JSON.stringify({ theme }), !def.dark, theme, def.dark ? 'dark' : 'light', bg);
});

const fallbacks: StorageValue[] = [
    ...['auto', 'unknown-legacy', ' dark ', ['dark'], '__proto__', 'constructor'].map(theme => JSON.stringify({ theme })),
    null, '{broken', new Error('storage denied')
];

test.each(fallbacks)('desktop startup follows system preference for %p', raw => {
    checkBoot(raw, true, 'dark', 'dark', '#060504');
    checkBoot(raw, false, 'light', 'light', '#faf8f4');
    checkBoot(raw, undefined, 'light', 'light', '#faf8f4');
});

test('runtime resolveThemePreference matches desktop startup rejection of non-string and padded themes', () => {
    expect(resolveThemePreference(['dark'] as unknown as string, 'dark')).toBe('dark');
    expect(resolveThemePreference(['dark'] as unknown as string, 'light')).toBe('light');
    expect(resolveThemePreference(' dark ', 'light')).toBe('light');
    expect(resolveThemePreference('__proto__', 'dark')).toBe('dark');
});

test('finance-workspace dark rules cover html[data-ebk-theme="dark"] and all 9 dark themes', () => {
    const scss = readFileSync(join(source, 'styles/desktop/finance-workspace.scss'), 'utf8');
    expect(scss).toContain('html[data-ebk-theme="dark"]');
    for (const themeName of APPLICATION_THEME_ORDER) {
        if (APPLICATION_THEMES[themeName].dark) {
            expect(scss).toContain(`.v-theme--${themeName}`);
        }
    }
});

test('desktop global.scss preserves dialog sizing/fullscreen/scrollable and RTL drawer offsets', () => {
    const scss = readFileSync(join(source, 'styles/desktop/global.scss'), 'utf8');
    expect(scss).toContain('.v-dialog:not(.v-dialog--fullscreen) > .v-overlay__content');
    expect(scss).toContain('.v-dialog:not(.v-dialog--fullscreen):not(.v-dialog--scrollable) > .v-overlay__content > .v-card');
    expect(scss).not.toMatch(/max-height:\s*calc\(100dvh\s*-\s*24px\)\s*!important/);
    const { parse } = jest.requireActual('postcss') as {
        parse(css: string): { walkRules(callback: (rule: { selector: string; nodes: { prop?: string; important?: boolean; value?: string }[] }) => void): void };
    };
    const offsets: string[] = [];
    parse(scss).walkRules(({ selector, nodes }) => {
        if (/\.v-dialog\b/.test(selector)) {
            expect(nodes).not.toContainEqual(expect.objectContaining({ prop: 'max-width', important: true }));
        }
        for (const side of ['left', 'right']) {
            if (selector.includes(`.v-navigation-drawer--${side}.v-navigation-drawer--active:not(.v-navigation-drawer--temporary) ~ .v-main`)) {
                expect(nodes).toContainEqual(expect.objectContaining({ prop: `--v-layout-${side}`, value: '216px', important: true }));
                offsets.push(side);
            }
        }
    });
    expect(offsets).toEqual(expect.arrayContaining(['left', 'right']));
});
