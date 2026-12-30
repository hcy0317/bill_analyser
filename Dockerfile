# syntax=docker/dockerfile:1.7

FROM rust:1.89-bookworm AS backend-builder

WORKDIR /build
ARG CARGO_BUILD_JOBS=1
COPY Cargo.toml Cargo.lock LICENSE ./
COPY src/backend/core/Cargo.toml src/backend/core/
COPY src/backend/db/Cargo.toml src/backend/db/
COPY src/backend/http/Cargo.toml src/backend/http/
COPY src/backend/parsers/Cargo.toml src/backend/parsers/
COPY src/backend/sqlx-postgres-facade/Cargo.toml src/backend/sqlx-postgres-facade/
# 依赖层：只喂 manifest + 桩源码，先把第三方依赖编译一次。该层的缓存键只由 Cargo.toml、
# Cargo.lock 与下面这段脚本决定，因此改业务源码不会让它失效（本地 daemon 与 CI 的 layer cache 都能命中）。
# 桩必须覆盖被选中的两个 bin 及其依赖到的 lib（lib 路径都是 crate 根的 lib.rs），
# 否则 cargo 会因为找不到 target 直接报错。
RUN set -eux; \
    for crate in core db http parsers sqlx-postgres-facade; do : > "src/backend/$crate/lib.rs"; done; \
    mkdir -p src/backend/http/bin src/backend/db/bin; \
    echo 'fn main() {}' > src/backend/http/bin/bill_http_server.rs; \
    echo 'fn main() {}' > src/backend/db/bin/bill_cluster_control.rs; \
    cargo build --locked --release --bin bill_http_server --bin bill_cluster_control

# 镜像不拷 tests/：测试源码对镜像产物没有贡献，一旦进入构建上下文，任何测试或夹具改动都会
# 改变层摘要并打穿后面的 cargo 层（production 代码也不再 include!/#[path] 依赖 tests/）。
COPY src/backend ./src/backend
COPY src/contracts ./src/contracts
# 真实源码层：复用上面的依赖产物，只重编 5 个 workspace crate 并链接。
# `touch` 不能省：Docker COPY 保留源文件 mtime，仓库里的源码可能比依赖层的桩产物更旧，
# cargo 会据此判定无需重编，于是 db/http 拿到的是桩版 workspace crate（实测报大量
# `cannot find function ... in crate sqlx`）。touch 后这些 crate 才会真正重编。
# 必须是单次调用：原来的两条 `cargo build -p ...` 各自做一次 feature 解析，会让共享依赖
# （core/parsers/db/sqlx-postgres-facade/calamine/csv...）被重复编译一遍。
# 注意不能用 --bins：工作区共 4 个 bin，只发布这里两个。
RUN find src/backend -type f -exec touch {} + \
    && cargo build --locked --release --bin bill_http_server --bin bill_cluster_control

FROM node:24-alpine AS frontend-builder

WORKDIR /build/src/web
COPY src/web/package.json src/web/package-lock.json ./
RUN npm ci
COPY src/web ./
COPY src/contracts /build/src/contracts
RUN npm run build

FROM debian:bookworm-slim AS backend-runtime

COPY deploy/ocr/requirements.txt /tmp/bill-analyser-ocr-requirements.txt

RUN apt-get update \
    && apt-get install --yes --no-install-recommends \
        ca-certificates \
        curl \
        python3 \
        python3-venv \
        tesseract-ocr \
        tesseract-ocr-chi-sim \
    && python3 -m venv /opt/bill-analyser-ocr \
    && /opt/bill-analyser-ocr/bin/pip install --no-cache-dir -r /tmp/bill-analyser-ocr-requirements.txt \
    && /opt/bill-analyser-ocr/bin/pip download --no-deps --dest /tmp/bill-analyser-ocr-wheel rapidocr==3.9.2 \
    && echo "04d6b8d151f823d930bd91910555f57bea897c0c44fa6794267b94cf9c1ef9a0  /tmp/bill-analyser-ocr-wheel/rapidocr-3.9.2-py3-none-any.whl" | sha256sum --check --strict \
    && /opt/bill-analyser-ocr/bin/pip install --no-cache-dir --no-deps /tmp/bill-analyser-ocr-wheel/rapidocr-3.9.2-py3-none-any.whl \
    && /opt/bill-analyser-ocr/bin/rapidocr check \
    && rm -f /tmp/bill-analyser-ocr-requirements.txt \
    && rm -rf /tmp/bill-analyser-ocr-wheel \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --create-home --home-dir /app bill-analyser \
    && install -d -o bill-analyser -g bill-analyser /app/data /app/backup

WORKDIR /app
COPY --from=backend-builder /build/target/release/bill_http_server /usr/local/bin/bill_http_server
COPY --from=backend-builder /build/target/release/bill_cluster_control /usr/local/bin/bill_cluster_control
COPY deploy/ocr/rapidocr_adapter.py /opt/bill-analyser-ocr/rapidocr_adapter.py
COPY deploy/ocr/NOTICE.md /usr/share/doc/bill-analyser-ocr/NOTICE.md

RUN chmod 0555 /opt/bill-analyser-ocr/rapidocr_adapter.py \
    && /opt/bill-analyser-ocr/bin/python /opt/bill-analyser-ocr/rapidocr_adapter.py --check

ENV BILL_ANALYSER_RUST_OCR_LOCAL_JSON_COMMAND=/opt/bill-analyser-ocr/bin/python \
    BILL_ANALYSER_RUST_OCR_LOCAL_JSON_COMMAND_ARGS="/opt/bill-analyser-ocr/rapidocr_adapter.py;{input};{mime}" \
    BILL_ANALYSER_RUST_OCR_LOCAL_JSON_INPUT_MODE=file \
    BILL_ANALYSER_RUST_OCR_LOCAL_JSON_TIMEOUT_MS=45000 \
    BILL_ANALYSER_RUST_OCR_LOCAL_JSON_BUNDLED=1 \
    BILL_ANALYSER_RUST_OCR_LOCAL_JSON_DISPLAY_NAME=RapidOCR \
    BILL_ANALYSER_RUST_OCR_LOCAL_JSON_MODEL="PP-OCRv6 small (ONNX Runtime)" \
    OMP_NUM_THREADS=2 \
    OPENBLAS_NUM_THREADS=2

USER bill-analyser
EXPOSE 5000
ENTRYPOINT ["/usr/local/bin/bill_http_server"]

FROM nginx:1.28-alpine AS frontend-runtime

COPY deploy/nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=frontend-builder /build/src/web/dist /usr/share/nginx/html

EXPOSE 8080
