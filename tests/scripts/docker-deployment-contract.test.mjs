import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

async function read(relativePath) {
  return readFile(resolve(root, relativePath), "utf8");
}

test("the production compose owns the complete Bill Analyser runtime", async () => {
  const [compose, dockerfile, nginx, prepare, prepareSh, verify, gitignore, serverLoginDoc] = await Promise.all([
    read("compose.yml"),
    read("Dockerfile"),
    read("deploy/nginx.conf"),
    read("scripts/prepare_docker_runtime.ps1"),
    read("scripts/prepare_docker_runtime.sh"),
    read("scripts/verify_docker_deployment.ps1"),
    read(".gitignore"),
    read("docs/operations/server-login-deployment.md"),
  ]);

  for (const service of ["postgres", "weaviate", "backend", "frontend"]) {
    assert.match(compose, new RegExp(`^  ${service}:$`, "m"));
  }

  assert.match(compose, /^name: bill_analyser$/m);
  assert.match(compose, /target: backend-runtime/);
  assert.match(compose, /target: frontend-runtime/);
  assert.match(compose, /\.runtime\/docker\/backend\.env/);
  assert.match(compose, /\.runtime\/docker\/postgres\.env/);
  const postgresService = compose.match(/^  postgres:\r?\n[\s\S]*?(?=^  weaviate:)/m)?.[0] || "";
  const weaviateService = compose.match(/^  weaviate:\r?\n[\s\S]*?(?=^  backend:)/m)?.[0] || "";
  const backendService = compose.match(/^  backend:\r?\n[\s\S]*?(?=^  frontend:)/m)?.[0] || "";
  const frontendService = compose.match(/^  frontend:\r?\n[\s\S]*?(?=^volumes:)/m)?.[0] || "";
  assert.match(postgresService, /^    mem_limit: 2g$/m);
  assert.match(postgresService, /^    memswap_limit: 3g$/m);
  assert.match(weaviateService, /^    mem_limit: 1g$/m);
  assert.match(weaviateService, /^    memswap_limit: 1536m$/m);
  assert.match(backendService, /^    mem_limit: 1g$/m);
  assert.match(backendService, /^    memswap_limit: 1536m$/m);
  assert.match(frontendService, /^    mem_limit: 256m$/m);
  assert.match(frontendService, /^    memswap_limit: 512m$/m);
  assert.match(postgresService, /\.runtime\/docker\/postgres\.env/);
  assert.doesNotMatch(postgresService, /backend\.env/);
  assert.doesNotMatch(postgresService, /^    ports:/m);
  assert.doesNotMatch(weaviateService, /^    ports:/m);
  assert.match(backendService, /\.runtime\/docker\/backend\.env/);
  assert.match(backendService, /dns:\r?\n\s+- 100\.100\.100\.100/);
  assert.match(backendService, /dns:\r?\n\s+- 100\.100\.100\.100\r?\n\s+- 223\.5\.5\.5/);
  assert.doesNotMatch(backendService, /postgres\.env/);
  assert.match(compose, /condition: service_healthy/g);
  assert.match(compose, /BILL_ANALYSER_HTTP_BIND: 0\.0\.0\.0:5000/);
  assert.doesNotMatch(compose, /BILL_ANALYSER_POSTGRES_URL:/);
  assert.match(compose, /127\.0\.0\.1:\$\{BILL_ANALYSER_WEB_PORT:-18082\}:8080/);
  assert.match(compose, /\.\/data:\/app\/data/);
  assert.match(compose, /\.\/backup:\/app\/backup/);
  assert.doesNotMatch(compose, /(?:^|\s)-\s*["']?\$\{?BILL_ANALYSER_BACKEND_PORT/);

  assert.match(dockerfile, /^FROM rust:1\.89-bookworm AS backend-builder$/m);
  assert.match(dockerfile, /^FROM node:24-alpine AS frontend-builder$/m);
  assert.match(dockerfile, /^FROM debian:bookworm-slim AS backend-runtime$/m);
  assert.match(dockerfile, /^FROM nginx:1\.28-alpine AS frontend-runtime$/m);
  // 依赖层只喂各 crate 的 manifest + 桩源码，缓存键不含业务源码，改业务源码时该层仍可命中。
  assert.match(dockerfile, /^COPY src\/backend\/core\/Cargo\.toml src\/backend\/core\/$/m);
  assert.match(dockerfile, /for crate in core db http parsers sqlx-postgres-facade; do : > "src\/backend\/\$crate\/lib\.rs"; done/);
  assert.match(dockerfile, /echo 'fn main\(\) \{\}' > src\/backend\/http\/bin\/bill_http_server\.rs/);
  // 真实源码层必须先 touch 再单次构建两个 bin：COPY 保留源文件 mtime，源码可能比依赖层的桩产物
  // 更旧，cargo 会据此误判「无需重编」并让 workspace crate 使用桩版本。
  assert.match(dockerfile, /^RUN find src\/backend -type f -exec touch \{\} \+/m);
  // 两个 bin 必须在同一次 cargo 调用里构建：拆成两条 `cargo build -p ...` 会各做一次 feature
  // 解析，把共享依赖重复编译一遍；也不能改用 `--bins`（工作区共 4 个 bin，只发布这两个）。
  assert.match(dockerfile, /^\s+&& cargo build --locked --release --bin bill_http_server --bin bill_cluster_control$/m);
  assert.doesNotMatch(dockerfile, /-p bill-analyser-(?:http|db) --bin/);
  assert.doesNotMatch(dockerfile, /cargo build[^\n]*--bins/);
  // 镜像构建上下文不得包含测试源码：COPY tests/ 会让任何测试或夹具改动使随后的 release
  // cargo 构建层全部失效（冷编译），而测试源码对镜像产物没有任何贡献。
  assert.doesNotMatch(dockerfile, /^COPY\s+tests\//m);
  assert.match(dockerfile, /tesseract-ocr-chi-sim/);
  assert.match(dockerfile, /rapidocr==3\.9\.2/);
  assert.match(dockerfile, /PP-OCRv6 small \(ONNX Runtime\)/);

  assert.match(nginx, /listen 8080/);
  assert.match(
    nginx,
    /upstream bill_analyser_backend \{[\s\S]*?zone bill_analyser_backend 64k;[\s\S]*?resolver 127\.0\.0\.11 valid=10s ipv6=off;[\s\S]*?resolver_timeout 5s;[\s\S]*?server backend:5000 resolve;[\s\S]*?\}/
  );
  assert.match(nginx, /proxy_pass http:\/\/bill_analyser_backend;/);
  assert.match(nginx, /location = \/healthz/);
  assert.match(nginx, /location = \/desktop/);
  assert.match(nginx, /location = \/mobile/);

  assert.match(prepare, /control-credential\.json|server\.json|JWT_SECRET_KEY/);
  assert.match(prepare, /bill-analyser-postgres/);
  assert.match(prepare, /BILL_ANALYSER_POSTGRES_URL/);
  assert.match(prepare, /postgres:5432/);
  assert.match(prepare, /RandomNumberGenerator/);
  assert.doesNotMatch(prepare, /bill_analyser_dev/);
  assert.match(prepare, /backend\.env/);
  assert.match(prepare, /postgres\.env/);
  assert.match(prepare, /BILL_ANALYSER_LLM_BASE_URL_ALLOWLIST/);
  assert.match(prepare, /SetAccessRuleProtection/);
  assert.match(prepare, /DirectorySecurity/);
  assert.doesNotMatch(prepare, /Write-(?:Host|Output).*secret/i);

  assert.match(verify, /docker compose/);
  assert.match(verify, /api\/health\/ready/);
  assert.match(verify, /\$PublicUrl/);
  assert.match(verify, /\$RequiredLlmOrigin/);
  assert.match(verify, /\$TailscaleServiceName/);
  assert.match(verify, /BILL_ANALYSER_AUTH_JWT_SECRET/);
  assert.match(verify, /POSTGRES_PASSWORD/);
  assert.match(verify, /rapidocr_adapter\.py --check/);
  assert.match(verify, /bundled_ocr/);
  assert.match(verify, /BILL_ANALYSER_LLM_BASE_URL_ALLOWLIST/);
  assert.match(verify, /getent hosts/);
  assert.match(verify, /www\.boc\.cn/);
  assert.match(verify, /www\.ecb\.europa\.eu/);
  assert.match(verify, /public_exchange_dns/);

  // Guard against hardcoding concrete Tailnet hosts, private service names, or local user paths in deployment files.
  const privateLeakPattern = /(?:https?:\/\/)?[a-z0-9-]+\.[a-z0-9-]+\.ts\.net\b|C:[\\/]+Users[\\/]/i;
  for (const [label, content] of [
    ["compose.yml", compose],
    ["scripts/prepare_docker_runtime.ps1", prepare],
    ["scripts/prepare_docker_runtime.sh", prepareSh],
    ["scripts/verify_docker_deployment.ps1", verify],
    ["docs/operations/server-login-deployment.md", serverLoginDoc],
  ]) {
    assert.doesNotMatch(content, privateLeakPattern, `${label} must not hardcode private deployment hosts`);
  }

  assert.match(gitignore, /^\.runtime\/$/m);
});
