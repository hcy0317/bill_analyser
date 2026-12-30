#!/usr/bin/env node

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(scriptDir, '..');
const markdownPath = path.resolve(repoRoot, 'docs', 'backend-map.md');
const htmlPath = path.resolve(repoRoot, 'docs', 'backend-map.html');

const requiredAnchors = [
    'backend-layering',
    'api-request-lifecycle',
    'import-pipeline',
    'repository-data-flow',
    'development-recipes',
    'verification-matrix'
];

const requiredPaths = [
    'src/backend/http',
    'src/backend/core',
    'src/backend/db',
    'src/backend/parsers',
    'tests/backend/http',
    'tests/backend/core',
    'tests/backend/db',
    'tests/backend/parsers'
];

function readRequired(filePath) {
    if (!fs.existsSync(filePath)) {
        throw new Error(`Missing required file: ${path.relative(repoRoot, filePath)}`);
    }

    return fs.readFileSync(filePath, 'utf8');
}

function requireContains(source, needle, label) {
    if (!source.includes(needle)) {
        throw new Error(`Missing ${label}: ${needle}`);
    }
}

function requireNotContains(source, needle, label) {
    if (source.includes(needle)) {
        throw new Error(`Unexpected ${label}: ${needle}`);
    }
}

const repoFileExtension = /\.(?:rs|ts|tsx|js|jsx|mjs|cjs|vue|toml|lock|md|html|css|json|yml|yaml|sql|ps1|bat|cmd|sh|py|txt|xml|svg|cfg|ini|conf|env|example)$/i;
const rootFiles = new Set(['Dockerfile', 'Makefile', 'LICENSE']);

function isRepoPath(token, parts, directories) {
    if (!token || token.startsWith('/') || /[;|&=:<>*?$"'()]/.test(token)) {
        return false;
    }
    // Explicit relative paths can contain spaces, unlike inferred references.
    if (parts.includes('..') || token.startsWith('./')) return true;
    if (!/^[\p{L}\p{M}\p{N}._@+/-]+$/u.test(token)) return false;
    if (token.endsWith('/') || repoFileExtension.test(token)) return true;
    if (parts.length > 1) return directories.has(parts[0]);
    return rootFiles.has(token) || /^[.][A-Za-z0-9][A-Za-z0-9._-]*$/.test(token);
}

function stripFencedCode(markdown) {
    const prose = [];
    let fence = null;
    for (const line of markdown.split(/\r\n?|\n/)) {
        const marker = /^ {0,3}(`{3,}|~{3,})(.*)$/.exec(line);
        if (fence) {
            if (marker && marker[1].startsWith(fence) && /^[ \t]*$/.test(marker[2])) fence = null;
        } else if (marker) {
            fence = marker[1];
        } else {
            prose.push(line);
        }
    }
    return prose.join('\n');
}

const htmlEntities = { '&amp;': '&', '&lt;': '<', '&gt;': '>', '&quot;': '"', '&#39;': "'", '&#x27;': "'" };

function htmlCodeText(content) {
    return content.replace(/<[^>]+>/g, '')
        .replace(/&(?:amp|lt|gt|quot|#39|#x27);/gi, entity => htmlEntities[entity.toLowerCase()])
        .replace(/[\r\n\t]+ */g, '');
}

export function checkDocumentPaths(markdown, html) {
    const directories = new Set(fs.readdirSync(repoRoot, { withFileTypes: true })
        .filter(entry => entry.isDirectory()).map(entry => entry.name));
    const prose = stripFencedCode(markdown);
    const spans = [
        ...Array.from(prose.matchAll(/`([^`\r\n]+)`/g), match => match[1]),
        ...Array.from(html.matchAll(/<code\b[^>]*>([\s\S]*?)<\/code>/gi), match => htmlCodeText(match[1]))
    ];
    const errors = new Set();
    for (const span of spans) {
        const token = span.trim().replaceAll('\\', '/');
        const parts = token.split('/');
        if (!isRepoPath(token, parts, directories)) continue;

        const resolved = path.resolve(repoRoot, token);
        const relative = path.relative(repoRoot, resolved);
        if (parts.includes('..') || relative === '..' || relative.startsWith('..' + path.sep) || path.isAbsolute(relative)) {
            errors.add(`Path traversal: ${token}`);
        } else if (!fs.existsSync(resolved)) {
            errors.add(`Missing repository path: ${token}`);
        } else if (token.endsWith('/') && !fs.statSync(resolved).isDirectory()) {
            errors.add(`Not a directory: ${token}`);
        }
    }
    if (errors.size) {
        throw new Error([...errors].join('; '));
    }
}

function checkNoExternalRuntime(html) {
    const externalPatterns = [
        /https?:\/\//i,
        /<script\b/i,
        /cdn/i
    ];

    for (const pattern of externalPatterns) {
        if (pattern.test(html)) {
            throw new Error(`HTML must stay static and dependency-free; matched ${pattern}`);
        }
    }
}

export function checkOverviewBudget(markdown) {
    const lines = markdown.split(/\r?\n/).length - Number(markdown.endsWith('\n'));
    const bytes = Buffer.byteLength(markdown, 'utf8');
    if (lines > 180 || bytes > 20480) {
        throw new Error(`docs/PROJECT_OVERVIEW.md: ${lines}/180 lines, ${bytes}/20480 bytes`);
    }
}

function main() {
    checkOverviewBudget(readRequired(path.resolve(repoRoot, 'docs', 'PROJECT_OVERVIEW.md')));
    const markdown = readRequired(markdownPath);
    const html = readRequired(htmlPath);

    requireContains(markdown, 'Canonical source: docs/backend-map.md', 'Markdown canonical marker');
    requireContains(html, 'Canonical source: docs/backend-map.md', 'HTML canonical marker');
    requireNotContains(markdown, '.tmp/', 'ignored temporary artifact path in Markdown');
    requireNotContains(html, '.tmp/', 'ignored temporary artifact path in HTML');

    for (const anchor of requiredAnchors) {
        requireContains(markdown, `id="${anchor}"`, `Markdown anchor ${anchor}`);
        requireContains(html, `id="${anchor}"`, `HTML anchor ${anchor}`);
    }

    for (const sourcePath of requiredPaths) {
        requireContains(markdown, sourcePath, `Markdown source path ${sourcePath}`);
    }

    for (const flowWord of ['后端分层', 'API 请求生命周期', '导入管线', 'Repository 数据流', '验证矩阵']) {
        requireContains(markdown, flowWord, `Markdown flow block ${flowWord}`);
        requireContains(html, flowWord, `HTML flow block ${flowWord}`);
    }

    checkDocumentPaths(markdown, html);
    checkNoExternalRuntime(html);

    console.log('PASS backend doc map has required static markers and valid repository paths');
}

export function isDirectEntry(metaUrl = import.meta.url, argv1 = process.argv[1], metaMain = import.meta.main) {
    if (typeof metaMain === 'boolean') return metaMain;
    if (!argv1) return false;
    try {
        const modulePath = fs.realpathSync.native(fileURLToPath(metaUrl));
        const entryPath = fs.realpathSync.native(path.resolve(argv1));
        return process.platform === 'win32'
            ? modulePath.toLowerCase() === entryPath.toLowerCase()
            : modulePath === entryPath;
    } catch {
        return false;
    }
}

if (isDirectEntry()) {
    try {
        main();
    } catch (error) {
        console.error(`FAIL ${error instanceof Error ? error.message : String(error)}`);
        process.exitCode = 1;
    }
}
