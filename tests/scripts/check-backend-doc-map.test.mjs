import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { checkDocumentPaths, checkOverviewBudget, isDirectEntry } from '../../scripts/check-backend-doc-map.mjs';

test('bounds overview lines and UTF-8 bytes independently', () => {
    assert.doesNotThrow(() => checkOverviewBudget('x\n'.repeat(180)));
    assert.doesNotThrow(() => checkOverviewBudget('页'.repeat(6826) + 'x\n'));
    assert.throws(() => checkOverviewBudget('x\n'.repeat(180) + 'x'), /181\/180 lines/);
    assert.throws(() => checkOverviewBudget('页'.repeat(6827)), /20481\/20480 bytes/);
});

test('checks repository references in both Markdown and HTML', () => {
    for (const token of ['deploy/missing.yml', './src/backend/db/missing.rs', 'Cargo-missing.toml',
        'build_statci.bat', 'missing.cmd', '.dockerignore-missing', './missing folder/file.rs', '..foo.rs',
        'missing-dir/', 'src/backend/http/missing.rs', 'deploy/missing-file', 'unknown/missing.sql']) {
        assert.throws(() => checkDocumentPaths('`' + token + '`', ''), /Missing/, token);
        assert.throws(() => checkDocumentPaths('', `<code>${token}</code>`), /Missing/, token);
    }
});

test('rejects traversal even if the normalized destination exists', () => {
    for (const token of ['..', '../outside.rs', 'src/../../outside.rs', 'a/../b', 'src/../Cargo.toml',
        '../old folder/file.rs', './src/../missing file.rs', '..\\old folder\\file.rs']) {
        assert.throws(() => checkDocumentPaths('`' + token + '`', ''), /traversal/, token);
    }
});

test('checks HTML code text after removing nested markup and decoding expressions', () => {
    for (const html of ['<code>src/backend/<wbr>missing.rs</code>',
        '<CODE class="path">src/<span>backend/</span>\n\tmissing.rs</CODE>']) {
        assert.throws(() => checkDocumentPaths('', html), /Missing repository path: src\/backend\/missing\.rs/);
    }
    checkDocumentPaths('', '<code>./tool &amp;&amp; echo &quot;ok&quot;</code>');
});

test('requires directory references to resolve to directories', () => {
    assert.throws(() => checkDocumentPaths('', '<code>Cargo.toml/</code>'), /Not a directory/);
});

test('skips fenced examples until a matching fence of at least the opening length or EOF', () => {
    const missing = '`src/missing.rs`';
    const example = ['```text', missing, '   ```` \t'].join('\r\n');
    checkDocumentPaths(example, '');
    assert.throws(() => checkDocumentPaths(example + '\n' + missing, ''), /Missing/);
    checkDocumentPaths(['  ~~~~', '~~~', '````', '~~~~ text', '    ~~~~', missing].join('\n'), '');
});

test('accepts valid paths and ignores non-path spans', () => {
    const tokens = [
        './Cargo.toml', 'src/backend/http/', 'Dockerfile', 'REST /api/...', '/api/...',
        'preview_matching_feedback_json.dedup.source_chain', 'reconciliation.planned_operation=update_history',
        'success/data', 'success/result', '*_routes', 'cargo test -p bill-analyser-http',
        'bill_http_server', 'RawBill', 'category_id', 'https://example.org/missing.rs', 'src/*.rs'
    ];
    const markdown = tokens.map(token => '`' + token + '`').join(' ');
    const html = tokens.map(token => `<code>${token}</code>`).join(' ');
    checkDocumentPaths(markdown, html);
});

const checkerUrl = new URL('../../scripts/check-backend-doc-map.mjs', import.meta.url);
const checker = fileURLToPath(checkerUrl);

function runNode(...args) {
    const result = spawnSync(process.execPath, args, { encoding: 'utf8' });
    assert.ifError(result.error);
    assert.equal(result.status, 0, result.stderr);
    return result.stdout;
}

test('respects module entry metadata and falls back safely without it', () => {
    assert.equal(isDirectEntry(), false);
    assert.equal(isDirectEntry(checkerUrl.href, checker, false), false);
    assert.equal(isDirectEntry(checkerUrl.href, checker, null), true);
    assert.equal(isDirectEntry(import.meta.url, checker, null), false);
    assert.equal(isDirectEntry(checkerUrl.href, '', null), false);
    assert.equal(isDirectEntry(checkerUrl.href, checker + '.missing', null), false);
});

test('importing the checker does not run the CLI', () => {
    const stdout = runNode('--input-type=module', '-e', `await import(${JSON.stringify(checkerUrl.href)})`);
    assert.equal(stdout, '');
});

test('runs via a differently cased Windows path', { skip: process.platform !== 'win32' }, () => {
    // Node's ESM loader requires the extension itself to stay lowercase.
    const alternate = path.resolve(path.dirname(checker), '../SCRIPTS/CHECK-BACKEND-DOC-MAP.mjs');
    assert.equal(isDirectEntry(checkerUrl.href, alternate, null), true);
    assert.match(runNode(alternate), /^PASS /m);
});

test('runs via a temporary symlink', () => {
    const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'doc-map-'));
    try {
        let entry = path.join(temp, 'check.mjs');
        try {
            fs.symlinkSync(checker, entry, 'file');
        } catch (error) {
            if (process.platform !== 'win32' || error.code !== 'EPERM') throw error;
            const junction = path.join(temp, 'scripts');
            fs.symlinkSync(path.dirname(checker), junction, 'junction');
            entry = path.join(junction, path.basename(checker));
        }
        assert.equal(isDirectEntry(checkerUrl.href, entry, null), true);
        assert.match(runNode(entry), /^PASS /m);
    } finally {
        fs.rmSync(temp, { recursive: true, force: true });
    }
});
