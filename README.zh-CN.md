<div align="center">

[English](./README.md) | **简体中文**

<img src="./docs/assets/readme-banner.jpg" alt="Bill Analyser Banner" width="100%" />

# Bill Analyser

**全栈自托管个人与家庭智能账单分析与财务管理平台**

纯 **Rust Axum** 单一运行时（`unsafe_code = "forbid"`）· **PostgreSQL 16** 整数分精度账本 · **Weaviate** 派生向量自学习 · **18 个专用账单解析器** · **Vue 3** 桌面/移动双端 Web/PWA · **Electron** 轻量桌面壳

![Rust](https://img.shields.io/badge/Rust-Axum%200.7%20%C2%B7%20Tokio-DEA584?style=flat-square&logo=rust&logoColor=white) ![PostgreSQL](https://img.shields.io/badge/PostgreSQL-16%20%C2%B7%2055%20Migrations-4169E1?style=flat-square&logo=postgresql&logoColor=white) ![Weaviate](https://img.shields.io/badge/Weaviate-1.37%20%E5%90%91%E9%87%8F%E5%8F%AC%E5%9B%9E-00D1A0?style=flat-square) ![Vue 3](https://img.shields.io/badge/Vue-3.5%20%C2%B7%20Vuetify%20%2B%20Framework7-42B883?style=flat-square&logo=vue.js&logoColor=white) ![Electron](https://img.shields.io/badge/Desktop-Electron%2044%20%E8%96%84%E5%AE%A2%E6%88%B7%E7%AB%AF-47848F?style=flat-square&logo=electron&logoColor=white) ![i18n](https://img.shields.io/badge/i18n-15%20%E7%A7%8D%E8%AF%AD%E8%A8%80-8B5CF6?style=flat-square) [![License: MITNC-1.0](https://img.shields.io/badge/License-MITNC--1.0-f59e0b?style=flat-square)](./LICENSE)

[系统架构](#系统架构) · [支持账单解析器](#支持账单解析器) · [AI / OCR / 向量自学习](#aiocr向量自学习与规则引擎) · [快速开始](#快速开始) · [开发与测试](#开发与测试)

</div>

---

## 核心亮点

个人与家庭账单通常分散在微信、支付宝、多家借记卡、信用卡、投资账户与纸质小票中，格式杂乱且跨平台对账极易重复记账。**Bill Analyser** 将多源账单解析、智能去重、跨账户转账配对、多币种预算、投资收益分析、异常消费洞察与 AI/向量自学习分类整合为一套可完全私有部署的财务底座，并全链路贯彻**整数分（minor units）财务精度不变式**。

| 维度 | 工程实现 |
| :--- | :--- |
| **财务级精度保障** | PostgreSQL、Rust `core`、HTTP DTO 与前端 API 模型统一采用**整数分**计算，仅在输入/展示边界做元分转换 |
| **18 个专用解析器 + OCR** | 覆盖 5 大电子钱包、7 家借记卡银行、6 家信用卡账单、通用表格兜底，以及 RapidOCR / Tesseract / 多模态视觉识别 |
| **三阶段安全导入主链** | 临时预览会话（行版本 CAS 乐观锁）→ 精确/同批/跨源/拆单/多跳转账去重与配对 → 人工复核后原子入账并生成审计回执 |
| **Weaviate 向量自学习** | PostgreSQL 持有权威样本，通过 Outbox 同步至 4 个按 `userId` 隔离的 Weaviate 集合（96 维特征），自动归纳规则建议 |
| **双端自适应 + 15 语言** | 桌面端 **Vuetify 3** + 移动端 **Framework7 8** 共享 `views/base/` 业务逻辑，内置 15 种界面语言及 Windows x64 Electron 薄客户端 |
| **企业级安全与运维** | JWT + Refresh、WebAuthn Passkeys、TOTP 2FA 与恢复码、OAuth2、Tailscale OIDC/代理登录、敏感操作二次校验、Fernet 加密备份、集群写保护 |

---

## 系统架构

```mermaid
flowchart TB
  subgraph Clients["多端交互层（15 种语言）"]
    DesktopWeb["桌面 Web / PWA<br/>Vue 3.5 + Vuetify 3 + ECharts 6"]
    MobileWeb["移动 Web / PWA<br/>Vue 3.5 + Framework7 8 + Leaflet"]
    ElectronApp["Windows x64 桌面壳<br/>Electron 44（纯呈现薄客户端）"]
  end

  Nginx["Nginx 1.28 Alpine<br/>静态 SPA + /api/* 反向代理"] --> HTTP["bill_http_server (Rust Axum)<br/>295 条 REST /api/* 路由 · 鉴权 · 写保护"]
  DesktopWeb --> Nginx
  MobileWeb --> Nginx
  ElectronApp --> Nginx

  subgraph RustWorkspace["Rust Workspace（5 Crates · unsafe_code = forbid）"]
    HTTP --> Core["core 领域内核<br/>导入主链 · 智能去重 · 转账配对<br/>AST 规则 · 预算 · 投资 · 异常洞察"]
    HTTP --> Parsers["parsers 解析引擎<br/>18 专用解析器 · PDF / XLS / EML / CSV"]
    HTTP --> DB["db + sqlx-postgres-facade<br/>持久化仓储 · 55 迁移 · Vector Outbox"]
  end

  DB <--> PG[("PostgreSQL 16<br/>唯一权威业务账本")]
  HTTP <--> Weaviate[("Weaviate 1.37<br/>按用户隔离的派生向量索引")]
  HTTP -.-> OCR["多引擎 OCR<br/>RapidOCR 3.9 / Tesseract / LLM Vision"]
  HTTP -.-> LLM["多模型 LLM 网关<br/>OpenAI · Claude · DeepSeek · Qwen · Ollama ..."]
```

### 三阶段安全导入与智能对账流水线

```mermaid
flowchart LR
  Files["CSV / XLS(X) / PDF / EML / 票据截图"] --> Parse["阶段 1：解析与预览会话<br/>自动编码检测 · 行版本 CAS 乐观锁"]
  Parse --> Match["阶段 2：智能去重与对账配对<br/>精确/跨源去重 · 拆单 · 多跳转账路径"]
  Match --> Enrich["阶段 2.5：AST 规则 + 向量召回 + LLM<br/>分类与账户自动归属建议"]
  Enrich --> Commit["阶段 3：人工复核与原子入账<br/>正式写账 · 写入回执 · Outbox 向量同步"]
```

---

## 支持账单解析器

注册于 `src/backend/parsers/dedicated/registry.rs`，内置 **18 个专用解析器**、通用表格自动解码与票据 OCR：

| 分类 | 数量 | 支持来源（解析器 ID） | 支持格式 |
| :--- | :---: | :--- | :--- |
| **电子钱包 / 消费平台** | 5 | 微信支付（`wechat`）、支付宝（`alipay`）、QQ 钱包（`qq`）、京东金融（`jd_finance`）、美团（`meituan`） | `.csv`, `.xlsx`, `.xls`, `.txt` |
| **借记卡 / 银行流水** | 7 | 工商银行（`icbc`）、民生银行（`cmbc`）、农业银行（`abc`）、建设银行（`ccb`）、兴业银行（`cib`）、中国银行（`boc`）、招商银行（`cmb_debit`） | `.csv`, `.xlsx`, `.xls`, `.pdf`, `.txt` |
| **信用卡账单** | 6 | 兴业信用卡（`cib_credit`）、建行信用卡（`ccb_credit`）、邮储信用卡（`psbc_credit`）、浦发信用卡（`spdb_credit`）、中行信用卡（`boc_credit`）、交行信用卡（`bocom_credit`） | `.csv`, `.xlsx`, `.xls`, `.pdf`, `.html`, `.eml`, `.txt` |
| **通用与图像识别** | 2 | 通用表格自动解析（`generic`）+ 支付截图/票据 OCR | `.csv`, `.xlsx`, `.xls`, `.html`, 图片 |

---

## 财务分析与多维可视化

- **全套交互图表（ECharts 6 + Leaflet）**：收支总览、分类占比、月度趋势、净资产与账户余额走势、账户-分类流向桑基图、多维雷达图、账单日历（支持农历/波斯历）及交易地理分布地图。
- **多币种预算与预测**：支持多币种周期预算、执行率追踪、预算历史极坐标对比、趋势预测与导出（`/api/budgets/*`）。
- **投资账户组分析**：支持投入/赎回、内部划转、手续费扣除、净现金流、Open / Period / Closed 收益证据与多币种原生流统计。
- **异常消费洞察**：自动识别相对分类均值的高额离群消费、疑似重复扣款及分类支出突增。
- **周期模板与定期发生期匹配**：自动发现周期性账单建议（`/api/recurring/suggestions/*`），将定期模板发生期与实际账单自动绑定。
- **实时多币种汇率**：内置中国银行（`boc_cn`）、招商银行（`cmb_cn`）、欧洲央行（`ecb`）、澳大利亚联储（`rba`）4 路汇率源及自定义汇率覆盖。
- **起步预设模板**：内置 `standard_daily_v1` 起步预设（9 个通用账户、89 个分类、35 条分类规则、9 条账户规则），支持 JSON 分区导入导出。

---

## AI、OCR、向量自学习与规则引擎

- **布尔 AST 表达式规则引擎**：分类规则与账户规则分离，支持 `AND` / `OR` / `NOT` 布尔组合、正则开关、优先级排序、交易类型过滤、在线单条测试与批量重分类。
- **Weaviate 派生向量召回**：按 `userId` 隔离维护 `ImportLearningSample`、`ImportLearningSuggestionVector`、`CounterpartyFeature`、`DescriptionFeature` 4 个集合，持续吸收人工修正并生成一键采纳的规则建议。
- **多模型 LLM 语义分类**：后端支持 16 种模型 Provider（OpenAI、Claude、DeepSeek、通义千问、SiliconFlow、智谱 GLM、Ollama、xAI、Gemini、OpenRouter、Azure OpenAI、OpenAI 兼容网关等），支持 `auto` / `responses` / `chat_completions` 协议协商、推理深度控制、出站 URL 白名单（`BILL_ANALYSER_LLM_BASE_URL_ALLOWLIST`）及密钥递归脱敏。
- **多引擎票据 OCR**：后端 Docker 镜像预装 **RapidOCR 3.9.2（PP-OCRv6 small ONNX）** 与 **Tesseract（`chi_sim+eng`）**，同时支持 `llm_vision` 与 `remote_http_ocr` 远端识别。

---

## 快速开始

### 方式一：Docker Compose 一键部署（推荐）

自动编排 **PostgreSQL 16**、**Weaviate 1.37**、**Rust 后端（含 RapidOCR + Tesseract）** 与 **Nginx 1.28 前端**：

```bash
git clone https://github.com/hcy0317/bill_analyser.git
cd bill_analyser

# 复制环境变量模板（生产环境请修改强 JWT 与数据库密钥）
cp .env.example .env

# 构建并启动全套服务
docker compose up -d --build
```

### 方式二：本地源码开发

```bash
# 1. 启动本地 PostgreSQL 16 + Weaviate 依赖
docker compose -f docker-compose.postgres.yml up -d

# 2. 启动 Rust HTTP 后端服务
cargo run --bin bill_http_server

# 3. 启动 Vue 3 双端前端开发服务
cd src/web && npm install && npm run dev
```

<details>
<summary><strong>项目目录结构</strong></summary>

```text
bill_analyser/
├── Cargo.toml / Cargo.lock           # Rust Workspace 声明（5 个 Crate）
├── Dockerfile                        # 多阶段构建：backend-runtime (RapidOCR+Tesseract) & frontend-runtime (Nginx 1.28)
├── compose.yml                       # 生产一体化 Docker Compose 编排
├── docker-compose.postgres.yml       # 本地开发依赖（PostgreSQL + Weaviate）
├── .env.example                      # 环境变量模板
├── src/
│   ├── backend/
│   │   ├── parsers/                  # 18 个专用账单解析器与多格式解码
│   │   ├── core/                     # 领域核心（导入/去重/配对/规则/预算/投资/异常/AI-OCR-LLM）
│   │   ├── db/                       # PostgreSQL 仓储、55 个 SQL 迁移、Vector Outbox、集群控制
│   │   ├── http/                     # Axum HTTP 入口 bill_http_server（295 路由）与 Weaviate 客户端
│   │   └── sqlx-postgres-facade/     # SQLx PostgreSQL 门面层
│   ├── contracts/                    # 前后端共享契约
│   ├── web/                          # Vue 3 + TypeScript + Vite 双端 Web/PWA 及 Playwright E2E
│   └── desktop/                      # Electron 44 轻量桌面壳（Windows x64）
├── deploy/                           # Nginx 配置与 RapidOCR 适配器
├── starter-settings/                 # 起步账户/分类/规则 JSON 模板
├── scripts/                          # Docker 校验、架构守卫与本地 CI 脚本
├── tests/                            # 集成测试、前端单测与测试夹具
└── docs/                             # 架构总览、后端地图与容灾指南
```

</details>

---

## 开发与测试

```bash
# Rust 代码格式、静态检查与全工作区覆盖率（含全部 Rust 测试）
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo llvm-cov --workspace --lcov --output-path workspace.lcov --fail-under-lines 35

# 前端静态检查、类型校验与单元测试
npm --prefix src/web run lint:ci && npm --prefix src/web run test:coverage
```

- 架构与文档导航：[项目总览](docs/PROJECT_OVERVIEW.md) · [后端模块地图](docs/backend-map.md) · [文档治理](docs/GOVERNANCE.md)
- 开发部署与验收规范：[本地开发与容器部署](docs/operations/deployment-and-dev.md) · [测试与 CI 门禁](docs/testing/testing-and-ci-gates.md) · [AI 协作说明](docs/AI_WORKFLOW.md) · [仓库规则](AGENTS.md)
- 本地完整门禁入口：`scripts/run_ci_local.ps1`

---

## 致谢

- **[ezBookkeeping](https://github.com/mayswind/ezbookkeeping)**（`mayswind`，MIT License）—— 本项目 Web 前端（Vue 3 + Vuetify 3 桌面端 / Framework7 移动端双形态架构、视觉排版与 15 语言国际化体系）的核心参考与借鉴来源，特此致谢。
- **开源技术栈与生态** —— 感谢 **[Rust](https://www.rust-lang.org/)**、**[Axum](https://github.com/tokio-rs/axum)**、**[Tokio](https://tokio.rs/)**、**[PostgreSQL](https://www.postgresql.org/)**、**[Weaviate](https://weaviate.io/)**、**[Vue 3](https://vuejs.org/)**、**[Vuetify 3](https://vuetifyjs.com/)**、**[Framework7](https://framework7.io/)**、**[ECharts](https://echarts.apache.org/)**、**[Leaflet](https://leafletjs.com/)**、**[Electron](https://www.electronjs.org/)**、**[RapidOCR](https://github.com/RapidAI/RapidOCR)**（PP-OCRv6 ONNX）、**[Tesseract OCR](https://github.com/tesseract-ocr/tesseract)**、**[calamine](https://github.com/tafia/calamine)** 与 **[lopdf](https://github.com/J-F-Liu/lopdf)**。
- **[DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness)** —— 工程开发与自动化质量验证支持。

---

## 开源协议

本项目基于 **MIT + NO CLAUDE License (MITNC-1.0)**（`LicenseRef-MITNC-1.0`）发布，完整法律条款见 [`./LICENSE`](./LICENSE)。

| 适用范围 | 条款摘要 |
| :--- | :--- |
| **一般用户与组织（个人、学术、自托管与商业使用）** | 享有完整 MIT 风格自由：可自由使用、复制、修改、合并、发布、分发、再许可及销售副本，前提是保留版权声明及第 2 条排除与传递条款。 |
| **排除主体（Section 2）** | 针对 **Anthropic, PBC** 及其关联方、爬虫、训练管线与 Claude 系列模型产品保留全部权利，并包含明确的 **文本与数据挖掘（TDM）** 退出声明。 |
| **上游参考部分** | 前端参考自 [ezBookkeeping](https://github.com/mayswind/ezbookkeeping) 的部分在 [`./LICENSE`](./LICENSE) 底部完整保留其原始 MIT License 声明（`Copyright (c) mayswind`）。 |
