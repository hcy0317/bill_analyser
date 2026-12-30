<div align="center">

**English** | [简体中文](./README.zh-CN.md)

<img src="./docs/assets/readme-banner.jpg" alt="Bill Analyser Banner" width="100%" />

# Bill Analyser

**Self-Hosted Full-Stack Personal & Household Finance Analytics Platform**

Pure **Rust Axum** HTTP runtime (`unsafe_code = "forbid"`) · **PostgreSQL 16** ledger with integer minor-unit precision · **Weaviate** derived vector learning · **18 dedicated statement parsers** · **Vue 3** dual-interface Desktop + Mobile PWA · **Electron** thin desktop shell

![Rust](https://img.shields.io/badge/Rust-Axum%200.7%20%C2%B7%20Tokio-DEA584?style=flat-square&logo=rust&logoColor=white) ![PostgreSQL](https://img.shields.io/badge/PostgreSQL-16%20%C2%B7%2055%20Migrations-4169E1?style=flat-square&logo=postgresql&logoColor=white) ![Weaviate](https://img.shields.io/badge/Weaviate-1.37%20Vector%20Recall-00D1A0?style=flat-square) ![Vue 3](https://img.shields.io/badge/Vue-3.5%20%C2%B7%20Vuetify%20%2B%20Framework7-42B883?style=flat-square&logo=vue.js&logoColor=white) ![Electron](https://img.shields.io/badge/Desktop-Electron%2044%20Thin%20Shell-47848F?style=flat-square&logo=electron&logoColor=white) ![i18n](https://img.shields.io/badge/i18n-15%20Languages-8B5CF6?style=flat-square) [![License: MITNC-1.0](https://img.shields.io/badge/License-MITNC--1.0-f59e0b?style=flat-square)](./LICENSE)

[Architecture](#architecture) · [Statement Parsers](#supported-statement-parsers) · [AI / OCR / Learning](#ai-ocr-vector-learning--rules) · [Quick Start](#quick-start) · [Development & Testing](#development--testing)

</div>

---

## Why Bill Analyser

Managing personal and family finances across e-wallets, debit cards, credit cards, investments, and paper receipts typically fragments data across incompatible CSV/PDF/EML exports. **Bill Analyser** unifies ingestion, intelligent deduplication, transfer-path reconciliation, budgeting, investment analytics, anomaly detection, and AI-assisted categorization inside one self-hosted stack—while enforcing **integer minor-unit accounting** end-to-end across PostgreSQL, Rust core logic, HTTP DTOs, and Vue 3 clients.

| Capability | Engineering Implementation |
| :--- | :--- |
| **Exact Monetary Precision** | Integer minor units (cents) across PostgreSQL, Rust `core`, HTTP DTOs, and frontend models; decimal conversion strictly at I/O boundaries |
| **18 Dedicated Parsers + OCR** | Native decoders for major Chinese wallets, 7 debit banks, 6 credit cards, generic CSV/Excel/HTML tables, plus RapidOCR / Tesseract / LLM Vision |
| **3-Stage Safe Import** | Optimistic-lock preview session (CAS) → exact / same-batch / cross-source / split / multi-hop transfer dedup & matching → atomic ledger commit with audit receipts |
| **Self-Learning Recall** | PostgreSQL authoritative samples synced via vector outbox to 4 per-user isolated Weaviate collections (`96-dim` vectors) for automatic rule suggestions |
| **Dual-Form Web/PWA + Desktop** | Desktop **Vuetify 3** + Mobile **Framework7 8** sharing `views/base/`, 15 interface languages, plus Windows x64 Electron thin client |
| **Enterprise-Grade Auth & Ops** | JWT + Refresh, WebAuthn Passkeys, TOTP 2FA + recovery codes, OAuth2, Tailscale OIDC/proxy auth, Step-up verification, Fernet encrypted backups, cluster write-guard |

---

## Architecture

```mermaid
flowchart TB
  subgraph Clients["Clients (15 Languages)"]
    DesktopWeb["Desktop Web / PWA<br/>Vue 3.5 + Vuetify 3 + ECharts 6"]
    MobileWeb["Mobile Web / PWA<br/>Vue 3.5 + Framework7 8 + Leaflet"]
    ElectronApp["Windows x64 Thin Desktop<br/>Electron 44 (UI Shell Only)"]
  end

  Nginx["Nginx 1.28 Alpine<br/>Static SPA + /api/* Reverse Proxy"] --> HTTP["bill_http_server (Rust Axum)<br/>295 REST /api/* Endpoints · Auth · Write-Guard"]
  DesktopWeb --> Nginx
  MobileWeb --> Nginx
  ElectronApp --> Nginx

  subgraph RustWorkspace["Rust Workspace (5 Crates · unsafe_code = forbid)"]
    HTTP --> Core["core<br/>Import Pipeline · Smart Dedup · Matching<br/>Rules AST · Budgets · Investment · Anomalies"]
    HTTP --> Parsers["parsers<br/>18 Dedicated Parsers · PDF / XLS / EML / CSV"]
    HTTP --> DB["db + sqlx-postgres-facade<br/>Repositories · 55 Migrations · Vector Outbox"]
  end

  DB <--> PG[("PostgreSQL 16<br/>Authoritative Ledger")]
  HTTP <--> Weaviate[("Weaviate 1.37<br/>Per-User Derived Vector Index")]
  HTTP -.-> OCR["OCR Pipeline<br/>RapidOCR 3.9 / Tesseract / LLM Vision"]
  HTTP -.-> LLM["Multi-Provider LLM<br/>OpenAI · Claude · DeepSeek · Qwen · Ollama ..."]
```

### Three-Stage Safe Import Pipeline

```mermaid
flowchart LR
  Files["CSV / XLS(X) / PDF / EML / Receipts"] --> Parse["Stage 1: Parse & Preview Session<br/>Encoding Auto-Detect · Row Version CAS"]
  Parse --> Match["Stage 2: Smart Dedup & Reconciliation<br/>Exact · Cross-Source · Splits · Transfer Paths"]
  Match --> Enrich["Stage 2.5: Rule AST + Weaviate Recall + LLM<br/>Category & Account Auto-Tagging"]
  Enrich --> Commit["Stage 3: Human Confirm & Atomic Commit<br/>Ledger Write · Audit Receipt · Outbox Sync"]
```

---

## Supported Statement Parsers

Registered in `src/backend/parsers/dedicated/registry.rs` (18 dedicated parsers + generic tabular fallback + receipt OCR):

| Category | Count | Supported Sources | Extensions |
| :--- | :---: | :--- | :--- |
| **E-Wallets & Platforms** | 5 | WeChat Pay (`wechat`), Alipay (`alipay`), QQ Wallet (`qq`), JD Finance (`jd_finance`), Meituan (`meituan`) | `.csv`, `.xlsx`, `.xls`, `.txt` |
| **Debit Cards & Banks** | 7 | ICBC (`icbc`), CMBC (`cmbc`), ABC (`abc`), CCB (`ccb`), CIB (`cib`), BOC (`boc`), CMB Debit (`cmb_debit`) | `.csv`, `.xlsx`, `.xls`, `.pdf`, `.txt` |
| **Credit Cards** | 6 | CIB (`cib_credit`), CCB (`ccb_credit`), PSBC (`psbc_credit`), SPDB (`spdb_credit`), BOC (`boc_credit`), BOCOM (`bocom_credit`) | `.csv`, `.xlsx`, `.xls`, `.pdf`, `.html`, `.eml`, `.txt` |
| **Generic & Images** | 2 | Generic tabular auto-detector (`generic`) + Payment Screenshot / Receipt OCR | `.csv`, `.xlsx`, `.xls`, `.html`, images |

---

## Analytics, Visualization & Financial Modules

- **Multi-Dimensional Charts (ECharts 6 + Leaflet)**: Category breakdowns, monthly trends, net-worth & account balance curves, account-to-category Sankey flows, multi-axis radar charts, transaction calendar (Gregorian / Chinese Lunar / Persian), and geographic transaction maps.
- **Budgets & Forecasting**: Multi-currency budgets, cycle tracking, polar history comparisons, forecasting, and exports (`/api/budgets/*`).
- **Investment Account Groups**: Contributions, redemptions, internal transfers, fee deductions, realized/period/open return evidence, and native multi-currency cash flows.
- **Anomaly Insights**: High-value outlier detection relative to category means, duplicate charge alerts, and sudden category spending spikes.
- **Recurring Templates & Occurrence Matching**: Automatic recurring bill detection (`/api/recurring/suggestions/*`) and schedule-occurrence binding.
- **Multi-Currency Exchange Rates**: Built-in fetchers for Bank of China (`boc_cn`), China Merchants Bank (`cmb_cn`), European Central Bank (`ecb`), Reserve Bank of Australia (`rba`), plus custom overrides.
- **Starter Presets**: Built-in `standard_daily_v1` bootstrap template (9 accounts, 89 categories, 35 category rules, 9 account rules) with partitioned JSON export/import.

---

## AI, OCR, Vector Learning & Rules

- **Boolean AST Rule Engine**: Separate category and account rule sets supporting `AND` / `OR` / `NOT` expressions, regex toggles, priority ordering, transaction-type filters, live single-rule testing, and batch reclassification.
- **Weaviate Derived Vector Recall**: Four `userId`-isolated collections (`ImportLearningSample`, `ImportLearningSuggestionVector`, `CounterpartyFeature`, `DescriptionFeature`) continuously learn from manual corrections and propose one-click rule candidates.
- **Multi-Provider LLM Classification**: Supports OpenAI, Anthropic Claude, DeepSeek, Qwen, SiliconFlow, Zhipu GLM, Ollama, xAI, Google Gemini, OpenRouter, Azure OpenAI, and OpenAI-compatible gateways (`auto` / `responses` / `chat_completions`), reasoning effort controls, custom prompt templates, outbound URL allowlist (`BILL_ANALYSER_LLM_BASE_URL_ALLOWLIST`), and recursive secret redaction.
- **Multi-Engine Receipt OCR**: Bundled RapidOCR 3.9.2 (`PP-OCRv6 small` ONNX Runtime) and Tesseract (`chi_sim+eng`) inside the backend container, plus `llm_vision` and `remote_http_ocr` adapters.

---

## Quick Start

### Option 1: Docker Compose (Recommended)

Starts **PostgreSQL 16**, **Weaviate 1.37**, **Rust Backend (with RapidOCR + Tesseract)**, and **Nginx 1.28 Frontend** in one stack:

```bash
git clone https://github.com/hcy0317/bill_analyser.git
cd bill_analyser

# Configure environment variables (set strong JWT & DB secrets before production use)
cp .env.example .env

# Build and launch full stack
docker compose up -d --build
```

Access the Web UI via the port configured in `compose.yml` / `.env` (default Nginx frontend proxy).

### Option 2: Local Development

```bash
# 1. Start PostgreSQL 16 + Weaviate locally
docker compose -f docker-compose.postgres.yml up -d

# 2. Run Rust HTTP server (requires Rust toolchain)
cargo run --bin bill_http_server

# 3. Run Vue 3 frontend dev server (requires Node.js + npm/pnpm)
cd src/web && npm install && npm run dev
```

<details>
<summary><strong>Repository Structure</strong></summary>

```text
bill_analyser/
├── Cargo.toml / Cargo.lock           # Rust workspace (5 crates)
├── Dockerfile                        # Multi-stage backend-runtime (RapidOCR+Tesseract) & frontend-runtime (Nginx 1.28)
├── compose.yml                       # Full production Docker Compose stack
├── docker-compose.postgres.yml       # Local dev dependencies (PostgreSQL + Weaviate)
├── .env.example                      # Environment variable template
├── src/
│   ├── backend/
│   │   ├── parsers/                  # 18 dedicated parsers + PDF/XLS/XLSX/EML/CSV decoders
│   │   ├── core/                     # Import pipeline, dedup, matching, rules, budgets, investment, anomalies, AI/OCR
│   │   ├── db/                       # PostgreSQL repositories, 55 migrations, vector outbox, cluster control
│   │   ├── http/                     # Axum HTTP server (295 routes) + Weaviate sync client
│   │   └── sqlx-postgres-facade/     # SQLx PostgreSQL facade crate
│   ├── contracts/                    # Shared frontend/backend API contracts
│   ├── web/                          # Vue 3 + TypeScript + Vite dual-form Web/PWA + Playwright E2E
│   └── desktop/                      # Electron 44 thin desktop client (Windows x64)
├── deploy/                           # Nginx configs & RapidOCR adapter
├── starter-settings/                 # Bootstrap account/category/rule JSON presets
├── scripts/                          # Docker checks, route/doc guards & local CI scripts
├── tests/                            # Integration tests, frontend unit tests & fixtures
└── docs/                             # Architecture overview, backend map & disaster recovery guides
```

</details>

---

## Development & Testing

```bash
# Rust formatting, lints & full workspace coverage (includes all Rust tests)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo llvm-cov --workspace --lcov --output-path workspace.lcov --fail-under-lines 35

# Frontend typecheck, lint & unit tests
npm --prefix src/web run lint:ci && npm --prefix src/web run test:coverage
```

- Architecture & documentation map: [docs/PROJECT_OVERVIEW.md](docs/PROJECT_OVERVIEW.md) · [docs/backend-map.md](docs/backend-map.md) · [docs/GOVERNANCE.md](docs/GOVERNANCE.md)
- Development, deployment & CI gates: [docs/operations/deployment-and-dev.md](docs/operations/deployment-and-dev.md) · [docs/testing/testing-and-ci-gates.md](docs/testing/testing-and-ci-gates.md) · [docs/AI_WORKFLOW.md](docs/AI_WORKFLOW.md) · [AGENTS.md](AGENTS.md)
- Local full quality gate wrapper: `scripts/run_ci_local.ps1`

---

## Acknowledgements

- **[ezBookkeeping](https://github.com/mayswind/ezbookkeeping)** (`mayswind`, MIT License) — Primary design and architectural reference for the Vue 3 dual-form web frontend (Vuetify 3 desktop / Framework7 mobile shell, layouts, themes, and 15-language i18n foundation).
- **Core Open-Source Stack** — Built on **[Rust](https://www.rust-lang.org/)**, **[Axum](https://github.com/tokio-rs/axum)**, **[Tokio](https://tokio.rs/)**, **[PostgreSQL](https://www.postgresql.org/)**, **[Weaviate](https://weaviate.io/)**, **[Vue 3](https://vuejs.org/)**, **[Vuetify 3](https://vuetifyjs.com/)**, **[Framework7](https://framework7.io/)**, **[ECharts](https://echarts.apache.org/)**, **[Leaflet](https://leafletjs.com/)**, **[Electron](https://www.electronjs.org/)**, **[RapidOCR](https://github.com/RapidAI/RapidOCR)** (PP-OCRv6 ONNX), **[Tesseract OCR](https://github.com/tesseract-ocr/tesseract)**, **[calamine](https://github.com/tafia/calamine)**, and **[lopdf](https://github.com/J-F-Liu/lopdf)**.
- **[DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness)** — Agentic engineering and verification workflow support.

---

## License

This project is licensed under the **MIT + NO CLAUDE License (MITNC-1.0)** (`LicenseRef-MITNC-1.0`) — see the full legal text in [`./LICENSE`](./LICENSE).

| Scope | Terms Summary |
| :--- | :--- |
| **Everyone Else (Personal, Academic, Self-Hosted & Commercial)** | Full MIT-style freedoms: free to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Work, subject to notice and Section 2 flow-down. |
| **Excluded Party (Section 2)** | All rights are reserved against **Anthropic, PBC** and its affiliates, crawlers/scrapers, training pipelines, and Claude-related model products, including an express **Text and Data Mining (TDM)** opt-out. |
| **Upstream Reference Portions** | Frontend portions adapted from [ezBookkeeping](https://github.com/mayswind/ezbookkeeping) retain their original MIT License notice (`Copyright (c) mayswind`) preserved in [`./LICENSE`](./LICENSE). |
