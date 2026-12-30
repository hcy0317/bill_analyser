#!/usr/bin/env node
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import process from 'node:process';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const scriptPath = fileURLToPath(import.meta.url);
const scriptDir = path.dirname(scriptPath);
const defaultRepoRoot = path.resolve(scriptDir, '..');


const ROUTE_COMMAND = 'cargo test -p bill-analyser-http --test runtime_route_ownership_contract -- --nocapture';
const RUST_WORKSPACE_COVERAGE_COMMAND = 'cargo llvm-cov --workspace --lcov --output-path workspace.lcov --fail-under-lines 35';
const LOCAL_RUST_BUSINESS_DIFF_GUARD = 'git -c gc.auto=0 diff --quiet "${mergeBase}...${head}" -- src/backend';
const LOCAL_FRONTEND_BUSINESS_DIFF_GUARD = 'git -c gc.auto=0 diff --quiet "${mergeBase}...${head}" -- src/web/src';
const RUST_COVERAGE = 'node scripts/governance-normalizers.mjs changed-coverage --lcov workspace.lcov --diff .omx/ultragoal/evidence/rust-changed.diff --threshold 90 --require-matched-files --require-executable-lines --allow-no-business-files';
const FRONTEND_COVERAGE = 'node scripts/governance-normalizers.mjs changed-coverage --lcov src/web/coverage/lcov.info --diff .omx/ultragoal/evidence/frontend-changed.diff --threshold 90 --require-matched-files --require-executable-lines --allow-no-business-files';
const E2E_SCOPE_TEST_COMMAND = 'node scripts/check-e2e-scope.mjs';
const E2E_OUTCOME_TEST_COMMAND = 'node scripts/check-e2e-outcome.mjs';
const IMPORT_TRANSPORT_STEP = 'Check desktop import transport ownership';
const IMPORT_TRANSPORT_COMMAND = 'npm --prefix src/web run lint:import-transport';
const WEB_SERVICE_BOUNDARIES_STEP = 'Check web service boundaries';
const WEB_SERVICE_BOUNDARIES_COMMAND = 'npm --prefix src/web run lint:web-service-boundaries';
const IMAGE_BUILDX_ACTION = 'https://github.com/docker/setup-buildx-action@v3';
const IMAGE_BUILD_ACTION = 'https://github.com/docker/build-push-action@v6';
const IMAGE_BUILD_TARGETS = [
    // 镜像构建的 CARGO_BUILD_JOBS 必须显式传：Dockerfile 的 ARG 默认是 1（保护 7GB 本地机），
    // 而 runner 有 16 个 CPU，不传就等于把 release 编译压成单线程。
    { name: 'Build backend runtime image', target: 'backend-runtime', tag: 'bill-analyser-backend:ci', scope: 'backend-image', buildArgs: 'CARGO_BUILD_JOBS=8' },
    { name: 'Build frontend runtime image', target: 'frontend-runtime', tag: 'bill-analyser-frontend:ci', scope: 'frontend-image' },
];
const IMAGE_SMOKE_FRAGMENTS = [
    '--add-host backend:127.0.0.1',
    '--entrypoint nginx bill-analyser-frontend:ci -t',
    'test -s /usr/share/nginx/html/index.html',
    'rapidocr_adapter.py --check',
    'test -x /usr/local/bin/bill_http_server -a -x /usr/local/bin/bill_cluster_control',
];
const RUST_ONLY_COMMAND = 'node scripts/check-rust-only-source-tree.mjs';
const FRONTEND_COVERAGE_SCRIPT = 'cross-env CI=1 COVERAGE_GATE=1 TS_NODE_PROJECT="./tsconfig.jest.json" jest --maxWorkers=50% --coverage';
const ACTIVE_RESIDUAL_PATTERN = /scripts(?:[/\\]+)hooks|scripts(?:[/\\]+)agent_stack_health\.py/i;
function normalizeCommand(value) {
    return String(value ?? '')
        .replace(/\r\n/g, '\n')
        .split('\n')
        .map(line => line.trim())
        .filter(Boolean)
        .join('\n');
}

function validateFrontendTestScripts(packageJson) {
    const actual = normalizeCommand(packageJson?.scripts?.['test:coverage']);
    if (actual !== FRONTEND_COVERAGE_SCRIPT) {
        throw new Error('src/web test:coverage must run exactly one coverage-enabled Jest command');
    }
    return { test_coverage: actual };
}

const PROJECT_SKILLS = [
    '.agents/skills/bill-analyser-ui-style-reference/SKILL.md',
    '.agents/skills/parser-maintenance/SKILL.md',
    '.agents/skills/gitea-ci-cache-discipline/SKILL.md',
];
const RETIRED_PATHS = [
    '.claude', '.codex', '.github', '.opencode', '.cursor', 'mcp-configs', 'CLAUDE.md', 'opencode.json', '.mcp.json',
];

function activeConfigInventory(repoRoot = defaultRepoRoot) {
    const labels = new Set(['AGENTS.md', ...PROJECT_SKILLS]);
    const skills = path.join(repoRoot, '.agents', 'skills');
    if (fs.existsSync(skills)) {
        for (const file of fs.readdirSync(skills, { recursive: true })) {
            if (path.basename(file) === 'SKILL.md') {
                labels.add(`.agents/skills/${file.split(path.sep).join('/')}`);
            }
        }
    }
    return [...labels].sort().map(label => ({ label, path: path.join(repoRoot, label) }));
}

function validateActiveConfigs(repoRoot = defaultRepoRoot) {
    const inventory = activeConfigInventory(repoRoot);
    const findings = [];
    // Include new adapters before staging, but leave ignored local logs alone.
    const retired = execFileSync('git', [
        'ls-files', '-z', '--cached', '--others', '--exclude-standard', '--', ...RETIRED_PATHS,
    ], { cwd: repoRoot, encoding: 'utf8' });
    for (const file of retired.split('\0').filter(Boolean)) {
        findings.push(`${file}:1 retired platform adapter`);
    }
    for (const item of inventory) {
        if (item.label !== 'AGENTS.md' && !PROJECT_SKILLS.includes(item.label)) {
            findings.push(`${item.label}:1 unexpected project skill`);
        }
        if (!fs.statSync(item.path, { throwIfNoEntry: false })?.isFile()) {
            findings.push(`${item.label}:1 missing required active config`);
            continue;
        }
        const lines = fs.readFileSync(item.path, 'utf8').split(/\r?\n/);
        if (lines.at(-1) === '') lines.pop();
        if (item.label === 'AGENTS.md' && lines.length > 80) {
            findings.push(`AGENTS.md:81 exceeds 80 lines (${lines.length})`);
        }
        lines.forEach((line, index) => {
            if (ACTIVE_RESIDUAL_PATTERN.test(line)) {
                findings.push(`${item.label}:${index + 1} references removed hook/tooling command`);
            }
        });
    }
    if (findings.length > 0) {
        throw new Error(`Active config validation failed:\n${findings.join('\n')}`);
    }
    return inventory.map(item => item.label);
}

function loadLockedYaml(repoRoot = defaultRepoRoot, {
    createRequireFn = createRequire,
    lockData = null,
} = {}) {
    const packagePath = path.join(repoRoot, 'src', 'web', 'package.json');
    const lockPath = path.join(repoRoot, 'src', 'web', 'package-lock.json');
    if (!fs.existsSync(packagePath)) {
        throw new Error('Missing src/web/package.json for locked YAML resolution');
    }
    const lock = lockData ?? JSON.parse(fs.readFileSync(lockPath, 'utf8'));
    const lockedPackage = lock?.packages?.['node_modules/js-yaml'];
    if (!lockedPackage?.version) {
        throw new Error('src/web/package-lock.json is missing node_modules/js-yaml');
    }

    let scopedRequire;
    let packageJsonPath;
    let resolvedPackage;
    let yaml;
    try {
        scopedRequire = createRequireFn(packagePath);
        packageJsonPath = scopedRequire.resolve('js-yaml/package.json');
        resolvedPackage = scopedRequire(packageJsonPath);
        yaml = scopedRequire('js-yaml');
    } catch (error) {
        throw new Error(`Unable to resolve lockfile-pinned js-yaml from src/web/package.json: ${error.message}`);
    }
    if (resolvedPackage.version !== lockedPackage.version) {
        throw new Error(`js-yaml lock/resolution mismatch: lock=${lockedPackage.version}, resolved=${resolvedPackage.version}`);
    }
    const expectedRoot = path.join(repoRoot, 'src', 'web', 'node_modules', 'js-yaml');
    const relative = path.relative(expectedRoot, packageJsonPath);
    if (relative.startsWith('..') || path.isAbsolute(relative)) {
        throw new Error(`js-yaml resolved outside src/web node_modules: ${packageJsonPath}`);
    }
    if (typeof yaml?.load !== 'function') {
        throw new Error('Resolved js-yaml does not expose load()');
    }
    return {
        parser: yaml,
        version: resolvedPackage.version,
        packageJsonPath,
    };
}


function requireFragments(step, jobId, fragments) {
    const command = normalizeCommand(step.run);
    let previous = -1;
    for (const fragment of fragments) {
        const normalized = normalizeCommand(fragment);
        const index = command.indexOf(normalized);
        if (index === -1) {
            throw new Error(`${jobId}/${step.name} is missing required command: ${normalized}`);
        }
        if (index <= previous) {
            throw new Error(`${jobId}/${step.name} command order drift at: ${normalized}`);
        }
        previous = index;
    }
}


function validateLocalCiScript(text) {
    const required = [
        'node scripts/resolve-ci-diff-refs.mjs --self-test',
        E2E_SCOPE_TEST_COMMAND,
        E2E_OUTCOME_TEST_COMMAND,
        'node scripts/check-governance-normalizers.mjs',
        'node scripts/check-gitea-workflow.mjs --self-test',
        'node scripts/check-gitea-workflow.mjs',
        ROUTE_COMMAND,
        'cargo metadata --locked --format-version 1',
        RUST_WORKSPACE_COVERAGE_COMMAND,
        LOCAL_RUST_BUSINESS_DIFF_GUARD,
        RUST_COVERAGE,
        LOCAL_FRONTEND_BUSINESS_DIFF_GUARD,
        FRONTEND_COVERAGE,
        'trim_ci_caches.ps1',
        '[scriptblock]::Create($Command)',
        'throw "$Name failed with exit code $childExitCode"',
        'PASS local CI fail-closed self-test',
    ];
    for (const fragment of required) {
        if (!text.includes(fragment)) {
            throw new Error(`scripts/run_ci_local.ps1 is missing: ${fragment}`);
        }
    }
    if (text.includes('cargo test --workspace')) {
        throw new Error('scripts/run_ci_local.ps1 has a duplicate full Rust workspace test executor');
    }
    requireFragments({
        name: 'Rust changed-line coverage',
        run: text,
    }, 'local-ci', [
        LOCAL_RUST_BUSINESS_DIFF_GUARD,
        '$rustBusinessDiffExit = $LASTEXITCODE',
        'if ($rustBusinessDiffExit -eq 0)',
        'elseif ($rustBusinessDiffExit -eq 1)',
        RUST_COVERAGE,
        'else { exit $rustBusinessDiffExit }',
    ]);
    requireFragments({
        name: 'Frontend changed-line coverage',
        run: text,
    }, 'local-ci', [
        LOCAL_FRONTEND_BUSINESS_DIFF_GUARD,
        '$frontendBusinessDiffExit = $LASTEXITCODE',
        'if ($frontendBusinessDiffExit -eq 0)',
        'elseif ($frontendBusinessDiffExit -eq 1)',
        FRONTEND_COVERAGE,
        'else { exit $frontendBusinessDiffExit }',
    ]);
    const trim = text.lastIndexOf('trim_ci_caches.ps1');
    for (const gate of [RUST_COVERAGE, FRONTEND_COVERAGE]) {
        const gateIndex = text.indexOf(gate);
        if (gateIndex === -1 || trim === -1 || gateIndex >= trim) {
            throw new Error('scripts/run_ci_local.ps1 must run changed coverage before cache trim');
        }
    }
}


const RUST_VERSION = '1.98.0';
const RUST_CACHE_PATHS = '~/.rustup/toolchains\n~/.rustup/update-hashes\n~/.rustup/settings.toml\n~/.cargo/bin/rustup\n~/.cargo/bin/cargo\n~/.cargo/bin/rustc\n~/.cargo/bin/rustdoc';
const CARGO_CACHE_PATHS = '~/.cargo/registry/index\n~/.cargo/registry/cache\n~/.cargo/git/db';
const RUST_CACHE_KEY = '${{ runner.os }}-rust-toolchain-slim-v4-1.98.0-minimal';
const CARGO_CACHE_KEY = "${{ runner.os }}-cargo-slim-v3-rust-1.98.0-${{ hashFiles('Cargo.lock') }}";
const NPM_CACHE_KEY = "${{ runner.os }}-npm-slim-v1-${{ hashFiles('src/web/package-lock.json') }}";

function requiredStep(job, name, command = null) {
    const steps = job.steps.filter(step => step.name === name);
    assert.equal(steps.length, 1, `Exactly one ${name} step is required`);
    assert.equal(steps[0].if, undefined, `${name} must not be skipped`);
    if (command !== null) assert.equal(normalizeCommand(steps[0].run), command, `${name} command drift`);
    return steps[0];
}

function validateRequiredE2e(workflow) {
    const job = workflow.jobs['e2e-ci'];
    assert.equal(job.services?.postgres?.image, 'postgres:16-alpine');
    assert.equal(job.services?.weaviate?.image, 'cr.weaviate.io/semitechnologies/weaviate:1.37.4');
    assert.equal(job.services.postgres.ports, undefined, 'No fixed PostgreSQL host port');
    assert.equal(job.services.weaviate.ports, undefined, 'No fixed Weaviate host port');
    assert.deepEqual(job.services.postgres.env, {
        POSTGRES_DB: 'bill_analyser_e2e', POSTGRES_USER: 'bill_analyser_e2e', POSTGRES_PASSWORD: 'bill_analyser_e2e',
    });
    const expectedEnv = {
        BILL_ANALYSER_DATABASE_BACKEND: 'postgres',
        BILL_ANALYSER_POSTGRES_URL: 'postgresql://bill_analyser_e2e:bill_analyser_e2e@postgres:5432/bill_analyser_e2e',
        BILL_ANALYSER_WEAVIATE_ENABLED: 'true',
        BILL_ANALYSER_WEAVIATE_ENDPOINT: 'http://weaviate:8080',
        BILL_ANALYSER_HTTP_BIND: '127.0.0.1:5000',
        BILL_ANALYSER_AUTH_ENABLE_USER_REGISTRATION: 'true',
        BILL_ANALYSER_AUTH_REQUIRE_EMAIL_VERIFICATION: 'false',
        E2E_STRICT_CLEANUP: 'true', E2E_ALLOW_CI_SERVICE_HOSTS: 'true',
    };
    for (const [key, value] of Object.entries(expectedEnv)) {
        assert.equal(String(job.env?.[key]), value, `E2E ${key} drift`);
    }
    for (const key of ['E2E_RUN_ID', 'BILL_ANALYSER_AUTH_JWT_SECRET', 'E2E_EXPECTED_WEAVIATE_PREFIX']) {
        assert.ok(job.env[key], `${key} must be non-empty`);
    }
    assert.equal(job.env.E2E_EXPECTED_WEAVIATE_PREFIX, job.env.BILL_ANALYSER_WEAVIATE_COLLECTION_PREFIX);
    assert.ok(job.env.E2E_EXPECTED_WEAVIATE_PREFIX.startsWith('BillAnalyserE2E'));
    requiredStep(job, 'Run deterministic E2E supervisor', 'npm --prefix src/web run e2e:ci:smoke');
}

function validateImageBuild(job) {
    const buildx = requiredStep(job, 'Set up Docker Buildx');
    assert.equal(buildx.uses, IMAGE_BUILDX_ACTION);
    for (const { name, target, tag, scope, buildArgs } of IMAGE_BUILD_TARGETS) {
        const step = requiredStep(job, name);
        assert.equal(step.uses, IMAGE_BUILD_ACTION, `${name} action drift`);
        assert.equal(step.with?.context, '.', `${name} context drift`);
        assert.equal(step.with?.file, 'Dockerfile', `${name} file drift`);
        assert.equal(step.with?.target, target, `${name} target drift`);
        assert.equal(step.with?.tags, tag, `${name} tag drift`);
        assert.equal(step.with?.['build-args'], buildArgs, `${name} build-args drift`);
        assert.equal(String(step.with?.load), 'true', `${name} must load the image for the smoke test`);
        assert.equal(step.with?.push, undefined, `${name} must not push`);
        assert.equal(step.with?.['cache-from'], `type=gha,scope=${scope}`, `${name} cache-from drift`);
        assert.equal(step.with?.['cache-to'], `type=gha,mode=max,scope=${scope}`, `${name} cache-to drift`);
    }
    requireFragments(requiredStep(job, 'Smoke test built images'), 'image-ci', IMAGE_SMOKE_FRAGMENTS);
    const index = name => job.steps.findIndex(step => step.name === name);
    for (const [before, after] of [
        ['Checkout', 'Set up Docker Buildx'],
        ['Set up Docker Buildx', 'Build backend runtime image'],
        ['Build backend runtime image', 'Build frontend runtime image'],
        ['Build frontend runtime image', 'Smoke test built images'],
    ]) assert.ok(index(before) >= 0 && index(before) < index(after), `${before} must precede ${after}`);
}

function validateSteps(jobId, job) {
    assert.ok(Array.isArray(job.steps), `${jobId} steps must be an array`);
    for (const step of job.steps) {
        assert.equal(step['continue-on-error'], undefined, 'CI failures must fail the job');
        if (step.uses) assert.ok(step.uses.startsWith('https://github.com/'), 'Absolute action URL required');
        const isBoundaryLint = jobId === 'e2e-ci' && (
            (step.name === IMPORT_TRANSPORT_STEP && normalizeCommand(step.run) === IMPORT_TRANSPORT_COMMAND)
            || (step.name === WEB_SERVICE_BOUNDARIES_STEP && normalizeCommand(step.run) === WEB_SERVICE_BOUNDARIES_COMMAND)
        );
        assert.ok(isBoundaryLint || !/llvm-cov|changed-coverage|cargo (?:fmt|clippy|test)|lint(?::ci)?|test:coverage|check-.*\.mjs/.test(step.run ?? ''), 'Local checks must not run again in CI');
        const paths = String(step.with?.path ?? '').split(/\r?\n/).map(line => line.trim());
        assert.ok(!paths.some(value => /(^|\/)(target|node_modules|dist|coverage|src|checkouts)$/.test(value)), 'Do not cache generated outputs or expanded dependencies');
    }
}

function validateImageJob(workflow) {
    const job = workflow.jobs['image-ci'];
    assert.ok(job, 'image-ci job is required');
    assert.equal(job['runs-on'], 'ubuntu-latest');
    for (const field of ['if', 'needs', 'timeout-minutes', 'environment']) {
        assert.equal(job[field], undefined, `Unsupported/skipped image job ${field}`);
    }
    validateSteps('image-ci', job);
    const checkout = requiredStep(job, 'Checkout');
    assert.equal(checkout.uses, 'https://github.com/actions/checkout@v4');
    assert.equal(Number(checkout.with?.['fetch-depth']), 1, 'Image job needs a shallow checkout');
    assert.equal(
        job.steps.filter(step => String(step.uses ?? '').includes('/actions/cache/')).length,
        0,
        'Image job must not read or write the npm/Cargo/rustup caches',
    );
    assert.equal(job.steps.filter(step => /\bnpm ci\b/.test(step.run ?? '')).length, 0, 'Image job must not install host npm dependencies');
    validateImageBuild(job);
}

function validateWorkflow(workflow) {
    assert.ok(workflow && typeof workflow === 'object', 'Workflow YAML must be an object');
    assert.deepEqual(Object.keys(workflow.jobs ?? {}), ['e2e-ci', 'image-ci'], 'CI must contain the E2E job and the image job');
    assert.equal(String(workflow.env?.CARGO_PROFILE_DEV_DEBUG), '0');
    assert.equal(String(workflow.env?.CARGO_INCREMENTAL), '0');
    assert.deepEqual(workflow.on?.push?.branches, ['main']);
    assert.ok(Object.hasOwn(workflow.on ?? {}, 'pull_request'));
    assert.ok(Object.hasOwn(workflow.on ?? {}, 'workflow_dispatch'));
    // Gitea >= 1.26 supports run-level `concurrency` (PR #32751) and no longer auto-cancels
    // superseded runs on its own, so the block is part of the CI contract instead of unsupported syntax.
    assert.deepEqual(
        workflow.concurrency,
        { group: '${{ gitea.workflow }}-${{ gitea.ref }}', 'cancel-in-progress': true },
        'Run-level concurrency must cancel superseded runs of the same ref',
    );
    for (const event of ['push', 'pull_request']) {
        assert.equal(workflow.on[event]?.paths, undefined);
        assert.equal(workflow.on[event]?.['paths-ignore'], undefined);
    }
    const job = workflow.jobs['e2e-ci'];
    assert.equal(job['runs-on'], 'ubuntu-latest');
    for (const field of ['if', 'needs', 'timeout-minutes', 'environment']) {
        assert.equal(job[field], undefined, `Unsupported/skipped CI job ${field}`);
    }
    assert.ok(Array.isArray(job.steps));
    validateSteps('e2e-ci', job);
    assert.equal(
        job.steps.filter(step => /docker\/(?:build-push|setup-buildx)-action/.test(String(step.uses ?? ''))).length,
        0,
        '镜像构建必须留在 image-ci job',
    );
    const checkout = requiredStep(job, 'Checkout');
    assert.equal(checkout.uses, 'https://github.com/actions/checkout@v4');
    assert.equal(Number(checkout.with?.['fetch-depth']), 1, 'Build-only CI needs a shallow checkout');
    const node = requiredStep(job, 'Setup Node.js 22');
    assert.equal(node.uses, 'https://github.com/actions/setup-node@v4');
    assert.equal(String(node.with?.['node-version']), '22');
    requiredStep(job, 'Setup Rust 1.98.0', `bash scripts/setup-ci-rust.sh ${RUST_VERSION}`);
    const installs = job.steps.filter(step => /\bnpm ci\b/.test(step.run ?? ''));
    assert.equal(installs.length, 1, 'Install npm dependencies once');
    requiredStep(job, 'Install locked dependencies', 'npm ci --prefix src/web --prefer-offline --no-audit --no-fund');
    requiredStep(job, IMPORT_TRANSPORT_STEP, IMPORT_TRANSPORT_COMMAND);
    requiredStep(job, WEB_SERVICE_BOUNDARIES_STEP, WEB_SERVICE_BOUNDARIES_COMMAND);
    requiredStep(job, 'Build frontend', 'npm --prefix src/web run build');
    requiredStep(job, 'Install Playwright Chromium', 'npm --prefix src/web run e2e:install -- --with-deps --only-shell');
    validateRequiredE2e(workflow);
    for (const [name, paths, key, restoreKeys] of [
        ['Restore Rust toolchain cache', RUST_CACHE_PATHS, RUST_CACHE_KEY, RUST_CACHE_KEY],
        ['Restore Cargo cache', CARGO_CACHE_PATHS, CARGO_CACHE_KEY, '${{ runner.os }}-cargo-slim-v3-rust-1.98.0-'],
        ['Restore npm cache', '~/.npm', NPM_CACHE_KEY, '${{ runner.os }}-npm-slim-v1-'],
    ]) {
        const step = requiredStep(job, name);
        assert.equal(step.uses, 'https://github.com/actions/cache/restore@v4');
        assert.equal(normalizeCommand(step.with?.path), paths, `${name} paths drift`);
        assert.equal(step.with?.key, key, `${name} key drift`);
        assert.equal(normalizeCommand(step.with?.['restore-keys']), restoreKeys);
    }
    const index = name => job.steps.findIndex(step => step.name === name);
    for (const [before, after] of [
        ['Restore Rust toolchain cache', 'Setup Rust 1.98.0'],
        ['Restore npm cache', 'Install locked dependencies'],
        ['Install locked dependencies', IMPORT_TRANSPORT_STEP],
        [IMPORT_TRANSPORT_STEP, WEB_SERVICE_BOUNDARIES_STEP],
        [WEB_SERVICE_BOUNDARIES_STEP, 'Build frontend'],
        ['Build frontend', 'Run deterministic E2E supervisor'],
        ['Setup Rust 1.98.0', 'Run deterministic E2E supervisor'],
        ['Install Playwright Chromium', 'Run deterministic E2E supervisor'],
        ['Run deterministic E2E supervisor', 'Trim backend caches before cache save'],
        ['Run deterministic E2E supervisor', 'Trim frontend caches before cache save'],
    ]) assert.ok(index(before) >= 0 && index(before) < index(after), `${before} must precede ${after}`);
    for (const [name, id, paths, key, trim, saveFlag] of [
        ['Save Rust toolchain cache', 'rust-toolchain-cache', RUST_CACHE_PATHS, RUST_CACHE_KEY, 'backend-cache-trim', 'rust_toolchain_cache_save'],
        ['Save Cargo cache', 'cargo-cache', CARGO_CACHE_PATHS, CARGO_CACHE_KEY, 'backend-cache-trim', 'cargo_cache_save'],
        ['Save npm cache', 'npm-cache', '~/.npm', NPM_CACHE_KEY, 'frontend-cache-trim', 'npm_cache_save'],
    ]) {
        const step = job.steps.find(step => step.name === name);
        assert.ok(step, `${name} is required`);
        assert.equal(step.uses, 'https://github.com/actions/cache/save@v4');
        assert.equal(normalizeCommand(step.with?.path), paths);
        assert.equal(step.with?.key, key);
        assert.equal(step.if, `steps.${trim}.outputs.${saveFlag} == 'true' && steps.${id}.outputs.cache-primary-key != '' && steps.${id}.outputs.cache-matched-key != steps.${id}.outputs.cache-primary-key`);
        const trimStep = job.steps.find(step => step.id === trim);
        assert.ok(trimStep && job.steps.indexOf(trimStep) < job.steps.indexOf(step), 'Trim before cache save');
    }
    validateImageJob(workflow);
    return {
        jobs: Object.keys(workflow.jobs),
        concurrency: 'run-level group per ref, cancel-in-progress',
        local_quality_checks: true,
        rust_build: 'E2E supervisor builds and starts the same binary',
        image_build: IMAGE_BUILD_TARGETS.map(item => item.target),
        image_job: 'docker build + smoke in its own job, without npm/Cargo/rustup caches',
    };
}

function testActiveConfigs() {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'bill-config-'));
    const put = (file, text = 'ok\n') => {
        const target = path.join(root, file);
        fs.mkdirSync(path.dirname(target), { recursive: true });
        fs.writeFileSync(target, text);
    };
    const validate = () => validateActiveConfigs(root);
    try {
        execFileSync('git', ['init', '--quiet'], { cwd: root });
        put('.gitignore', '*.log\n');
        put('.codex/local.log');
        assert.throws(validate, /AGENTS.md:1 missing/);
        put('AGENTS.md', 'line\r\n'.repeat(80));
        assert.throws(validate, /SKILL.md:1 missing/);
        for (const skill of PROJECT_SKILLS) put(skill);
        assert.equal(validate().length, 4);
        put('AGENTS.md', 'line\n'.repeat(81));
        assert.throws(validate, /exceeds 80 lines/);
        put('AGENTS.md', 'scripts/hooks');
        assert.throws(validate, /references removed/);
        put('AGENTS.md');
        put(PROJECT_SKILLS[0], 'scripts\\agent_stack_health.py');
        assert.throws(validate, /references removed/);
        put(PROJECT_SKILLS[0]);
        put('.agents/skills/extra/nested/SKILL.md');
        assert.throws(validate, /unexpected project skill/);
        put('.github/hooks/active.json');
        put('.github/prompts/verify.prompt.md');
        put('.github/skills/legacy/SKILL.md');
        put('.codex/config.toml');
        assert.throws(validate, /config.toml:1 retired/);
        assert.throws(validate, /active.json:1 retired/);
        assert.throws(validate, /verify\.prompt\.md:1 retired/);
        assert.throws(validate, /legacy\/SKILL\.md:1 retired/);
    } finally {
        fs.rmSync(root, { recursive: true, force: true });
    }
}

function selfTest(parser) {
    testActiveConfigs();
    const workflow = parseWorkflow(parser);
    // The fixture expresses the public CI contract independently of implementation internals.
    const fixture = structuredClone(workflow);
    validateWorkflow(fixture);
    const reject = (mutate, pattern) => {
        const copy = structuredClone(fixture);
        mutate(copy);
        assert.throws(() => validateWorkflow(copy), pattern);
    };
    reject(value => value.jobs['e2e-ci'].steps.push({ name: 'Duplicate coverage', run: RUST_WORKSPACE_COVERAGE_COMMAND }), /Local checks/);
    reject(value => { delete value.concurrency; }, /concurrency/);
    reject(value => { value.concurrency['cancel-in-progress'] = false; }, /concurrency/);
    reject(value => { value.concurrency.group = 'ci'; }, /concurrency/);
    reject(value => value.jobs['image-ci'].steps.find(step => step.name === 'Build frontend runtime image').with['cache-to'] = 'type=gha,mode=min', /cache-to drift/);
    reject(value => value.jobs['image-ci'].steps.find(step => step.name === 'Build backend runtime image').with['build-args'] = 'CARGO_BUILD_JOBS=1', /build-args drift/);
    reject(value => value.jobs['image-ci'].steps.find(step => step.name === 'Build backend runtime image').with.push = true, /must not push/);
    reject(value => value.jobs['image-ci'].steps.find(step => step.name === 'Smoke test built images').run = 'echo skipped', /missing required command/);
    reject(value => value.jobs['image-ci'].steps.splice(
        value.jobs['image-ci'].steps.findIndex(step => step.name === 'Set up Docker Buildx'), 1), /Set up Docker Buildx/);
    reject(value => value.jobs['image-ci'].steps.reverse(), /must precede/);
    reject(value => delete value.jobs['image-ci'], /E2E job and the image job/);
    reject(value => { value.jobs['image-ci'].needs = ['e2e-ci']; }, /skipped image job/);
    reject(value => value.jobs['image-ci'].steps.splice(1, 0, {
        name: 'Restore npm cache',
        uses: 'https://github.com/actions/cache/restore@v4',
        with: { path: '~/.npm', key: 'shared' },
    }), /must not read or write/);
    reject(value => value.jobs['image-ci'].steps.push({ name: 'Duplicate install', run: 'npm ci' }), /must not install host npm dependencies/);
    reject(value => value.jobs['e2e-ci'].steps.push({
        name: 'Build backend runtime image',
        uses: 'https://github.com/docker/build-push-action@v6',
        with: {},
    }), /镜像构建必须留在 image-ci job/);
    reject(value => value.jobs['e2e-ci'].steps.push({ name: 'Duplicate install', run: 'npm ci' }), /once/);
    reject(value => {
        const job = value.jobs['e2e-ci'];
        job.steps = job.steps.filter(step => step.name !== IMPORT_TRANSPORT_STEP);
    }, /Exactly one Check desktop import transport ownership step is required/);
    reject(value => {
        const steps = value.jobs['e2e-ci'].steps;
        const boundaryIndex = steps.findIndex(step => step.name === WEB_SERVICE_BOUNDARIES_STEP);
        const [boundary] = steps.splice(boundaryIndex, 1);
        const buildIndex = steps.findIndex(step => step.name === 'Build frontend');
        steps.splice(buildIndex + 1, 0, boundary);
    }, /Check web service boundaries must precede Build frontend/);
    reject(value => value.jobs['e2e-ci'].env.E2E_STRICT_CLEANUP = 'false', /E2E_STRICT_CLEANUP/);
    reject(value => value.jobs['e2e-ci'].if = 'false', /skipped/);
    reject(value => value.jobs['e2e-ci'].steps.find(step => step.name === 'Run deterministic E2E supervisor').if = 'false', /must not be skipped/);
    reject(value => value.jobs['e2e-ci'].steps.find(step => step.name === 'Run deterministic E2E supervisor')['continue-on-error'] = true, /failures/);
    reject(value => value.jobs['e2e-ci'].steps.find(step => step.name === 'Restore Cargo cache').with.path = 'target', /generated outputs/);
    reject(value => value.jobs['e2e-ci'].steps.find(step => step.name === 'Save Cargo cache').if = 'true', /Expected values/);
    reject(value => value.jobs['e2e-ci'].steps.find(step => step.name === 'Build frontend').run = 'echo skipped', /command drift/);
    reject(value => value.jobs['e2e-ci'].services.postgres.ports = ['5432:5432'], /No fixed/);
    reject(value => value.jobs['e2e-ci'].steps.reverse(), /must precede/);
    reject(value => value.jobs['e2e-ci'].steps.find(step => step.name === 'Restore Rust toolchain cache').with.key = 'floating', /key drift/);
    const local = fs.readFileSync(path.join(defaultRepoRoot, 'scripts', 'run_ci_local.ps1'), 'utf8');
    validateLocalCiScript(local);
    assert.throws(() => validateLocalCiScript(local.replace(RUST_WORKSPACE_COVERAGE_COMMAND, 'echo skipped')), /missing/);
    assert.throws(() => validateLocalCiScript(local.replace(LOCAL_FRONTEND_BUSINESS_DIFF_GUARD, '')), /missing/);
    const lock = JSON.parse(fs.readFileSync(path.join(defaultRepoRoot, 'src/web/package-lock.json'), 'utf8'));
    lock.packages['node_modules/js-yaml'].version = '0.0.0-fixture';
    assert.throws(() => loadLockedYaml(defaultRepoRoot, { lockData: lock }), /lock\/resolution mismatch/);
    console.log('PASS Gitea workflow checker self-tests');
}

function parseWorkflow(parser, repoRoot = defaultRepoRoot) {
    const workflowPath = path.join(repoRoot, '.gitea', 'workflows', 'ci.yml');
    let workflow;
    try {
        workflow = parser.load(fs.readFileSync(workflowPath, 'utf8'));
    } catch (error) {
        throw new Error(`Unable to parse .gitea/workflows/ci.yml: ${error.message}`);
    }
    return workflow;
}

function main(argv = process.argv.slice(2)) {
    const lockedYaml = loadLockedYaml();
    if (argv.includes('--self-test')) {
        selfTest(lockedYaml.parser);
        return;
    }
    const activeFiles = validateActiveConfigs();
    const result = validateWorkflow(parseWorkflow(lockedYaml.parser));
    validateLocalCiScript(fs.readFileSync(path.join(defaultRepoRoot, 'scripts', 'run_ci_local.ps1'), 'utf8'));
    const frontendTestScripts = validateFrontendTestScripts(JSON.parse(
        fs.readFileSync(path.join(defaultRepoRoot, 'src', 'web', 'package.json'), 'utf8'),
    ));
    console.log(JSON.stringify({
        status: 'passed',
        yaml_parser: {
            version: lockedYaml.version,
            package_json_path: path.relative(defaultRepoRoot, lockedYaml.packageJsonPath).replace(/\\/g, '/'),
        },
        active_configs: activeFiles,
        frontend_test_scripts: frontendTestScripts,
        ...result,
    }, null, 2));
}


if (process.argv[1] && path.resolve(process.argv[1]) === scriptPath) {
    try {
        main();
    } catch (error) {
        console.error(`FAIL ${error.message}`);
        process.exitCode = 1;
    }
}

export {
    activeConfigInventory,
    loadLockedYaml,
    validateActiveConfigs,
    validateFrontendTestScripts,
    validateImageBuild,
    validateLocalCiScript,
    validateRequiredE2e,
    validateWorkflow,
};
