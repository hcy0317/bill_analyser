# Weaviate 派生索引

PostgreSQL 决定学习样本、特征、反馈和生命周期。Weaviate 只存可重建向量。服务就绪依赖两者，向量结果不能覆盖人工选择。

## 本地配置

按[部署手册](../operations/deployment-and-dev.md)启动依赖。本地镜像默认采用 Weaviate 1.37.4，由应用提供向量，不启用向量化模块。

    $env:BILL_ANALYSER_WEAVIATE_ENABLED = "true"
    $env:BILL_ANALYSER_WEAVIATE_ENDPOINT = "http://127.0.0.1:8088"
    $env:BILL_ANALYSER_WEAVIATE_COLLECTION_PREFIX = "BillAnalyser"

匿名本地实例可省略 `BILL_ANALYSER_WEAVIATE_API_KEY`。健康检查仅报告密钥是否配置。`disabled` 仅限隔离测试；`configured` 尚未探测，`degraded` 表示依赖或召回异常，只有 `healthy` 表示探测成功。

## 运维操作

在仓库根按需执行。前三条依次检查状态、初始化集合、消费一批待处理事件。在线服务也会后台消费。

```powershell
cargo run -p bill-analyser-http --bin bill_weaviate_derived_index -- --mode health
cargo run -p bill-analyser-http --bin bill_weaviate_derived_index -- --mode bootstrap
cargo run -p bill-analyser-http --bin bill_weaviate_derived_index -- --mode process-outbox
```

重建需要 `BILL_ANALYSER_POSTGRES_URL`。以下示例会先删除用户 1 在各派生集合中的对象，再从 PostgreSQL 写回；执行前确认目标实例和用户。

```powershell
cargo run -p bill-analyser-http --bin bill_weaviate_derived_index -- --mode rebuild --user-id 1
```

## 召回顺序

先运行确定性分类、账户和学习规则。缺少确定性学习信号时，根据对方、说明和组合特征检索，限定 `userId`、`featureSchemaVersion`、`transactionType` 及 `ruleState=postgres_authoritative`。

命中结果沿用学习建议的来源、评分、推荐键及应用前后快照。转账只接受兼容的分类和账户建议，不能改成收入、支出或投资。
