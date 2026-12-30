---
name: gitea-ci-cache-discipline
description: 用于 Bill Analyser 的 Gitea Actions 工作流、Rust 与 npm 缓存预算、裁剪时序和远端运行取证。修改 CI 步骤、缓存键、工具链路径、覆盖率产物或排查同分支并发时启用，核对本地检查器和远端作业结论。不用于普通业务开发、通用部署或未授权的存储清理。
short-summary: 检查 Gitea 作业、缓存路径与容量、先消费后裁剪顺序和远端运行证据。
---

# Bill Analyser Gitea CI 缓存治理

## 触发与非触发边界

- 变更 `.gitea/workflows/ci.yml`、工具链设置、`actions/cache` 或本地 CI 时使用。
- 排查缓存未命中、超预算、覆盖率输入丢失、重复运行或 act_runner 占用时使用。
- 业务测试断言失败且与 CI 环境无关时，回到对应模块排查。
- 不承担发布、扩容或未经授权的本地与远端存储管理。

## 执行步骤

1. 检查当前 diff 和实际工作流，区分远端作业与本地验证责任。
2. 列出每份缓存的恢复键、路径、消费者、裁剪时机、容量和保存条件。
3. 在同一变更中更新工作流、检查器和反例，先验证本地契约。
4. 需要且获准远端实证时，用 `tea` 按提交 SHA 核查作业和必需步骤。

### 1. 读取依据

以下 `.mjs` 与 `.ps1` 均位于仓库根的 `scripts` 目录。

- `AGENTS.md`：验证范围、业务改动行覆盖率和交付要求。
- `.gitea/workflows/ci.yml`：实际作业、路径、条件、版本和预算。
- `check-gitea-workflow.mjs`：工作流、本地 CI 与前端脚本契约。
- `check-rust-only-source-tree.mjs`：受管源码边界。
- `run_ci_local.ps1`：本地测试与覆盖率入口。
- `trim_ci_caches.ps1`：本地裁剪范围与调用顺序。
- 只有文档化入口发生变化时才同步 `docs/AI_WORKFLOW.md`。

### 2. 核对 Gitea Actions

- `e2e-ci` 负责前端构建、服务边界、导入传输归属和确定性 E2E。
- `image-ci` 独立构建后端和前端镜像并执行冒烟，不依赖 npm、Cargo 或 rustup 缓存。
- 保持 Buildx 的 `backend-image` 和 `frontend-image` 缓存作用域隔离。
- 保留绝对 action URL，不增加 `timeout-minutes`、`continue-on-error` 或 job `environment`。
- Rust `bill_http_server` 是唯一 HTTP 入口，不恢复 Python 侧车、pytest 或全局 YAML 解析。

Gitea 1.26+ 需要显式运行级并发控制，不能依赖旧版本隐式取消行为：

```yaml
concurrency:
  group: ${{ gitea.workflow }}-${{ gitea.ref }}
  cancel-in-progress: true
```

同仓库按组匹配，去掉 ref 会让主分支与 PR 相互取消。
检查同一 ref 连续推送可取消旧运行，不同 ref 仍可独立完成。

### 3. 限定缓存路径和容量

以下是裁剪后允许保存的内容。恢复与保存路径、键及计量范围必须一致。

| 缓存 | 路径 | 保存上限 |
| --- | --- | --- |
| Cargo | `~/.cargo/registry/index`、`~/.cargo/registry/cache`、`~/.cargo/git/db` | 450 MB |
| npm | `~/.npm`，核对 `npm config get cache` 实际位置 | 300 MB |
| rustup | 下列工具链文件和代理 | 以 `ci.yml` 明示上限为准 |

rustup 必须作为完整可执行工具链恢复：

- `~/.rustup/toolchains`、`~/.rustup/update-hashes`、`~/.rustup/settings.toml`。
- `~/.cargo/bin/rustup`、`~/.cargo/bin/cargo`、`~/.cargo/bin/rustc`、`~/.cargo/bin/rustdoc`。
- 不只缓存 toolchains；不把缺失关键路径导致的零体积当作优化。
- 仅明确要求低于 1 GB 时才考虑 950 MB 或更低上限，不自行收紧预算。

禁止缓存 `target`、`node_modules`、`dist`、`coverage`、`*.lcov` 和 `coverage.json`。
禁止缓存展开的 `~/.cargo/registry/src` 与 `~/.cargo/git/checkouts`。
本地覆盖率工具 `~/.cargo/bin/cargo-llvm-cov` 与安装元数据不等同于覆盖率输出，不扩大远端路径。

### 4. 先消费后裁剪

1. 恢复工具链和依赖下载缓存，再安装锁定依赖；冷缓存必须能独立完成。
2. 后端测试、全量覆盖率、变更行核算完成后，才可裁剪相关输入。
3. 前端覆盖率和构建完成后再裁剪；远端保留 E2E 需要的输入直到最后一次消费。
4. 保留 `Trim backend caches before cache save` 与 `Trim frontend caches before cache save`。
5. 分别测量裁剪后体积，超限仅跳过对应缓存保存，不能跳过测试或虚报命中。
6. 仅在预算通过、主键非空且未精确命中主键时保存；不要覆盖已命中的同键缓存。

路径或键语义变化时递增对应 `slim-vN`，保留平台、Rust 版本和相关锁文件哈希维度。
Cargo 绑定 `Cargo.lock`；npm 绑定 `src/web/package-lock.json`。
本地由 `run_ci_local.ps1` 调用 `trim_ci_caches.ps1`，显式跳过时说明原因。

### 5. 同步检查器与本地验证

修改 workflow 时同步更新 `check-gitea-workflow.mjs` 的步骤、顺序、路径、键和保存语义断言。
增加反例，例如无 ref 的并发组、提前裁剪、扩大缓存路径或超限后仍保存。
使用 `src/web/package.json` 对应锁文件固定的 `js-yaml`，不依赖全局解析器。

在仓库根逐条运行，失败时先保留退出码和第一条有效诊断：

```sh
node scripts/check-rust-only-source-tree.mjs --self-test
node scripts/check-rust-only-source-tree.mjs
node scripts/check-gitea-workflow.mjs --self-test
node scripts/check-gitea-workflow.mjs
node scripts/check-governance-normalizers.mjs
node scripts/resolve-ci-diff-refs.mjs --self-test
```

执行受影响的 `run_ci_local.ps1` 验证；不把仅本地执行的全量测试重复搬入远端。
保持不可变 diff 基线、Rust 和前端改动行覆盖率、路由归属、源码边界及确定性 E2E 为阻断项。

### 6. 远端取证

使用已认证的 `tea`，替换分支与 ID 占位符。先查已有运行，只有明确获准才推送或派发。

```sh
tea actions workflows list --repo hcy0317/bill_analyser
tea actions workflows dispatch ci.yml --ref <remote-branch> --repo hcy0317/bill_analyser
tea actions runs list --repo hcy0317/bill_analyser
tea actions runs view <run-id> --jobs --repo hcy0317/bill_analyser
tea actions runs logs <run-id> --job <job-id> --repo hcy0317/bill_analyser
tea api /repos/hcy0317/bill_analyser/actions/runs/<run-id>/jobs
```

- 将目标分支已推送 HEAD 与运行 head SHA 逐字比对，不凭列表顺序选最新一条。
- 检查两个作业和全部必需步骤 `conclusion=success`，对照日志说明缓存是否按预算保存。
- 派发成功、排队或运行中均不能作为通过证据；取消、失败、缺失或跳过必需步骤须报告。

## 硬安全与护栏

- 任何本地或远端 actcache 清理必须先展示目标并获用户明确确认，授权须覆盖精确路径和所属主机。
- 远端 runner、NAS、对象存储与 Gitea 托管缓存由运维方处理，不以本地权限代替远端授权。
- 未获授权时依赖保留策略或 TTL；改工作流只约束未来写入，不代表已回收历史空间。
- 日志与报告隐藏凭证及连接密钥，不导出认证配置。

## 完成条件

1. 两个作业、带 ref 的并发规则、缓存路径和保存条件均与检查器一致。
2. 给出本地命令与退出结果，区分预算上限、实测体积和实际保存状态。
3. 远端结论附 SHA、运行 ID、作业及关键步骤；未实测则标注待验，不宣称已释放空间。
