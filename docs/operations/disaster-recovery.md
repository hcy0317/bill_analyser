# 同账本容灾与 OCR 服务

## 边界

主备必须是同一 PostgreSQL 账本的复制节点，不是两个独立创建的数据库。迁移 0049 生成的 `ledger_id` 必须随数据库复制保留；复制前分别初始化两个库会产生不同身份，客户端拒绝切换。

应用提供写入准入隔离和节点核验，不是分布式选主器。它不会执行 `pg_promote`、配置复制、隔离机器、切换 DNS 或重发业务请求。应用数据库标记不能隔离已失联的旧主，无法替代宿主/网络/存储隔离。只读副本启动不执行迁移写入，而是核对已复制的全部 migration 版本、成功标记和 checksum；缺失或不一致时拒绝启动。迁移必须先在主库完成并复制。

## 配置与切换顺序

1. 运维在外部配置 PostgreSQL 物理复制、备份/PITR、复制监控，以及 uploads/backup 文件的保护；Weaviate 是可重建派生索引，不代替 PostgreSQL。根据同步/异步复制策略明确 RPO/RTO，异步复制不能承诺零丢失。
2. 所有应用节点使用相同认证秘密及稳定 `BILL_ANALYSER_PUBLIC_BASE_URL`，各自设置唯一 `BILL_ANALYSER_NODE_ID`。Passkey 绑定 HTTPS RP/origin，直接切换节点域名不迁移凭据；优先在稳定服务域下恢复入口。
3. 在健康主库运行 `bill_cluster_control --status` 获取账本与 epoch。维护窗口内停止接收写入、等待在途请求结束；必要时以 `--fence --expected-epoch N` 关闭应用写入。该命令增加 epoch 并保留审计。
4. 确认旧主已经由外部设施真正隔离，检查复制 LSN、可接受数据损失和恢复目标，再由运维执行数据库提升。失联状态下不能仅凭命令参数认定隔离成功。
5. 在已提升的目标库运行 `--activate NODE --expected-epoch N --old-primary-fenced`。epoch 必须是目标库当前值；命令比较并更新，不能覆盖并发运维决定。先验证节点 `/api/system/cluster` 与健康检查，再切换稳定入口。旧主恢复时必须重新建立副本，禁止直接恢复写流量。
6. Electron 的“核验备用”比较已绑定 ledger、单调 epoch、活动节点、稳定身份域与可写状态；在途写入阻止切换，确认期间暂缓新写请求。用户显式核对后才打开备用窗口。旧窗口和草稿保留，不复制不同 origin 的登录凭据。

CLI 仅从 `BILL_ANALYSER_POSTGRES_URL` 读取连接信息，不自动迁移数据库。`--help` 不连接数据库。命令中的隔离确认是运维声明，不是隔离证据。

## 写入结果核对

常规账单、账户、分类、标签、预算、模板、投资及匹配规则的有界 JSON 修改携带 `Idempotency-Key`；导入确认继续使用既有专用回执。服务端记录用户范围内的请求摘要与结果，同编号不同载荷拒绝执行，同编号已完成请求返回缓存结果，不重新调用业务处理。

回执和业务修改不是一个跨路由事务：处理中断可能出现“业务已完成，回执未完成”。这种 pending 不会超时变成可再次执行。已完成回执保留 30 天；幂等保证仅在保留窗口内适用。上传、流式或超限响应不缓存正文；不得把无法查询回执当作未写入。

浏览器发送前持久化操作编号、用户、方法和路径，不保存账单正文或令牌。收到正常响应后移除；网络中断、取消、未知服务端结果或重启遗留操作进入行动中心。核对只标记已审阅并清理页面缓存，不撤销交易、不重发请求。必要时按账本、原服务器和审计人工确认，尤其是存在复制延迟时。

## OCR 远程接口

`remote_http_ocr` 是完整 HTTP JSON 接口地址，不会追加 `/chat/completions`。请求为 `POST application/json`：

```json
{"image":"<base64 bytes>","mime":"image/png","lang":"chi_sim+eng"}
```

返回本地 JSON OCR 同款 `text` / `lines` / `confidence` / `model` 格式，例如：

```json
{"text":"支出 12.00","confidence":0.95,"model":"receipt-ocr"}
```

可选密钥使用 Bearer 头，仅后端持有。响应受现有 OCR/LLM 字节预算与 60 秒超时限制；不跟随重定向、不自动重试，不将服务端任意元数据回显给浏览器。

管理员可设置 `BILL_ANALYSER_OCR_HTTP_URL` 和可选 `BILL_ANALYSER_OCR_HTTP_KEY`。用户显式选择 `server_default` 后才使用；不覆盖用户已有设置。公开配置只展示默认服务是否配置，不公开管理员密钥。地址沿用 `BILL_ANALYSER_LLM_BASE_URL_ALLOWLIST` 策略，内网地址需要显式允许；metadata、link-local 等目标始终拒绝。后端出站请求统一携带 `bill-analyser/<版本>` User-Agent，可用 `BILL_ANALYSER_OUTBOUND_USER_AGENT` 覆盖。禁止在 URL 中携带凭据、查询秘密或 fragment。

保存验证配置，不向外部上传图片。请通过交易详情的票据识别，用非敏感测试图片验证真实接口兼容性；“已保存”不代表服务已连通。本地 Tesseract / RapidOCR 与 OpenAI-compatible `llm_vision` 仍为独立选项。
