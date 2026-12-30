export function inputTime(time: number): string {
    const date = new Date(time * 1000);
    if (!Number.isFinite(date.getTime())) { return ''; }
    return new Date(date.getTime() - date.getTimezoneOffset() * 60000).toISOString().slice(0, 19);
}

export function parseInputTime(text: string): number {
    const time = Math.floor(new Date(text).getTime() / 1000);
    const normalized = text.length === 16 ? `${text}:00` : text;
    if (!text.trim() || !Number.isSafeInteger(time) || inputTime(time) !== normalized) { throw new Error('Invalid investment interval'); }
    return time;
}

// JSON cannot represent i64 amounts outside the browser's exact integer range.
export function assertSafeInvestmentNumbers(value: unknown): void {
    if (typeof value === 'number' && !Number.isSafeInteger(value)) {
        throw new Error('Investment amount exceeds exact display range');
    }
    if (value && typeof value === 'object') {
        Object.values(value).forEach(assertSafeInvestmentNumbers);
    }
}

export function parseInvestmentAmount(text: string, parse: (text: string) => number, decimalSeparator = '.'): number {
    if (!text.trim()) { throw new Error('Enter total assets explicitly; blank is not zero'); }
    const unsigned = text.trim().replace(/^-/, '');
    const parts = unsigned.split(decimalSeparator);
    if (parts.length > 2 || !/\p{Nd}/u.test(unsigned) || parts.some(part => !/^\p{Nd}*$/u.test(part)) || (parts[1]?.length ?? 0) > 2) {
        throw new Error('Invalid investment total assets');
    }
    const value = parse(text.trim());
    if (!Number.isSafeInteger(value)) { throw new Error('Invalid investment total assets'); }
    return value;
}
