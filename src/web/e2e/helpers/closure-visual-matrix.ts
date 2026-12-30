import { expect, type Page } from '@playwright/test';

export const closureVisualVariants = [
    { name: 'desktop-wide-light', mobile: false, width: 1440, dark: false, zoom: 1 },
    { name: 'desktop-narrow-dark-zoom', mobile: false, width: 900, dark: true, zoom: 1.25 },
    { name: 'mobile-360-light', mobile: true, width: 360, dark: false, zoom: 1 },
    { name: 'mobile-390-dark', mobile: true, width: 390, dark: true, zoom: 1 },
    { name: 'mobile-430-light-zoom', mobile: true, width: 430, dark: false, zoom: 1.25 }
];

export async function prepareClosureVisual(page: Page, variant: typeof closureVisualVariants[number]): Promise<void> {
    await page.setViewportSize({ width: variant.width, height: 1000 });
    await page.emulateMedia({ colorScheme: variant.dark ? 'dark' : 'light' });
    await page.addInitScript(zoom => {
        document.addEventListener('DOMContentLoaded', () => { document.documentElement.style.zoom = String(zoom); });
    }, variant.zoom);
}

export async function checkClosureKeyboard(page: Page): Promise<void> {
    await page.keyboard.press('Tab');
    expect(await page.evaluate(() => document.activeElement !== document.body && document.activeElement !== null)).toBe(true);
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
}
