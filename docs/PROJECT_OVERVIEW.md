# Bill Analyser 架构地图

系统把多来源账单转换为可审核的交易，以 PostgreSQL 为正式账本。由[项目入口](../README.md)启动服务；按下表查找每个主题的维护页。

## 请求与数据流

1. Vue 桌面与移动页面通过共享服务请求 `REST /api/...`。Electron 连接同一服务。
2. Rust `bill_http_server` 是唯一 HTTP 入口。Axum 完成认证与输入校验，core 执行业务规则，repository/runtime 管理持久化。
3. 导入按解析 → 去重 → 预览与学习建议 → 确认事务处理。确认后更新账单、余额和反馈；Weaviate 仅提供派生召回。
4. 预算和统计读取正式交易。金额在业务链路保持整数分，输入和展示负责单位转换。

## 文档索引

| 主题 | 维护页 |
| --- | --- |
| 后端 | [模块地图](backend-map.md)、[静态阅读版](backend-map.html) |
| 基础设施 | [运行时与数据库](architecture/runtime-and-database.md)、[Weaviate 派生索引](architecture/weaviate-derived-index.md)、[认证与备份](architecture/auth-and-security.md) |
| 导入 | [导入管线](domains/import-pipeline.md)、[解析器维护](parsers/add-parser-standard-flow.md)、[导入信号迁移决策](architecture/adr/0001-import-signal-expand-contract.md) |
| 账本 | [规则、配对与周期计划](domains/rules-and-matching.md)、[预算、统计与投资](domains/budgets-and-statistics.md) |
| 客户端 | [前端模块与写入回执](domains/frontend-modules.md)、[LLM、OCR 与界面交互](domains/llm-ocr-and-ui-contracts.md) |
| 运维 | [开发与部署](operations/deployment-and-dev.md)、[服务器登录](operations/server-login-deployment.md)、[同账本容灾](operations/disaster-recovery.md) |
| 验收 | [测试与 CI](testing/testing-and-ci-gates.md)、[导入全链路验收](testing/import-full-chain-scenarios.md)、[浏览器矩阵](testing/browser-test-matrix.md)、[浏览器自动化](testing/browser-test-automation.md) |
| 协作 | [文档治理](GOVERNANCE.md)、[AI 协作](AI_WORKFLOW.md)、[仓库规则](../AGENTS.md) |
| 配套资料 | [Windows 客户端](../src/desktop/README.md)、[OCR 第三方声明](../deploy/ocr/NOTICE.md)、[起步设置](../starter-settings/README.md) |
