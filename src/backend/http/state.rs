// 中文导读：HTTP 运行态层，负责 Axum 路由、认证上下文、请求 DTO 解析和前端当前响应投影。
// 维护重点：handler 只编排请求到 core/db 的调用，复杂 SQL、事务和跨表规则应下沉到 repository 或业务合同层。
// 不变式：所有 /api/... 路由保持 Rust-only 主链、user-scope 校验和既有 success/data 或 success/result envelope。

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use bill_analyser_core::statistics::ExchangeRatesResult;
use serde_json::Value;
use tokio::sync::Notify;

use crate::{
    config::HttpShellConfig,
    database_runtime::{DatabaseRuntimeBoundary, RouteRepositoryRuntimeError},
    weaviate::{WeaviateHttpClient, WeaviateRuntimeError},
};
use bill_analyser_db::{DbError, PostgresLedgerQueries, PostgresRepositoryRuntime};

const FX_CACHE_CAPACITY: usize = 64;
const FX_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
type FxKey = (String, String, Vec<String>);

#[derive(Debug)]
struct FxFlight {
    result: tokio::sync::OnceCell<Option<ExchangeRatesResult>>,
    // One permit per distinct miss. A waiter inherits it when an initializer is cancelled.
    _slot: tokio::sync::OwnedSemaphorePermit,
}

#[derive(Debug, Default)]
struct FxEntries {
    ready: HashMap<FxKey, (Instant, ExchangeRatesResult)>,
    // Do not keep a permit alive if every caller abandons a pending fetch.
    pending: HashMap<FxKey, std::sync::Weak<FxFlight>>,
}

#[derive(Debug)]
pub(crate) struct ExchangeRateCache {
    entries: Mutex<FxEntries>,
    slots: Arc<tokio::sync::Semaphore>,
}

impl Default for ExchangeRateCache {
    fn default() -> Self {
        Self {
            entries: Mutex::default(),
            slots: Arc::new(tokio::sync::Semaphore::new(FX_CACHE_CAPACITY)),
        }
    }
}

impl ExchangeRateCache {
    // Only external provider data enters this cache.
    pub(crate) async fn get_or_fetch(
        &self,
        base: &str,
        provider: &str,
        targets: &[String],
        fetch: impl std::future::Future<Output = Option<ExchangeRatesResult>>,
    ) -> Option<ExchangeRatesResult> {
        let mut targets: Vec<_> = targets.iter().map(|s| s.trim().to_uppercase()).collect();
        targets.sort_unstable();
        targets.dedup();
        let key = (
            base.trim().to_uppercase(),
            provider.trim().to_ascii_lowercase(),
            targets,
        );
        let mut slot = None;
        let flight = loop {
            {
                let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
                if let Some((at, value)) = entries.ready.get(&key) {
                    if at.elapsed() < FX_CACHE_TTL {
                        return Some(value.clone());
                    }
                }
                if let Some(flight) = entries.pending.get(&key).and_then(std::sync::Weak::upgrade) {
                    break flight;
                }
                if let Some(slot) = slot.take() {
                    let flight = Arc::new(FxFlight {
                        result: tokio::sync::OnceCell::new(),
                        _slot: slot,
                    });
                    entries.pending.retain(|_, weak| weak.strong_count() > 0);
                    entries.pending.insert(key.clone(), Arc::downgrade(&flight));
                    break flight;
                }
            }
            // Never wait under the lock. Recheck both maps after acquiring a permit.
            slot = Some(
                self.slots
                    .clone()
                    .acquire_owned()
                    .await
                    .expect("FX semaphore is never closed"),
            );
        };
        drop(slot);
        flight
            .result
            .get_or_init(|| async {
                let result = fetch.await;
                let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
                entries.pending.remove(&key);
                if let Some(value) = &result {
                    let ready = &mut entries.ready;
                    ready.retain(|_, (at, _)| at.elapsed() < FX_CACHE_TTL);
                    if ready.len() == FX_CACHE_CAPACITY {
                        if let Some(oldest) = ready
                            .iter()
                            .min_by_key(|(_, (at, _))| *at)
                            .map(|(k, _)| k.clone())
                        {
                            ready.remove(&oldest);
                        }
                    }
                    ready.insert(key, (Instant::now(), value.clone()));
                }
                result
            })
            .await
            .clone()
    }
}

/// OCR, LLM and cloud uploads share only transport policy; credentials stay on requests.
pub(crate) fn no_redirect_http_client(
    timeout: Duration,
) -> Result<reqwest::Client, reqwest::Error> {
    static CLIENTS: Mutex<Vec<(Duration, reqwest::Client)>> = Mutex::new(Vec::new());
    let mut clients = CLIENTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, client)) = clients.iter().find(|(duration, _)| *duration == timeout) {
        return Ok(client.clone());
    }
    let client = reqwest::Client::builder()
        .user_agent(bill_analyser_core::outbound_user_agent::outbound_user_agent())
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    if clients.len() >= 16 {
        clients.remove(0);
    }
    clients.push((timeout, client.clone()));
    Ok(client)
}

#[derive(Debug, Clone)]
pub struct HttpAppState {
    pub config: HttpShellConfig,
    pub(crate) oidc_provider: Arc<
        tokio::sync::Mutex<Option<crate::auth_routes::tailscale_oidc_verify::OidcProviderCache>>,
    >,
    llm_runtime_configs: Arc<Mutex<HashMap<i64, Value>>>,
    postgres_runtime: Arc<RwLock<Option<PostgresRepositoryRuntime>>>,
    weaviate_client: Arc<Mutex<Option<WeaviateHttpClient>>>,
    pub(crate) exchange_rates: Arc<ExchangeRateCache>,
    weaviate_outbox_notify: Arc<Notify>,
}

impl HttpAppState {
    pub fn new(config: HttpShellConfig) -> Result<Self, DbError> {
        Ok(Self {
            config,
            oidc_provider: Arc::default(),
            llm_runtime_configs: Arc::new(Mutex::new(HashMap::new())),
            postgres_runtime: Arc::default(),
            weaviate_client: Arc::new(Mutex::new(None)),
            exchange_rates: Arc::default(),
            weaviate_outbox_notify: Arc::new(Notify::new()),
        })
    }

    pub fn weaviate_outbox_notify(&self) -> Arc<Notify> {
        Arc::clone(&self.weaviate_outbox_notify)
    }

    pub fn notify_weaviate_outbox(&self) {
        self.weaviate_outbox_notify.notify_one();
    }

    pub fn weaviate_client(&self) -> Result<WeaviateHttpClient, WeaviateRuntimeError> {
        let mut cached = self
            .weaviate_client
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(client) = cached.as_ref() {
            return Ok(client.clone());
        }
        let client = WeaviateHttpClient::new(&self.config.weaviate)?;
        *cached = Some(client.clone());
        Ok(client)
    }

    pub fn llm_http_client(
        &self,
        max_timeout: std::time::Duration,
    ) -> Result<reqwest::Client, reqwest::Error> {
        no_redirect_http_client(self.config.timeout.min(max_timeout))
    }

    pub fn get_llm_runtime_config(&self, user_id: i64) -> Option<Value> {
        self.llm_runtime_configs
            .lock()
            .ok()
            .and_then(|configs| configs.get(&user_id).cloned())
    }

    pub fn set_llm_runtime_config(&self, user_id: i64, config: Value) {
        if let Ok(mut configs) = self.llm_runtime_configs.lock() {
            configs.insert(user_id, config);
        }
    }

    pub fn clear_llm_runtime_config(&self, user_id: i64) {
        if let Ok(mut configs) = self.llm_runtime_configs.lock() {
            configs.remove(&user_id);
        }
    }

    pub fn database_runtime_boundary(&self) -> DatabaseRuntimeBoundary {
        DatabaseRuntimeBoundary::from_config(&self.config)
    }

    pub fn open_postgres_repository_runtime(
        &self,
        runtime_label: &'static str,
    ) -> Result<PostgresRepositoryRuntime, RouteRepositoryRuntimeError> {
        let postgres_url = self.config.postgres_url.as_deref().ok_or_else(|| {
            RouteRepositoryRuntimeError::PostgresOpen {
                runtime_label,
                reason: "PostgreSQL repository runtime requires BILL_ANALYSER_POSTGRES_URL"
                    .to_string(),
            }
        })?;

        if let Some(runtime) = self
            .postgres_runtime
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            return Ok(runtime.clone());
        }

        let runtime =
            PostgresRepositoryRuntime::lazy(postgres_url, self.config.postgres_max_connections)
                .map_err(|source| RouteRepositoryRuntimeError::PostgresOpen {
                    runtime_label,
                    reason: source.to_string(),
                })?;
        let mut cached = self
            .postgres_runtime
            .write()
            .unwrap_or_else(|e| e.into_inner());
        Ok(cached.get_or_insert(runtime).clone())
    }

    pub fn ledger_queries(&self) -> Result<PostgresLedgerQueries, RouteRepositoryRuntimeError> {
        let runtime = self.open_postgres_repository_runtime("bills")?;
        Ok(PostgresLedgerQueries::new(runtime.pool()))
    }

    pub fn invalidate_postgres_repository_runtime(&self) {
        self.postgres_runtime
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote() -> ExchangeRatesResult {
        bill_analyser_core::statistics::build_provider_exchange_rates_result(
            "EUR",
            "auto",
            "ecb",
            &std::collections::BTreeMap::from([("USD".into(), 1.1)]),
            123,
        )
    }

    #[tokio::test]
    async fn exchange_handlers_cache_expires_and_bounds_successful_entries() {
        let cache = ExchangeRateCache::default();
        let key = ("EUR".to_string(), "auto".to_string(), vec![]);
        cache
            .entries
            .lock()
            .unwrap()
            .ready
            .insert(key, (Instant::now() - FX_CACHE_TTL, quote()));
        assert!(cache
            .get_or_fetch("EUR", "auto", &[], async { None })
            .await
            .is_none());
        for index in 0..=FX_CACHE_CAPACITY {
            cache
                .get_or_fetch(&index.to_string(), "auto", &[], async { Some(quote()) })
                .await
                .unwrap();
        }
        assert_eq!(cache.entries.lock().unwrap().ready.len(), FX_CACHE_CAPACITY);
        assert_eq!(
            cache
                .get_or_fetch("64", "auto", &[], async { None })
                .await
                .unwrap()
                .update_time,
            123
        );
    }

    #[tokio::test]
    async fn exchange_handlers_cache_normalizes_but_distinguishes_target_sets() {
        let cache = ExchangeRateCache::default();
        let targets = [" USD ".into(), "cny".into(), "usd".into()];
        let result = cache
            .get_or_fetch("EUR", "auto", &targets, async { Some(quote()) })
            .await;
        assert_eq!(result, Some(quote()));
        let same = ["CNY".into(), "USD".into()];
        assert_eq!(
            cache
                .get_or_fetch(" eur ", "AUTO", &same, async { panic!("same targets") })
                .await,
            result
        );
        assert!(cache
            .get_or_fetch("EUR", "auto", &["USD".into()], async { None })
            .await
            .is_none());
    }

    #[tokio::test]
    async fn exchange_handlers_cache_hits_bypass_saturated_miss_slots() {
        let cache = ExchangeRateCache {
            slots: Arc::new(tokio::sync::Semaphore::new(1)),
            ..Default::default()
        };
        cache
            .get_or_fetch("EUR", "auto", &[], async { Some(quote()) })
            .await
            .unwrap();
        let slow = cache.get_or_fetch("USD", "auto", &[], std::future::pending());
        tokio::pin!(slow);
        tokio::select! {
            biased;
            _ = &mut slow => panic!("slow miss should still be pending"),
            _ = std::future::ready(()) => {}
        }
        assert_eq!(cache.slots.available_permits(), 0);
        let hit = cache.get_or_fetch("EUR", "auto", &[], async { panic!("cache miss") });
        tokio::select! {
            biased;
            value = hit => assert_eq!(value, Some(quote())),
            _ = std::future::ready(()) => panic!("cache hit waited for the slow miss"),
        }
    }

    #[tokio::test]
    async fn exchange_handlers_cancelled_leader_hands_off_to_waiter() {
        let cache = Arc::new(ExchangeRateCache {
            slots: Arc::new(tokio::sync::Semaphore::new(1)),
            ..Default::default()
        });
        let (started, ready) = tokio::sync::oneshot::channel();
        let leader_cache = cache.clone();
        let leader = tokio::spawn(async move {
            leader_cache
                .get_or_fetch("EUR", "auto", &[], async {
                    started.send(()).unwrap();
                    std::future::pending().await
                })
                .await
        });
        ready.await.unwrap();
        let waiter = cache.get_or_fetch("EUR", "auto", &[], async { Some(quote()) });
        tokio::pin!(waiter);
        tokio::select! {
            biased;
            _ = &mut waiter => panic!("waiter did not join the leader"),
            _ = std::future::ready(()) => {}
        }
        assert_eq!(
            cache
                .entries
                .lock()
                .unwrap()
                .pending
                .values()
                .next()
                .unwrap()
                .strong_count(),
            2
        );
        leader.abort();
        assert!(leader.await.unwrap_err().is_cancelled());
        let result = tokio::time::timeout(Duration::from_secs(2), waiter)
            .await
            .unwrap();
        assert_eq!(result, Some(quote()));
        assert_eq!(cache.slots.available_permits(), 1);
        assert_eq!(
            cache
                .get_or_fetch("EUR", "auto", &[], async { panic!("poisoned cache") })
                .await,
            result
        );
    }
}
