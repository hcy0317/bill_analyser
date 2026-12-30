// 中文导读：PostgreSQL 仓储运行边界，负责统一构造 repository runtime。
// 维护重点：HTTP/业务层通过 provider 选择仓储运行时；不要把 Postgres 连接逻辑散落到 handler。
// 不变式：业务仓储只接受 PostgreSQL runtime，不存在 non-Postgres 回退。

use std::{fmt, time::Duration};

use sqlx::postgres::PgPoolOptions;

use crate::{DbError, DbResult, PostgresPool};

#[derive(Clone)]
pub struct DatabaseRuntimeConfig {
    pub postgres_url: Option<String>,
    pub postgres_max_connections: u32,
}

impl DatabaseRuntimeConfig {
    pub const DEFAULT_MAX_CONNECTIONS: u32 = 16;
    pub const MAX_CONNECTIONS: u32 = 256;

    pub fn postgres(postgres_url: impl Into<String>) -> Self {
        Self {
            postgres_url: Some(postgres_url.into()),
            postgres_max_connections: Self::DEFAULT_MAX_CONNECTIONS,
        }
    }

    pub fn with_postgres_max_connections(mut self, postgres_max_connections: u32) -> Self {
        self.postgres_max_connections = postgres_max_connections.clamp(1, Self::MAX_CONNECTIONS);
        self
    }
}

impl fmt::Debug for DatabaseRuntimeConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DatabaseRuntimeConfig")
            .field("postgres_url_configured", &self.postgres_url.is_some())
            .field("postgres_max_connections", &self.postgres_max_connections)
            .finish()
    }
}

#[derive(Clone)]
pub struct PostgresRepositoryRuntime {
    pool: PostgresPool,
}

impl PostgresRepositoryRuntime {
    pub fn lazy(postgres_url: &str, max_connections: u32) -> DbResult<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections.clamp(1, DatabaseRuntimeConfig::MAX_CONNECTIONS))
            .acquire_timeout(Duration::from_secs(10))
            .idle_timeout(Duration::from_secs(300))
            .max_lifetime(Duration::from_secs(1800))
            .connect_lazy(postgres_url)?;
        Ok(Self { pool })
    }

    pub fn pool(&self) -> &PostgresPool {
        &self.pool
    }

    pub async fn probe_readiness(&self) -> DbResult<()> {
        let result = sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(&self.pool)
            .await?;
        validate_readiness_result(result)
    }
}

fn validate_readiness_result(result: i32) -> DbResult<()> {
    match result {
        1 => Ok(()),
        _ => Err(DbError::InvalidOperation(
            "unexpected PostgreSQL readiness result".to_string(),
        )),
    }
}

impl fmt::Debug for PostgresRepositoryRuntime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PostgresRepositoryRuntime")
            .field("pool_configured", &true)
            .finish()
    }
}

#[derive(Clone)]
pub struct DatabaseRuntimeProvider {
    config: DatabaseRuntimeConfig,
}

impl DatabaseRuntimeProvider {
    pub fn new(config: DatabaseRuntimeConfig) -> DbResult<Self> {
        if config.postgres_url.is_none() {
            return Err(DbError::InvalidOperation(
                "PostgreSQL repository runtime requires a Postgres URL".to_string(),
            ));
        }

        Ok(Self { config })
    }

    pub fn postgres_runtime(&self) -> DbResult<PostgresRepositoryRuntime> {
        let postgres_url = self
            .config
            .postgres_url
            .as_deref()
            .expect("PostgreSQL provider construction validates postgres_url");
        PostgresRepositoryRuntime::lazy(postgres_url, self.config.postgres_max_connections)
    }
}

impl fmt::Debug for DatabaseRuntimeProvider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DatabaseRuntimeProvider")
            .field(
                "postgres_runtime_configured",
                &self.config.postgres_url.is_some(),
            )
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readiness_rejects_unexpected_scalar_results() {
        assert!(matches!(
            validate_readiness_result(0),
            Err(DbError::InvalidOperation(_))
        ));
    }

    #[tokio::test]
    async fn postgres_runtime_applies_bounded_pool_policy() {
        let config = DatabaseRuntimeConfig::postgres("postgres://localhost/test");
        assert_eq!(config.postgres_max_connections, 16);
        for (requested, expected) in [(0, 1), (7, 7), (257, 256)] {
            let provider = DatabaseRuntimeProvider::new(
                config.clone().with_postgres_max_connections(requested),
            )
            .unwrap();
            let runtime = provider.postgres_runtime().unwrap();
            let options = runtime.pool().options();
            assert_eq!(options.get_max_connections(), expected);
            assert_eq!(options.get_acquire_timeout(), Duration::from_secs(10));
            assert_eq!(options.get_idle_timeout(), Some(Duration::from_secs(300)));
            assert_eq!(options.get_max_lifetime(), Some(Duration::from_secs(1800)));
        }
    }
}
