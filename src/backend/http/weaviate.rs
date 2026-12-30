// 中文导读：Weaviate 派生索引运行适配层，负责必需健康检查、schema bootstrap 和 HTTP 请求。
// 维护重点：运行态默认启用；失败会让 health 不健康，但不得把 Weaviate 变成业务权威数据源。
// 不变式：所有外部请求使用配置 endpoint/API key，响应和日志不能泄露密钥。

use bill_analyser_core::{
    build_weaviate_batch_upsert_payload, build_weaviate_delete_path, build_weaviate_derived_object,
    build_weaviate_graphql_query, build_weaviate_required_metadata, build_weaviate_schema_classes,
    derive_weaviate_feature_vector, normalize_weaviate_transaction_type_scope,
    outbound_user_agent::outbound_user_agent, WeaviateDerivedClass, WeaviateDerivedObject,
    WeaviateMetadataFilter, WEAVIATE_RULE_STATE_POSTGRES_AUTHORITATIVE,
};
use bill_analyser_db::{
    claim_pending_vector_outbox_events, mark_vector_outbox_event_failed,
    mark_vector_outbox_event_succeeded, ImportLearningFeatureVectorSource, PostgresPool,
    VectorOutboxEvent,
};
use reqwest::{header::CONTENT_TYPE, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;

use crate::config::HttpShellConfig;
use crate::config_weaviate::WeaviateRuntimeConfig;
pub use crate::weaviate_recall::{
    recall_import_learning_candidates, recall_import_learning_candidates_with_client,
    WeaviateImportLearningRecallHit, WeaviateImportLearningRecallRequest,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeaviateHealthStatus {
    pub status: String,
    pub detail: String,
}

impl WeaviateHealthStatus {
    /// 构建 disabled 健康状态投影。
    pub fn disabled() -> Self {
        Self {
            status: "disabled".to_string(),
            detail: "disabled".to_string(),
        }
    }

    /// 构建 ready 健康状态投影。
    pub fn healthy() -> Self {
        Self {
            status: "healthy".to_string(),
            detail: "ready".to_string(),
        }
    }

    /// 构建 degraded 健康状态投影并携带可诊断详情。
    pub fn degraded(detail: impl Into<String>) -> Self {
        Self {
            status: "degraded".to_string(),
            detail: detail.into(),
        }
    }

    /// 将健康状态压缩为 /api/health 使用的单字段详情。
    pub fn health_detail_value(&self) -> String {
        if self.status == "disabled" || self.status == "healthy" {
            self.status.clone()
        } else {
            format!("{}:{}", self.status, self.detail)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeaviateBootstrapReport {
    pub enabled: bool,
    pub status: String,
    pub collections: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeaviateBatchReport {
    pub enabled: bool,
    pub attempted: usize,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeaviateOutboxProcessReport {
    pub enabled: bool,
    pub claimed: usize,
    pub succeeded: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeaviateRebuildReport {
    pub enabled: bool,
    pub user_id: Option<i64>,
    pub source_count: usize,
    pub deleted_classes: usize,
    pub upserted: usize,
}

#[derive(Debug, Error)]
pub enum WeaviateRuntimeError {
    #[error("Weaviate is disabled")]
    Disabled,
    #[error("Weaviate endpoint is not configured")]
    MissingEndpoint,
    #[error("invalid Weaviate collection prefix")]
    InvalidCollectionPrefix,
    #[error("serialize Weaviate request: {0}")]
    Serialize(#[from] serde_json::Error),
    #[error("Weaviate HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Weaviate request failed: {status} {body}")]
    Unsuccessful { status: StatusCode, body: String },
}

#[derive(Debug, Clone)]
pub struct WeaviateHttpClient {
    config: WeaviateRuntimeConfig,
    client: reqwest::Client,
}

impl WeaviateHttpClient {
    /// 基于运行配置创建 Weaviate HTTP client，禁用重定向并保留 timeout。
    pub fn new(config: &WeaviateRuntimeConfig) -> Result<Self, WeaviateRuntimeError> {
        if !config.enabled {
            return Err(WeaviateRuntimeError::Disabled);
        }
        if config.endpoint.is_none() {
            return Err(WeaviateRuntimeError::MissingEndpoint);
        }
        let client = reqwest::Client::builder()
            .user_agent(outbound_user_agent())
            .timeout(config.timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            config: config.clone(),
            client,
        })
    }

    /// 探测 Weaviate ready endpoint，作为运行态健康检查的最小证明。
    pub async fn readiness(&self) -> Result<(), WeaviateRuntimeError> {
        let response = self
            .authenticated(
                self.client
                    .get(self.endpoint_path("/v1/.well-known/ready")?),
            )
            .send()
            .await?;
        ensure_success(response).await
    }

    /// 初始化派生索引 schema，仅创建缺失 collection，不删除已有数据。
    pub async fn bootstrap_schema(&self) -> Result<WeaviateBootstrapReport, WeaviateRuntimeError> {
        let classes = build_weaviate_schema_classes(&self.config.collection_prefix)
            .ok_or(WeaviateRuntimeError::InvalidCollectionPrefix)?;
        let mut collections = Vec::with_capacity(classes.len());
        for class in classes {
            let Some(class_name) = class["class"].as_str() else {
                continue;
            };
            collections.push(class_name.to_string());
            if self.collection_exists(class_name).await? {
                continue;
            }
            self.post_json("/v1/schema", &class).await?;
        }

        Ok(WeaviateBootstrapReport {
            enabled: true,
            status: "bootstrapped".to_string(),
            collections,
        })
    }

    /// 批量 upsert 派生对象，空批次返回 skipped_empty。
    pub async fn upsert_objects(
        &self,
        objects: &[WeaviateDerivedObject],
    ) -> Result<WeaviateBatchReport, WeaviateRuntimeError> {
        if objects.is_empty() {
            return Ok(WeaviateBatchReport {
                enabled: true,
                attempted: 0,
                status: "skipped_empty".to_string(),
            });
        }
        let payload = build_weaviate_batch_upsert_payload(objects);
        self.post_json("/v1/batch/objects", &payload).await?;
        Ok(WeaviateBatchReport {
            enabled: true,
            attempted: objects.len(),
            status: "upserted".to_string(),
        })
    }

    /// 删除单个派生对象，404 视为幂等成功。
    pub async fn delete_object(
        &self,
        class_name: &str,
        object_id: &str,
    ) -> Result<(), WeaviateRuntimeError> {
        let path = build_weaviate_delete_path(class_name, object_id);
        let response = self
            .authenticated(self.client.delete(self.endpoint_path(&path)?))
            .send()
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(());
        }
        ensure_success(response).await
    }

    /// 删除指定用户在某个 collection 下的派生对象，用于 rebuild 前清理。
    pub async fn delete_user_objects(
        &self,
        class_name: &str,
        user_id: i64,
    ) -> Result<Value, WeaviateRuntimeError> {
        let payload = json!({
            "match": {
                "class": class_name,
                "where": {
                    "path": ["userId"],
                    "operator": "Equal",
                    "valueInt": user_id
                }
            },
            "output": "minimal"
        });
        let body = serde_json::to_vec(&payload)?;
        let response = self
            .authenticated(self.client.delete(self.endpoint_path("/v1/batch/objects")?))
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(WeaviateRuntimeError::Unsuccessful { status, body: text });
        }
        if text.trim().is_empty() {
            Ok(Value::Null)
        } else {
            serde_json::from_str(&text).map_err(WeaviateRuntimeError::Serialize)
        }
    }

    /// 发起 Weaviate nearVector 查询，调用方负责传入 user/schema/ruleState filter。
    pub async fn search(
        &self,
        class_name: &str,
        vector: &[f32],
        limit: usize,
        filters: &[WeaviateMetadataFilter],
    ) -> Result<Value, WeaviateRuntimeError> {
        let payload = build_weaviate_graphql_query(class_name, vector, limit, filters);
        self.post_json("/v1/graphql", &payload).await
    }

    async fn collection_exists(&self, class_name: &str) -> Result<bool, WeaviateRuntimeError> {
        let response = self
            .authenticated(
                self.client
                    .get(self.endpoint_path(&format!("/v1/schema/{class_name}"))?),
            )
            .send()
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(false);
        }
        ensure_success(response).await?;
        Ok(true)
    }

    async fn post_json(&self, path: &str, payload: &Value) -> Result<Value, WeaviateRuntimeError> {
        let body = serde_json::to_vec(payload)?;
        let response = self
            .authenticated(self.client.post(self.endpoint_path(path)?))
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(WeaviateRuntimeError::Unsuccessful { status, body: text });
        }
        if text.trim().is_empty() {
            Ok(Value::Null)
        } else {
            serde_json::from_str(&text).map_err(WeaviateRuntimeError::Serialize)
        }
    }

    fn endpoint_path(&self, path: &str) -> Result<String, WeaviateRuntimeError> {
        let endpoint = self
            .config
            .endpoint
            .as_deref()
            .ok_or(WeaviateRuntimeError::MissingEndpoint)?;
        Ok(format!("{}{}", endpoint.trim_end_matches('/'), path))
    }

    fn authenticated(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self.config.api_key.as_deref() {
            Some(api_key) => request.bearer_auth(api_key),
            None => request,
        }
    }
}

/// 探测 Weaviate 健康状态，失败时降级为 detail 而不影响 PostgreSQL 权威业务。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn probe_weaviate_health(config: &HttpShellConfig) -> WeaviateHealthStatus {
    if !config.weaviate.enabled {
        return WeaviateHealthStatus::degraded("disabled");
    }
    let client = match WeaviateHttpClient::new(&config.weaviate) {
        Ok(client) => client,
        Err(WeaviateRuntimeError::MissingEndpoint) => {
            return WeaviateHealthStatus::degraded("missing_endpoint");
        }
        Err(error) => return WeaviateHealthStatus::degraded(error.to_string()),
    };

    match client.readiness().await {
        Ok(()) => WeaviateHealthStatus::healthy(),
        Err(error) => WeaviateHealthStatus::degraded(error.to_string()),
    }
}

/// 消费一次 vector outbox，将 PostgreSQL 权威变更同步到 Weaviate 派生索引。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn process_weaviate_outbox_once(
    pool: &PostgresPool,
    config: &WeaviateRuntimeConfig,
) -> Result<WeaviateOutboxProcessReport, WeaviateRuntimeError> {
    if !config.enabled {
        return Err(WeaviateRuntimeError::Disabled);
    }
    let client = WeaviateHttpClient::new(config)?;
    process_weaviate_outbox_once_with_client(pool, config, &client).await
}

/// 从 PostgreSQL 重新构建 Weaviate 派生索引，支持按用户清理后重写。
#[tracing::instrument(level = "debug", skip_all)]
pub async fn rebuild_weaviate_from_postgres(
    pool: &PostgresPool,
    config: &WeaviateRuntimeConfig,
    user_id: Option<i64>,
) -> Result<WeaviateRebuildReport, WeaviateRuntimeError> {
    if !config.enabled {
        return Err(WeaviateRuntimeError::Disabled);
    }
    let client = WeaviateHttpClient::new(config)?;
    client.bootstrap_schema().await?;
    let names = bill_analyser_core::build_weaviate_collection_names(&config.collection_prefix)
        .ok_or(WeaviateRuntimeError::InvalidCollectionPrefix)?;

    let mut deleted_classes = 0;
    if let Some(user_id) = user_id {
        for class in WeaviateDerivedClass::all() {
            client
                .delete_user_objects(names.name_for(class), user_id)
                .await?;
            deleted_classes += 1;
        }
    }

    let batch_size = config.batch_size.max(1);
    let mut after_id = 0_i64;
    let mut upserted = 0;
    let mut source_count = 0;
    loop {
        let sources = bill_analyser_db::load_import_learning_feature_vector_sources_after(
            pool, user_id, after_id, batch_size,
        )
        .await
        .map_err(|e| WeaviateRuntimeError::Unsuccessful {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            body: e.to_string(),
        })?;
        if sources.is_empty() {
            break;
        }
        after_id = sources.last().expect("nonempty batch").feature_id;
        source_count += sources.len();
        let mut objects = Vec::with_capacity(sources.len());
        for source in &sources {
            objects.push(build_object_from_feature_source(config, source)?);
        }
        if !objects.is_empty() {
            let report = client.upsert_objects(&objects).await?;
            upserted += report.attempted;
        }
    }

    Ok(WeaviateRebuildReport {
        enabled: true,
        user_id,
        source_count,
        deleted_classes,
        upserted,
    })
}

/// 将导入学习特征来源转换为 Weaviate 派生对象，写入 user/schema/source 元数据。
pub fn build_object_from_feature_source(
    config: &WeaviateRuntimeConfig,
    source: &ImportLearningFeatureVectorSource,
) -> Result<WeaviateDerivedObject, WeaviateRuntimeError> {
    let names = bill_analyser_core::build_weaviate_collection_names(&config.collection_prefix)
        .ok_or(WeaviateRuntimeError::InvalidCollectionPrefix)?;
    let class = match source.feature_key.as_str() {
        "counterparty" => WeaviateDerivedClass::CounterpartyFeature,
        "description" => WeaviateDerivedClass::DescriptionFeature,
        _ => WeaviateDerivedClass::ImportLearningSample,
    };
    let class_name = names.name_for(class).to_string();
    let mut properties =
        build_weaviate_required_metadata(source.user_id, format!("feature:{}", source.feature_id));
    properties.insert("sampleKey".to_string(), json!(source.sample_key));
    properties.insert("featureKey".to_string(), json!(source.feature_key));
    properties.insert("featureHash".to_string(), json!(source.feature_hash));
    properties.insert(
        "payloadJson".to_string(),
        json!(source.feature_payload.to_string()),
    );
    if let Some(parser_id) = source
        .source_payload
        .get("parser_id")
        .or_else(|| source.normalized_features.get("parser_id"))
        .and_then(Value::as_str)
    {
        properties.insert("parserId".to_string(), json!(parser_id));
    }
    if let Some(recommendation_key) = source
        .source_payload
        .get("recommendation_key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        properties.insert("recommendationKey".to_string(), json!(recommendation_key));
    }
    if let Some(transaction_type) = source
        .target_payload
        .get("type")
        .or_else(|| source.target_payload.get("transaction_type"))
        .and_then(Value::as_str)
    {
        properties.insert(
            "transactionType".to_string(),
            json!(normalize_weaviate_transaction_type_scope(transaction_type)),
        );
    }
    for (property, keys) in [
        ("categoryId", ["category_id", "annotated_category_id"]),
        (
            "sourceAccountId",
            ["source_account_id", "annotated_source_account_id"],
        ),
        (
            "destinationAccountId",
            ["destination_account_id", "annotated_destination_account_id"],
        ),
    ] {
        if let Some(value) = keys
            .iter()
            .find_map(|key| source.target_payload.get(*key).and_then(Value::as_i64))
        {
            properties.insert(property.to_string(), json!(value));
        }
    }
    properties.insert(
        "ruleState".to_string(),
        json!(WEAVIATE_RULE_STATE_POSTGRES_AUTHORITATIVE),
    );

    let vector = derive_weaviate_feature_vector(&source.feature_payload, config.vector_dimensions);
    Ok(build_weaviate_derived_object(
        class_name,
        format!("feature:{}", source.feature_id),
        properties,
        vector,
    ))
}

async fn apply_outbox_event(
    pool: &PostgresPool,
    client: &WeaviateHttpClient,
    event: &VectorOutboxEvent,
) -> Result<(), WeaviateRuntimeError> {
    if event.aggregate_type == "import_learning_feature"
        || event
            .payload
            .get("sourceKey")
            .or_else(|| event.payload.get("postgresSourceId"))
            .and_then(Value::as_str)
            .is_some_and(|v| v.starts_with("feature:"))
    {
        let id = event
            .aggregate_id
            .parse::<i64>()
            .ok()
            .or_else(|| event.payload.get("feature_id").and_then(Value::as_i64))
            .or_else(|| {
                event
                    .payload
                    .get("sourceKey")
                    .or_else(|| event.payload.get("postgresSourceId"))
                    .and_then(Value::as_str)?
                    .strip_prefix("feature:")?
                    .parse()
                    .ok()
            });
        if let (Some(user_id), Some(id)) = (event.user_id, id) {
            return reconcile_learning_feature(pool, client, user_id, id)
                .await
                .map(|_| ());
        }
        return Err(WeaviateRuntimeError::Unsuccessful {
            status: StatusCode::BAD_REQUEST,
            body: "learning outbox requires scoped feature identity".into(),
        });
    }
    match event.event_type.as_str() {
        "delete" => {
            let class_name = event
                .payload
                .get("class")
                .and_then(Value::as_str)
                .ok_or_else(|| WeaviateRuntimeError::Unsuccessful {
                    status: StatusCode::BAD_REQUEST,
                    body: "vector outbox delete payload missing class".to_string(),
                })?;
            let object_id = event
                .payload
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| WeaviateRuntimeError::Unsuccessful {
                    status: StatusCode::BAD_REQUEST,
                    body: "vector outbox delete payload missing id".to_string(),
                })?;
            client.delete_object(class_name, object_id).await
        }
        _ => {
            let class_name = event
                .payload
                .get("class")
                .and_then(Value::as_str)
                .ok_or_else(|| WeaviateRuntimeError::Unsuccessful {
                    status: StatusCode::BAD_REQUEST,
                    body: "vector outbox upsert payload missing class".to_string(),
                })?;
            let source_key = event
                .payload
                .get("sourceKey")
                .or_else(|| event.payload.get("postgresSourceId"))
                .and_then(Value::as_str)
                .ok_or_else(|| WeaviateRuntimeError::Unsuccessful {
                    status: StatusCode::BAD_REQUEST,
                    body: "vector outbox upsert payload missing sourceKey".to_string(),
                })?;
            let properties = event
                .payload
                .get("properties")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_else(|| {
                    let mut properties = bill_analyser_core::build_weaviate_required_metadata(
                        event.user_id.unwrap_or_default(),
                        source_key,
                    );
                    properties.insert("payloadJson".to_string(), json!(event.payload.to_string()));
                    properties
                });
            let vector = event
                .payload
                .get("vector")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_f64)
                        .map(|value| value as f32)
                        .collect::<Vec<_>>()
                })
                .filter(|vector| !vector.is_empty())
                .unwrap_or_else(|| {
                    derive_weaviate_feature_vector(&event.payload, client.config.vector_dimensions)
                });
            let object = build_weaviate_derived_object(class_name, source_key, properties, vector);
            client.upsert_objects(&[object]).await.map(|_| ())
        }
    }
}

async fn reconcile_learning_feature(
    pool: &PostgresPool,
    client: &WeaviateHttpClient,
    user_id: i64,
    id: i64,
) -> Result<bool, WeaviateRuntimeError> {
    let owner = bill_analyser_db::import_learning_feature_owner(pool, id)
        .await
        .map_err(|e| WeaviateRuntimeError::Unsuccessful {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            body: e.to_string(),
        })?;
    if id <= 0 || owner.is_some_and(|owner| owner != user_id) {
        return Err(WeaviateRuntimeError::Unsuccessful {
            status: StatusCode::BAD_REQUEST,
            body: "learning outbox feature is outside user scope".into(),
        });
    }
    let sources =
        bill_analyser_db::load_import_learning_feature_vector_sources_by_ids(pool, user_id, &[id])
            .await
            .map_err(|e| WeaviateRuntimeError::Unsuccessful {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                body: e.to_string(),
            })?;
    if let Some(source) = sources.first() {
        client
            .upsert_objects(&[build_object_from_feature_source(&client.config, source)?])
            .await?;
    } else {
        let names =
            bill_analyser_core::build_weaviate_collection_names(&client.config.collection_prefix)
                .ok_or(WeaviateRuntimeError::InvalidCollectionPrefix)?;
        for class in [
            WeaviateDerivedClass::ImportLearningSample,
            WeaviateDerivedClass::CounterpartyFeature,
            WeaviateDerivedClass::DescriptionFeature,
        ] {
            let class_name = names.name_for(class);
            let object_id = bill_analyser_core::deterministic_weaviate_object_id(
                class_name,
                &format!("feature:{id}"),
            );
            client.delete_object(class_name, &object_id).await?;
        }
    }
    Ok(!sources.is_empty())
}

fn retry_delay_seconds(attempts: i32, retry_attempts: usize) -> i64 {
    if attempts as usize > retry_attempts {
        0
    } else {
        2_i64.pow(attempts.max(0) as u32).min(300)
    }
}

async fn ensure_success(response: reqwest::Response) -> Result<(), WeaviateRuntimeError> {
    let status = response.status();
    if status.is_success() {
        Ok(())
    } else {
        let body = response.text().await.unwrap_or_default();
        Err(WeaviateRuntimeError::Unsuccessful { status, body })
    }
}

/// 在线 Weaviate outbox 后台消费器句柄，析构或显式 shutdown 时停止轮询。
pub struct WeaviateOutboxWorkerHandle {
    shutdown_tx: tokio::sync::watch::Sender<bool>,
    join_handle: Option<tokio::task::JoinHandle<()>>,
}

impl WeaviateOutboxWorkerHandle {
    pub async fn shutdown(mut self) {
        let _ = self.shutdown_tx.send(true);
        if let Some(join_handle) = self.join_handle.take() {
            let _ = join_handle.await;
        }
    }
}

impl Drop for WeaviateOutboxWorkerHandle {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
    }
}

/// 启动在线 Weaviate schema bootstrap + outbox 持续消费后台任务。
pub fn spawn_weaviate_outbox_worker(
    pool: PostgresPool,
    config: WeaviateRuntimeConfig,
    notify: std::sync::Arc<tokio::sync::Notify>,
    poll_interval: std::time::Duration,
) -> Option<WeaviateOutboxWorkerHandle> {
    if !config.enabled {
        return None;
    }
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let join_handle = tokio::spawn(run_weaviate_outbox_worker_loop(
        pool,
        config,
        notify,
        shutdown_rx,
        poll_interval,
    ));
    Some(WeaviateOutboxWorkerHandle {
        shutdown_tx,
        join_handle: Some(join_handle),
    })
}

/// 执行一次在线 outbox 消费迭代：首次惰性确保 Weaviate schema 已初始化，再排空可用事件。
pub async fn run_weaviate_outbox_worker_tick(
    pool: &PostgresPool,
    config: &WeaviateRuntimeConfig,
    client: &WeaviateHttpClient,
    schema_bootstrapped: &mut bool,
) -> Result<WeaviateOutboxProcessReport, WeaviateRuntimeError> {
    if !*schema_bootstrapped {
        client.bootstrap_schema().await?;
        *schema_bootstrapped = true;
    }
    process_weaviate_outbox_once_with_client(pool, config, client).await
}

async fn process_weaviate_outbox_once_with_client(
    pool: &PostgresPool,
    config: &WeaviateRuntimeConfig,
    client: &WeaviateHttpClient,
) -> Result<WeaviateOutboxProcessReport, WeaviateRuntimeError> {
    if !config.enabled {
        return Err(WeaviateRuntimeError::Disabled);
    }
    let events = claim_pending_vector_outbox_events(pool, config.batch_size)
        .await
        .map_err(|error| WeaviateRuntimeError::Unsuccessful {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            body: error.to_string(),
        })?;
    let mut succeeded = 0;
    let mut failed = 0;
    for event in &events {
        match apply_outbox_event(pool, client, event).await {
            Ok(()) => {
                succeeded += 1;
                mark_vector_outbox_event_succeeded(pool, event.id)
                    .await
                    .map_err(|error| WeaviateRuntimeError::Unsuccessful {
                        status: StatusCode::INTERNAL_SERVER_ERROR,
                        body: error.to_string(),
                    })?;
            }
            Err(error) => {
                failed += 1;
                let delay = retry_delay_seconds(event.attempts, config.retry_attempts);
                mark_vector_outbox_event_failed(
                    pool,
                    event.id,
                    &error.to_string(),
                    delay,
                    (config.retry_attempts + 1) as i32,
                )
                .await
                .map_err(|error| WeaviateRuntimeError::Unsuccessful {
                    status: StatusCode::INTERNAL_SERVER_ERROR,
                    body: error.to_string(),
                })?;
            }
        }
    }
    Ok(WeaviateOutboxProcessReport {
        enabled: true,
        claimed: events.len(),
        succeeded,
        failed,
    })
}

async fn run_weaviate_outbox_worker_loop(
    pool: PostgresPool,
    config: WeaviateRuntimeConfig,
    notify: std::sync::Arc<tokio::sync::Notify>,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
    poll_interval: std::time::Duration,
) {
    let Ok(client) = WeaviateHttpClient::new(&config) else {
        tracing::warn!(
            domain = "weaviate",
            operation = "outbox_worker_init",
            "Weaviate outbox worker disabled because client initialization failed"
        );
        return;
    };
    let mut schema_bootstrapped = false;
    let mut consecutive_errors: u32 = 0;
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        let sleep_duration = match run_weaviate_outbox_worker_tick(
            &pool,
            &config,
            &client,
            &mut schema_bootstrapped,
        )
        .await
        {
            Ok(report) => {
                consecutive_errors = 0;
                if report.claimed >= config.batch_size.max(1) {
                    std::time::Duration::from_millis(100)
                } else {
                    poll_interval
                }
            }
            Err(error) => {
                consecutive_errors = consecutive_errors.saturating_add(1);
                let backoff_secs = 2_u64.saturating_pow(consecutive_errors.min(5)).min(30);
                tracing::warn!(
                    domain = "weaviate",
                    operation = "outbox_worker_tick",
                    error = %error,
                    backoff_secs,
                    "Weaviate outbox worker tick failed; backing off"
                );
                std::time::Duration::from_secs(backoff_secs)
            }
        };
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            _ = notify.notified() => {}
            _ = tokio::time::sleep(sleep_duration) => {}
        }
    }
}
