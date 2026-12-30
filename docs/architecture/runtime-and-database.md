# 运行时与数据库

唯一 HTTP 入口是 [bill_http_server](../../src/backend/http/bin/bill_http_server.rs)。Axum 接收 `/api/...`，认证后把用户范围传给业务层。运维命令不提供第二套 API。

## 从请求到持久化

1. HTTP 层校验输入并转换 DTO。解析器只生成标准行，core 处理金额、去重、分类与统计，不直接访问数据库。
2. repository/runtime 管理连接、查询、锁与事务。PostgreSQL 保存正式账单、会话、规则、预算和学习状态；[派生索引](weaviate-derived-index.md)可重建。
3. 账单变更与余额重算使用相同的账户变动规则。全量重算在可重复读事务中按账户 ID 顺序锁定，转账分别核算两端。
4. 账户资料部分更新时省略字段保持原值；隐藏账户不改余额、币种或父级。非空子账户集合按当前用户和父级校验后整组提交。

## REST 路由归属

在 `src/backend/http/` 按业务选择模块。未知 `/api/...` 请求返回结构化 404。

| 模块 | 负责范围 |
| --- | --- |
| `auth_routes`、`backup_routes` | 身份、会话、用户数据、备份与云同步 |
| `bill_routes`、`import_routes` | 正式账单与导出；导入预览、确认、学习及识别 |
| `taxonomy_routes`、`matching_routes` | 账户、分类、规则、模板、设置包；候选与配对 |
| `budget_routes`、`statistics_routes` | 预算执行与预测；收支、资产、洞察与汇率 |

调整接口后核对[后端地图](../backend-map.md)、前端路由归属与[共享服务](../domains/frontend-modules.md)。

## 启动与健康

构建时嵌入迁移清单及 SQL，主库监听前完成迁移，只读副本核对已复制的迁移记录与校验和。只有 `BILL_ANALYSER_RUNTIME_PROFILE` 为 `dev`、`development` 或 `local` 时才可省略 `BILL_ANALYSER_POSTGRES_URL`。

可重试的数据库启动失败按退避策略等待。`BILL_ANALYSER_STARTUP_DB_RETRY_BUDGET_SECS` 限制重试时间，非法值使用默认值，超上限按上限处理。迁移失败不得开始监听。

`/api/health` 并行限时探测 PostgreSQL `SELECT 1` 与 Weaviate `/v1/.well-known/ready`。任一未配置、超时或不可用均返回 503。进程存活不代表依赖就绪；详情只显示脱敏连接和配置状态。

## 金额单位

外部账单与用户输入在入口按十进制转换一次。core、DB、HTTP DTO、REST 和前端 API 模型均传整数分（minor units），只在展示时转元。

标准暂存行以绝对分值和方向表示收支，进入去重时恢复符号。核对退款、转账双腿和导入导出的往返精度，禁止按浮点数重复乘除 100。
