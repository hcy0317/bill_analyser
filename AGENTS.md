# Bill Analyser 仓库规则

本文件是 DSH 与跨工具协作的唯一仓库规则入口。按任务读取下列文档和项目技能。

## 权威导航

- 先读 [docs/PROJECT_OVERVIEW.md](docs/PROJECT_OVERVIEW.md)，确定业务边界与调用顺序。
- Rust 模块与职责：[docs/backend-map.md](docs/backend-map.md)。
- 协作与验收：[docs/AI_WORKFLOW.md](docs/AI_WORKFLOW.md)。
- 界面布局与样式：[bill-analyser-ui-style-reference](.agents/skills/bill-analyser-ui-style-reference/SKILL.md)。
- 已登记解析器缺陷：[parser-maintenance](.agents/skills/parser-maintenance/SKILL.md)。
- Gitea 工作流与缓存：[gitea-ci-cache-discipline](.agents/skills/gitea-ci-cache-discipline/SKILL.md)。

## 架构边界

- Rust `bill_http_server` 是唯一 HTTP 入口，位于 `src/backend/http/bin/bill_http_server.rs`。
- 业务接口统一使用 `REST /api/...`，禁止恢复 Python sidecar 或 legacy `v1` 适配器。
- PostgreSQL 是权威数据源；Weaviate 仅提供派生索引，不反向决定业务事实。
- 数据访问收口于 Rust repository/runtime 层，不在路由中拼装数据库逻辑。
- `src/web` 使用 Vue 3 + TypeScript；`src/desktop` 是 Electron 薄客户端。
- API 契约变更须核对 `src/web/src/lib/services.ts`、相关 store 和调用方。
- 稳定行为或模块关系变化时更新项目总览，只写当前事实，不写会话日志。

## 领域红线

- core、DB、HTTP DTO 和前端 API 模型的金额严格使用整数分（minor units）。
- 元只允许出现在用户输入、展示和外部源转换边界，不在业务链路重复换算。
- 改动金额字段必须人工复核元/分转换、正负号及往返精度。
- 自 R228 起，18 个已登记账单解析器仅维护已复现缺陷；不调研、开发或注册新解析器。
- 修改导入流程须核对 `parser → dedup → preview → learning → confirm` 顺序。
- 测试使用合成夹具，禁止提交个人账单、导出样本或密码。

## 按变更范围验证

Rust 变动在仓库根运行以下命令；覆盖率命令已执行工作区测试，无需重复跑全套。

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo llvm-cov --workspace --lcov --output-path workspace.lcov --fail-under-lines 35
```

前端变动在仓库根运行以下命令；全局覆盖率须 ≥91%。

```sh
npm --prefix src/web run lint
npm --prefix src/web run test:coverage
npm --prefix src/web run build
```

- Rust 与前端改动业务行覆盖率均须 >90%，按 diff 中可执行行独立核算。
- 禁止通过排除运行时模块或缩小统计范围绕过门禁。
- CI 或治理变动执行 `scripts/run_ci_local.ps1` 与 `cyaness-doc-gov check`。
- 工作流与项目技能变动另跑 `node scripts/check-gitea-workflow.mjs` 及其 `--self-test`。
- 记录实际命令与结果；未运行、失败或受阻项须明示，不以局部通过代替。

## 工作区与交付

- 绝不触碰或提交个人数据与密钥：`data/`、`bills/`、`backup/`、`.env`、`.runtime/docker/`。
- 尊重 Git 忽略规则，检查暂存与未暂存差异，保留用户已有改动。
- 不按全局进程名终止服务，不清理未经授权的工作区或缓存。
- 不重新引入 `.claude/`、`.codex/`、`.github/`、`.opencode/`、`.cursor/` 等平台镜像。
- 提交与 PR 标题使用中文约定式格式 `type(scope): 主标题`。
- 不自动追加 `Co-authored-by: OmX`。
- PR 正文依次使用 `### 目标`、`### 变更范围`、`### 验证证据`、`### 风险与开放门禁`。
- 验证证据及开放门禁用检查清单，列明尚未验证的风险。
