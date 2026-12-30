# 测试与持续集成门禁

本地验证质量，Gitea Actions 验证端到端场景和镜像。两者不能互相替代。

## 本地入口

从仓库根运行 `pwsh -File scripts/run_ci_local.ps1`。默认比较 `main` 与 `HEAD`；可传 `-DiffBase` 和 `-DiffHead` 指定引用。确认解析出的合并基点与目标提交，未提交的差异不包含在 HEAD 中。

脚本检查范围判定、治理、源码树、文档地图和工作流，再运行 Rust 与前端验证。按模块排查时使用：

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo llvm-cov --workspace --lcov --output-path workspace.lcov --fail-under-lines 35
npm --prefix src/web run lint
npm --prefix src/web run test:coverage
npm --prefix src/web run build
```

## 覆盖率

| 范围 | 全局行覆盖率 | 业务改动行 |
| --- | --- | --- |
| Rust | ≥35%，按 #288 只运行一次 `cargo llvm-cov`，已包含工作区测试 | >90% |
| 前端 Jest | ≥91%，本地 CI 使用 `lint:ci` 检查代码规范 | >90% |

按零上下文差异与各自 LCOV 的交集核算新增或修改的可执行行。Rust 和前端分别统计，不相互抵扣。`scripts/governance-normalizers.mjs changed-coverage` 归一化结果。

纯声明文件可标记 `declaration_only_source`，含函数、实现或无法识别的运行时代码则必须匹配覆盖记录。只改文档和静态检查时说明业务覆盖率不适用，不能排除运行时模块。

## Gitea 验收

- [工作流](../../.gitea/workflows/ci.yml)有 `e2e-ci` 与 `image-ci` 两个作业。核对事件、差异范围、实际执行步骤和镜像结果；跳过不算实测通过。
- 浏览器使用隔离的 PostgreSQL、Weaviate 命名空间与合成夹具。参照[自动化手册](browser-test-automation.md)、[人工矩阵](browser-test-matrix.md)和[导入场景](import-full-chain-scenarios.md)。
- 记录目标仓库、基线、提交、PR、运行链接、作业状态、合并方式和结果。只有当前提交对应的运行成功才标记 `passed`；本地通过、创建 PR 或启用自动合并均不能替代。
