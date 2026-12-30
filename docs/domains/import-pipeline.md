# 三阶段导入

预览与正式账本隔离。解析、匹配与审核都不生成正式交易；只有确认事务可以将经审核的选择写入账本。

## 1. 上传与解析

先读取 `GET /api/bills/import/v2/sessions/creation-plan`。每位用户最多保留两笔未确认会话，按更新时间和 ID 倒序排列。淘汰旧会话前要求明确同意，解析时传完整 `recovery_consent`，服务端在锁内复核快照。

按上传顺序在有界工作线程识别文件。只接受唯一命中的[登记解析器](../parsers/add-parser-standard-flow.md)。来源、文件序号与解析决策一起暂存；外部 JSON 行标记为 `provided`，不能自报专用解析证据。

未命中的 CSV/TXT、HTML 表格、XLS、XLSX 可经 `/api/bills/import/preview` 预览列映射。保留字面制表符。PDF 打开口令仅用于解密，不能出现在日志或响应中。

## 2. 去重、匹配与预览

先处理同批及历史候选，再运行[分类与账户匹配](rules-and-matching.md)、确定性学习与[向量召回](../architecture/weaviate-derived-index.md)。保留原始证据，不能用建议覆盖人工决定。

专用解析器提供的交易号只在对应来源范围内比较。同一范围的不同交易号禁止折叠，即使日期、金额相同。跨渠道候选存在冲突证据时保留独立行。

筛选固定为 `parser`、`platform_duplicate`、`transfer`、`history`、`learning`、`llm`。轻量索引和完整预览共用 `PreviewStateKernel` 的信号集合；[投影版本](../architecture/adr/0001-import-signal-expand-contract.md)不参与编辑冲突判断。

公共分页、筛选、计数和分面读取六个布尔列，要求会话所有行均已物化为版本 1。只修改选择不改变投影版本。

| 保护范围 | 提交依据 | 冲突处理 |
| --- | --- | --- |
| 单行业务字段 | `expected_row_version` 对照 `row_version` | 409 后读取最新行，再核对本地差量 |
| 跨页选择 | `selection_hash` 对照当前用户和会话的完整选择 | 重新获取集合，不用当前页覆盖其他页 |
| 正式确认 | 会话版本、选择、历史改写证据、计划令牌 | 重新生成计划并交由用户审核 |

行版本与集合标记互不递增。条件选择在会话锁内先核对集合，再核对草稿行版本；选择与草稿一起提交或回滚。重分类拒绝重复 ID，只撤回可归因的自动字段，保留人工修改和显式清空。

## 3. 确认、学习与重放

1. `POST /api/bills/import/v2/confirm-plan` 只读计算有效行数、历史改写清单和令牌。两端均以全会话选择叠加本地补丁，保留未访问页。
2. 归一化 `ConfirmCommand`。在同一个 SQLx 事务按用户锁定 `import_sessions`，核对终态回执、版本和命令指纹，验证计划后锁定入选行。
3. 原子写入交易、账户余额、配对、学习反馈、会话元数据回执和独立表回执，再清理暂存子表。失败整体回滚。学习样本及索引事件以 PostgreSQL 为准。
4. 保留终态会话。同指纹重试返回持久化结果，不重复记账；不同指纹产生冲突。回执不保存账单正文、原始命令或凭据。

复验见[导入场景](../testing/import-full-chain-scenarios.md)。
