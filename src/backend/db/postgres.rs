use std::path::PathBuf;
use std::time::Duration;

include!(concat!(env!("OUT_DIR"), "/embedded_postgres_migrations.rs"));

pub const POSTGRES_MIGRATIONS_RELATIVE_DIR: &str = "postgres/migrations";
pub const POSTGRES_INITIAL_SCHEMA_FILE: &str = "0001_initial_authoritative_schema.sql";
pub const DEFAULT_STARTUP_MIGRATION_RETRY_BUDGET_SECS: u64 = 180;
pub const MAX_STARTUP_MIGRATION_RETRY_BUDGET_SECS: u64 = 3_600;
pub const DEFAULT_STARTUP_MIGRATION_INITIAL_BACKOFF_MS: u64 = 1_000;
pub const DEFAULT_STARTUP_MIGRATION_MAX_BACKOFF_MS: u64 = 5_000;

pub type PostgresPool = sqlx::PgPool;

static POSTGRES_MIGRATION_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartupMigrationRetryPolicy {
    pub total_budget: Duration,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
}

impl StartupMigrationRetryPolicy {
    pub fn with_budget(total_budget: Duration) -> Self {
        Self {
            total_budget,
            initial_backoff: Duration::from_millis(DEFAULT_STARTUP_MIGRATION_INITIAL_BACKOFF_MS),
            max_backoff: Duration::from_millis(DEFAULT_STARTUP_MIGRATION_MAX_BACKOFF_MS),
        }
    }
}

impl Default for StartupMigrationRetryPolicy {
    fn default() -> Self {
        Self::with_budget(Duration::from_secs(
            DEFAULT_STARTUP_MIGRATION_RETRY_BUDGET_SECS,
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostgresMigrationDescriptor {
    pub version: i64,
    pub file_name: &'static str,
    pub description: &'static str,
    pub required_tables: &'static [&'static str],
    pub required_indexes: &'static [&'static str],
}

include!("postgres/migration_manifest.rs");

pub fn postgres_migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(POSTGRES_MIGRATIONS_RELATIVE_DIR)
}

pub fn postgres_initial_schema_path() -> PathBuf {
    postgres_migrations_dir().join(POSTGRES_INITIAL_SCHEMA_FILE)
}

pub fn postgres_migration_manifest() -> &'static [PostgresMigrationDescriptor] {
    POSTGRES_MIGRATION_MANIFEST
}

pub fn embedded_postgres_migration_versions() -> Vec<i64> {
    embedded_postgres_migrator()
        .iter()
        .map(|migration| migration.version)
        .collect()
}

pub async fn run_postgres_migrations(
    pool: &PostgresPool,
) -> Result<(), sqlx::migrate::MigrateError> {
    // Concurrent index creation waits for every active virtual transaction.
    // Serialize in-process migration callers before SQLx takes its database
    // advisory lock so parallel tests cannot deadlock the waiting connection
    // against the concurrent index builder. SQLx still owns cross-process locking.
    // SQLx 0.8.6 does not unlock on an apply error, so consume and close the
    // checked-out connection before returning that error.
    let _migration_guard = POSTGRES_MIGRATION_GATE.lock().await;
    let migrator = embedded_postgres_migrator();
    let mut connection = pool.acquire().await?;
    connection.close_on_drop();
    let read_only: bool = sqlx::query_scalar(
        "SELECT pg_is_in_recovery() OR current_setting('transaction_read_only')::boolean",
    )
    .fetch_one(&mut *connection)
    .await?;
    if read_only {
        // A replica cannot acquire migration locks or write the migration ledger.
        // It may serve only after all primary-applied migrations match this binary.
        let applied: Vec<(i64, bool, Vec<u8>)> = sqlx::query_as(
            "SELECT version,success,checksum FROM _sqlx_migrations ORDER BY version",
        )
        .fetch_all(&mut *connection)
        .await?;
        let expected = migrator.iter().collect::<Vec<_>>();
        if applied.len() != expected.len() {
            return Err(sqlx::migrate::MigrateError::VersionMismatch(
                expected.last().map_or(0, |migration| migration.version),
            ));
        }
        for ((version, success, checksum), migration) in applied.iter().zip(expected) {
            if !success
                || *version != migration.version
                || checksum.as_slice() != migration.checksum.as_ref()
            {
                return Err(sqlx::migrate::MigrateError::VersionMismatch(
                    migration.version,
                ));
            }
        }
        return Ok(());
    }
    let result = migrator.run_direct(&mut *connection).await;
    if result.is_err() {
        let _ = connection.close().await;
    }
    result
}

pub fn is_transient_postgres_migration_error(error: &sqlx::migrate::MigrateError) -> bool {
    let sqlx::migrate::MigrateError::Execute(sqlx_error) = error else {
        return false;
    };
    match sqlx_error {
        sqlx::Error::PoolTimedOut | sqlx::Error::Io(_) => true,
        sqlx::Error::Database(db_error) => matches!(
            db_error.code().as_deref(),
            Some("57P03" | "57P01" | "57P02" | "53300" | "08000" | "08001" | "08003" | "08006")
        ),
        _ => false,
    }
}

async fn retry_startup_migration_operation<F, Fut>(
    policy: StartupMigrationRetryPolicy,
    mut operation: F,
) -> Result<(), sqlx::migrate::MigrateError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<(), sqlx::migrate::MigrateError>>,
{
    // Clamp to MAX_STARTUP_MIGRATION_RETRY_BUDGET_SECS and use checked_add so an extreme
    // caller-supplied Duration can never panic or block indefinitely. The final attempt may
    // begin right at `deadline` and remains bounded by the pool's acquire timeout.
    let bounded_budget = policy
        .total_budget
        .min(Duration::from_secs(MAX_STARTUP_MIGRATION_RETRY_BUDGET_SECS));
    let started_at = tokio::time::Instant::now();
    let deadline = started_at.checked_add(bounded_budget).unwrap_or(started_at);
    let mut attempt: usize = 1;
    let mut backoff = policy.initial_backoff.max(Duration::from_millis(1));
    let max_backoff = policy.max_backoff.max(backoff);

    loop {
        match operation().await {
            Ok(()) => return Ok(()),
            Err(error) => {
                if !is_transient_postgres_migration_error(&error) {
                    return Err(error);
                }
                let now = tokio::time::Instant::now();
                if now >= deadline {
                    return Err(error);
                }
                let remaining = deadline.saturating_duration_since(now);
                let sleep_for = backoff.min(remaining);
                tracing::warn!(
                    domain = "runtime",
                    operation = "postgres_migrations_retry",
                    attempt,
                    backoff_ms = u64::try_from(sleep_for.as_millis()).unwrap_or(u64::MAX),
                    remaining_ms = u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX),
                    error = %error,
                    "Transient PostgreSQL startup migration error; retrying after backoff"
                );
                tokio::time::sleep(sleep_for).await;
                attempt += 1;
                backoff = backoff.saturating_mul(2).min(max_backoff);
            }
        }
    }
}

pub async fn run_postgres_migrations_with_retry(
    pool: &PostgresPool,
    policy: StartupMigrationRetryPolicy,
) -> Result<(), sqlx::migrate::MigrateError> {
    retry_startup_migration_operation(policy, || run_postgres_migrations(pool)).await
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use super::*;

    #[test]
    fn postgres_manifest_points_to_existing_initial_schema() {
        let manifest = postgres_migration_manifest();
        assert_eq!(manifest.len(), 55);
        assert_eq!(manifest[0].version, 1);
        assert_eq!(manifest[0].file_name, POSTGRES_INITIAL_SCHEMA_FILE);
        for (index, descriptor) in manifest.iter().enumerate() {
            assert_eq!(descriptor.version, i64::try_from(index + 1).unwrap());
            assert!(
                descriptor
                    .file_name
                    .starts_with(&format!("{:04}_", descriptor.version)),
                "migration file name must preserve manifest order: {}",
                descriptor.file_name
            );
        }
        assert!(postgres_initial_schema_path().exists());
        for descriptor in manifest.iter().skip(1) {
            assert!(postgres_migrations_dir()
                .join(descriptor.file_name)
                .exists());
        }

        let mut migration_files = fs::read_dir(postgres_migrations_dir())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|file_name| file_name.ends_with(".sql"))
            .collect::<Vec<_>>();
        migration_files.sort();
        assert_eq!(
            migration_files,
            manifest
                .iter()
                .map(|descriptor| descriptor.file_name.to_string())
                .collect::<Vec<_>>(),
            "migration directory and manifest must contain the same ordered SQL files"
        );
    }

    #[test]
    fn oidc_migration_declares_idempotent_transaction_and_identity_indexes() {
        let descriptor = postgres_migration_manifest()
            .iter()
            .find(|m| m.version == 51)
            .unwrap();
        let sql = fs::read_to_string(postgres_migrations_dir().join(descriptor.file_name)).unwrap();
        assert!(sql.contains("CREATE TABLE IF NOT EXISTS oidc_auth_transactions"));
        assert!(descriptor
            .required_indexes
            .contains(&"idx_oidc_transactions_user"));
        assert!(sql.contains("idx_oidc_transactions_user ON oidc_auth_transactions(user_id)"));
        for index in descriptor.required_indexes {
            assert!(sql.contains(&format!("INDEX IF NOT EXISTS {index} ON")));
        }
    }

    #[test]
    fn postgres_migration_files_preserve_deployed_line_endings() {
        const CRLF_VERSIONS: &[i64] = &[1, 2, 3, 4, 10, 11, 12, 13, 19, 20, 24];
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let attributes = fs::read_to_string(repo_root.join(".gitattributes")).unwrap();

        for descriptor in postgres_migration_manifest() {
            let bytes = fs::read(postgres_migrations_dir().join(descriptor.file_name)).unwrap();
            let expected_crlf = CRLF_VERSIONS.contains(&descriptor.version);
            let has_crlf = bytes.windows(2).any(|pair| pair == b"\r\n");
            let has_bare_cr = bytes
                .iter()
                .enumerate()
                .any(|(index, byte)| *byte == b'\r' && bytes.get(index + 1) != Some(&b'\n'));

            assert!(!has_bare_cr, "{} contains a bare CR", descriptor.file_name);
            assert_eq!(has_crlf, expected_crlf, "{}", descriptor.file_name);
            if descriptor.version >= 30 {
                assert!(
                    attributes.contains(&format!(
                        "src/backend/db/postgres/migrations/{} text eol=lf",
                        descriptor.file_name
                    )),
                    "{} must pin its immutable SQLx checksum to LF",
                    descriptor.file_name
                );
            }
        }
    }

    #[test]
    fn initial_schema_contains_required_tables_and_indexes() {
        let schema = fs::read_to_string(postgres_initial_schema_path()).unwrap();

        for table in INITIAL_SCHEMA_TABLES {
            assert!(
                schema.contains(&format!("CREATE TABLE IF NOT EXISTS {table}")),
                "missing table {table}"
            );
        }
        for index in INITIAL_SCHEMA_INDEXES {
            assert!(schema.contains(index), "missing index {index}");
        }

        assert!(schema.contains("amount stored in cents"));
        assert!(schema.contains("updated_at TIMESTAMPTZ NOT NULL DEFAULT now()"));
        assert!(schema.contains("version BIGINT NOT NULL DEFAULT 1"));
    }

    #[test]
    fn account_rule_scope_cleanup_removes_deprecated_columns_and_rebuilds_index() {
        let schema = fs::read_to_string(postgres_initial_schema_path()).unwrap();
        let account_rules_section = schema
            .split("CREATE TABLE IF NOT EXISTS account_rules")
            .nth(1)
            .and_then(|section| {
                section
                    .split("CREATE TABLE IF NOT EXISTS import_sessions")
                    .next()
            })
            .expect("account_rules section");

        assert!(account_rules_section.contains("account_role_scope"));
        assert!(account_rules_section.contains("transaction_type_scope"));
        assert!(account_rules_section.contains("field_scope"));
        assert!(schema.contains("idx_account_rules_user_enabled_type_priority"));
        assert!(!schema.contains("idx_account_rules_user_enabled_priority"));

        let migration = fs::read_to_string(
            postgres_migrations_dir().join("0012_drop_account_rule_scope_columns.sql"),
        )
        .unwrap();
        assert!(
            migration.contains("DROP INDEX IF EXISTS idx_account_rules_user_enabled_type_priority")
        );
        assert!(migration.contains("DROP COLUMN IF EXISTS account_role_scope"));
        assert!(migration.contains("DROP COLUMN IF EXISTS transaction_type_scope"));
        assert!(migration.contains("DROP COLUMN IF EXISTS field_scope"));
        assert!(migration.contains("idx_account_rules_user_enabled_priority"));
    }

    #[test]
    fn money_json_backfill_migration_converts_legacy_yuan_metadata() {
        let migration = fs::read_to_string(
            postgres_migrations_dir().join("0013_account_initial_balance_cents_backfill.sql"),
        )
        .unwrap();

        assert!(migration.contains("initial_balance_cents"));
        assert!(migration.contains("ROUND((metadata->>'initial_balance')::numeric * 100)::bigint"));
        assert!(migration.contains("NOT (metadata ? 'initial_balance_cents')"));
        assert!(migration.contains("destination_amount_cents"));
        assert!(migration.contains("standard_payload->>'destination_amount'"));
        assert!(migration.contains("standard_payload->>'destinationAmount'"));
        assert!(migration.contains("preview_destination_amount_cents"));
        assert!(migration.contains("preview_payload->>'destination_amount_cents'"));
        assert!(migration.contains("preview_payload->>'destinationAmountCents'"));
        assert!(migration.contains("preview_payload->>'preview_destination_amount'"));
    }

    #[test]
    fn transaction_template_migration_contains_required_tables_and_indexes() {
        let schema =
            fs::read_to_string(postgres_migrations_dir().join("0002_transaction_templates.sql"))
                .unwrap();

        for table in TRANSACTION_TEMPLATE_TABLES {
            assert!(
                schema.contains(&format!("CREATE TABLE IF NOT EXISTS {table}")),
                "missing table {table}"
            );
        }
        for index in TRANSACTION_TEMPLATE_INDEXES {
            assert!(schema.contains(index), "missing index {index}");
        }
        assert!(schema.contains("minor units"));
    }

    #[test]
    fn budget_migration_contains_required_tables_indexes_and_amount_comment() {
        let schema =
            fs::read_to_string(postgres_migrations_dir().join("0003_budgets.sql")).unwrap();

        for table in BUDGET_TABLES {
            assert!(
                schema.contains(&format!("CREATE TABLE IF NOT EXISTS {table}")),
                "missing table {table}"
            );
        }
        for index in BUDGET_INDEXES {
            assert!(schema.contains(index), "missing index {index}");
        }
        assert!(schema.contains("budget amount stored in cents"));
    }

    #[test]
    fn transaction_template_minor_units_migration_converts_amounts_to_bigint() {
        let schema = fs::read_to_string(
            postgres_migrations_dir().join("0004_transaction_template_minor_units.sql"),
        )
        .unwrap();

        assert!(schema.contains("TYPE BIGINT"));
        assert!(schema.contains("ROUND(source_amount_minor_units)::BIGINT"));
        assert!(schema.contains("exact minor units"));
    }

    #[test]
    fn budget_history_migration_contains_required_tables_indexes_and_amount_comments() {
        let schema =
            fs::read_to_string(postgres_migrations_dir().join("0005_budget_history.sql")).unwrap();

        for table in BUDGET_HISTORY_TABLES {
            assert!(
                schema.contains(&format!("CREATE TABLE IF NOT EXISTS {table}")),
                "missing table {table}"
            );
        }
        for index in BUDGET_HISTORY_INDEXES {
            assert!(schema.contains(index), "missing index {index}");
        }
        assert!(schema.contains("stored in cents"));
        assert!(schema
            .contains("UNIQUE (user_id, budget_id, period_start, period_end, filter_summary)"));
    }

    #[test]
    fn recurring_suggestion_migration_contains_required_tables_indexes_and_amount_comments() {
        let schema =
            fs::read_to_string(postgres_migrations_dir().join("0006_recurring_suggestions.sql"))
                .unwrap();

        for table in RECURRING_SUGGESTION_TABLES {
            assert!(
                schema.contains(&format!("CREATE TABLE IF NOT EXISTS {table}")),
                "missing table {table}"
            );
        }
        for index in RECURRING_SUGGESTION_INDEXES {
            assert!(schema.contains(index), "missing index {index}");
        }
        assert!(schema.contains("amount stored in cents"));
    }

    #[test]
    fn recurring_suggestion_amount_comment_change_is_forward_migration_only() {
        let original_migration =
            fs::read_to_string(postgres_migrations_dir().join("0006_recurring_suggestions.sql"))
                .unwrap();
        let comment_migration = fs::read_to_string(
            postgres_migrations_dir().join("0014_recurring_suggestion_amount_cents_comment.sql"),
        )
        .unwrap();

        assert!(original_migration.contains(
            "amount stored in cents; API responses project this value back to frontend yuan amount"
        ));
        assert!(comment_migration
            .contains("amount stored in cents; API responses expose this value as amountCents"));
    }

    #[test]
    fn import_preview_filter_migration_contains_required_indexes() {
        let migration = fs::read_to_string(
            postgres_migrations_dir().join("0015_import_preview_filter_indexes.sql"),
        )
        .unwrap();

        for index in IMPORT_PREVIEW_FILTER_INDEXES {
            assert!(migration.contains(index), "missing index {index}");
        }
    }

    #[test]
    fn import_decision_operation_migration_contains_idempotency_column_and_indexes() {
        let migration = fs::read_to_string(
            postgres_migrations_dir().join("0018_import_decision_group_operations.sql"),
        )
        .unwrap();

        assert!(migration.contains("ADD COLUMN IF NOT EXISTS operation_id TEXT"));
        for index in IMPORT_DECISION_OPERATION_INDEXES {
            assert!(migration.contains(index), "missing index {index}");
        }
        assert!(migration.contains("operation_kind = 'decision_group'"));
        assert!(migration.contains("operation_kind = 'history_rewrite'"));
    }

    #[test]
    fn import_preview_time_page_migration_contains_required_index() {
        let migration = fs::read_to_string(
            postgres_migrations_dir().join("0019_import_preview_time_page_index.sql"),
        )
        .unwrap();

        for index in IMPORT_PREVIEW_TIME_PAGE_INDEXES {
            assert!(migration.contains(index), "missing index {index}");
        }
        assert!(migration.contains("session_id, user_id, occurred_at, id"));
    }

    #[test]
    fn concurrent_index_migrations_are_non_transactional_and_complete() {
        let expected_indexes = [
            "idx_import_preview_rows_history_bill_id",
            "idx_import_decision_group_members_history_bill_id",
            "idx_import_history_materializations_history_bill_id",
            "idx_import_confirm_operations_history_bill_id",
            "idx_import_confirm_operations_created_bill_id",
            "idx_import_confirm_operations_deleted_bill_id",
            "idx_matching_pairs_left_bill_id",
            "idx_matching_pairs_right_bill_id",
            "idx_matching_suppressions_left_bill_id",
            "idx_matching_suppressions_right_bill_id",
            "idx_import_learning_samples_bill_id",
            "idx_bills_user_occurred_active",
            "idx_bills_user_category_active",
            "idx_bill_tags_user_tag_bill",
        ];
        let migrator = embedded_postgres_migrator();
        let index_migrations = postgres_migration_manifest()
            .iter()
            .filter(|m| matches!(m.version, 30..=40 | 52..=54))
            .collect::<Vec<_>>();
        assert_eq!(index_migrations.len(), expected_indexes.len());

        for (descriptor, expected_index) in index_migrations.iter().zip(expected_indexes) {
            let migration =
                fs::read_to_string(postgres_migrations_dir().join(descriptor.file_name)).unwrap();
            assert!(migration.starts_with("-- no-transaction"));
            assert_eq!(migration.matches("CREATE INDEX CONCURRENTLY").count(), 1);
            assert!(
                !migration.contains("IF NOT EXISTS"),
                "{} must fail closed on a same-name invalid index",
                descriptor.file_name
            );
            assert!(
                migration.contains(expected_index),
                "missing index {expected_index}"
            );
            assert_eq!(descriptor.required_indexes, &[expected_index]);

            let embedded = migrator
                .iter()
                .find(|candidate| candidate.version == descriptor.version)
                .expect("embedded concurrent index migration");
            assert!(
                embedded.no_tx,
                "{} must disable transactions",
                descriptor.file_name
            );
        }
    }

    #[test]
    fn import_preview_signal_flag_migration_contains_projection_functions() {
        let migration = fs::read_to_string(
            postgres_migrations_dir().join("0020_import_preview_signal_flags.sql"),
        )
        .unwrap();

        assert!(migration.contains("FUNCTION import_preview_signal_flags"));
        assert!(migration.contains("FUNCTION import_preview_meaningful_feedback"));
        assert!(migration.contains("IMMUTABLE"));
        assert!(migration.contains("PARALLEL SAFE"));
    }

    #[test]
    fn import_preview_signal_status_migration_fails_closed_unknown_states() {
        let migration = fs::read_to_string(
            postgres_migrations_dir().join("0024_import_preview_signal_status_fail_closed.sql"),
        )
        .unwrap();

        assert!(migration.contains("CREATE OR REPLACE FUNCTION import_preview_signal_flags"));
        assert!(migration.contains("canonical_statuses TEXT[]"));
        assert!(migration.contains("reconciliation_status = ANY(canonical_statuses)"));
        assert!(migration.contains("transfer_status = ANY(canonical_statuses)"));
        assert!(migration.contains("PARALLEL SAFE"));
    }

    #[test]
    fn import_parser_signal_evidence_migration_requires_parser_identity() {
        let migration = fs::read_to_string(
            postgres_migrations_dir().join("0029_import_parser_signal_evidence.sql"),
        )
        .unwrap();

        assert!(migration.contains("CREATE OR REPLACE FUNCTION import_preview_parser_evidence"));
        assert!(migration.contains("parser_section->>'parser_id'"));
        assert!(migration.contains("parser_section->'parser_tags'"));
        assert!(migration.contains("parser_source := import_preview_parser_evidence(payload)"));
        assert!(!migration.contains("feedback ? 'parser'"));
    }

    #[test]
    fn import_schema_invariants_migration_declares_scoped_ownership_and_nullable_uniqueness() {
        let migration =
            fs::read_to_string(postgres_migrations_dir().join("0025_import_schema_invariants.sql"))
                .unwrap();

        for constraint in [
            "uq_import_sessions_id_user",
            "chk_import_sessions_status",
            "chk_import_sessions_import_mode",
            "chk_import_preview_rows_operation_kind",
            "chk_import_decision_groups_group_type",
            "chk_import_decision_groups_decision_status",
            "chk_import_confirm_operations_operation_kind",
            "chk_import_confirm_operations_status",
            "chk_import_learning_lifecycle_status",
            "fk_import_sources_session_user",
            "fk_import_standard_rows_session_user",
            "fk_import_preview_rows_session_user",
            "fk_import_decision_groups_session_user",
            "fk_import_history_materializations_session_user",
            "fk_import_confirm_operations_session_user",
        ] {
            assert!(
                migration.contains(constraint),
                "missing import invariant {constraint}"
            );
        }

        for index in [
            "uq_import_decision_group_members_preview_role",
            "uq_import_decision_group_members_standard_role",
            "uq_import_decision_group_members_history_role",
        ] {
            assert!(migration.contains(index), "missing partial index {index}");
        }
        assert!(migration.contains("NOT VALID"));
        assert!(migration.contains("VALIDATE CONSTRAINT"));
        for lifecycle_status in ["'pending'", "'accepted'", "'disabled'"] {
            assert!(
                migration.contains(lifecycle_status),
                "missing compatible learning lifecycle status {lifecycle_status}"
            );
        }
    }

    #[tokio::test]
    async fn recurring_suggestion_migration_checksum_matches_applied_contract() {
        let migrator = sqlx::migrate::Migrator::new(postgres_migrations_dir())
            .await
            .expect("migrations load");
        let migration = migrator
            .iter()
            .find(|migration| migration.version == 6)
            .expect("recurring suggestions migration exists");
        let checksum = migration
            .checksum
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();

        assert_eq!(
            checksum,
            "25d94b1891c87b2f4e0179392418b0408bd1474f96bd083427872611985f485791c0082bbd321e5151c17ac74f93b1f8"
        );
    }

    #[test]
    fn auth_session_two_factor_migration_contains_required_tables_and_indexes() {
        let schema =
            fs::read_to_string(postgres_migrations_dir().join("0007_auth_sessions_two_factor.sql"))
                .unwrap();

        for table in AUTH_SESSION_TWO_FACTOR_TABLES {
            assert!(
                schema.contains(&format!("CREATE TABLE IF NOT EXISTS {table}")),
                "missing table {table}"
            );
        }
        for index in AUTH_SESSION_TWO_FACTOR_INDEXES {
            assert!(schema.contains(index), "missing index {index}");
        }
        assert!(schema.contains("refresh_token_hash"));
        assert!(schema.contains("code_hash"));
    }

    #[test]
    fn auth_external_link_migration_contains_required_tables_and_indexes() {
        let schema =
            fs::read_to_string(postgres_migrations_dir().join("0008_auth_external_links.sql"))
                .unwrap();

        for table in AUTH_EXTERNAL_LINK_TABLES {
            assert!(
                schema.contains(&format!("CREATE TABLE IF NOT EXISTS {table}")),
                "missing table {table}"
            );
        }
        for index in AUTH_EXTERNAL_LINK_INDEXES {
            assert!(schema.contains(index), "missing index {index}");
        }
        assert!(schema.contains("UNIQUE (user_id, external_auth_type)"));
    }

    #[test]
    fn backup_ops_migration_contains_required_tables_and_indexes() {
        let schema =
            fs::read_to_string(postgres_migrations_dir().join("0009_backup_ops.sql")).unwrap();

        for table in BACKUP_OPS_TABLES {
            assert!(
                schema.contains(&format!("CREATE TABLE IF NOT EXISTS {table}")),
                "missing table {table}"
            );
        }
        for index in BACKUP_OPS_INDEXES {
            assert!(schema.contains(index), "missing index {index}");
        }
        assert!(schema.contains("UNIQUE (user_id, job_type)"));
        assert!(schema.contains("metadata JSONB"));
    }

    #[tokio::test]
    async fn run_postgres_migrations_loads_files_before_pool_failure() {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_millis(50))
            .connect_lazy("postgres://bill:secret@127.0.0.1:1/bill_analyser")
            .unwrap();

        let result = run_postgres_migrations(&pool).await;

        assert!(result.is_err());
    }

    #[test]
    fn import_signal_column_expand_migration_is_additive_and_unindexed() {
        let migration = fs::read_to_string(
            postgres_migrations_dir().join("0026_import_signal_projection_columns.sql"),
        )
        .unwrap();

        for column in [
            "signal_parser BOOLEAN",
            "signal_platform_duplicate BOOLEAN",
            "signal_transfer BOOLEAN",
            "signal_history BOOLEAN",
            "signal_learning BOOLEAN",
            "signal_llm BOOLEAN",
        ] {
            assert!(
                migration.contains(column),
                "missing nullable column {column}"
            );
        }
        assert!(migration.contains("signal_projection_version SMALLINT NOT NULL DEFAULT 0"));
        assert!(migration.contains("chk_import_preview_rows_signal_projection_version"));
        assert!(migration.contains("signal_projection_version IN (0, 1)"));
        assert!(!migration.contains("CREATE INDEX"));
        assert!(!migration.contains("UPDATE import_preview_rows"));
        assert!(!migration.contains("import_preview_signal_flags("));
    }

    #[test]
    fn import_confirm_receipt_expand_migration_is_typed_immutable_and_runtime_neutral() {
        let migration =
            fs::read_to_string(postgres_migrations_dir().join("0027_import_confirm_receipts.sql"))
                .unwrap();

        assert!(migration.contains("CREATE TABLE IF NOT EXISTS import_confirm_receipts"));
        for contract in [
            "CONSTRAINT pk_import_confirm_receipts PRIMARY KEY (session_id)",
            "CONSTRAINT fk_import_confirm_receipts_session_user",
            "FOREIGN KEY (session_id, user_id)",
            "REFERENCES import_sessions (id, user_id)",
            "command_fingerprint ~ '^[0-9a-f]{64}$'",
            "request_session_version > 0",
            "jsonb_typeof(success_envelope) = 'object'",
            "CREATE TRIGGER trg_import_confirm_receipts_immutable",
        ] {
            assert!(
                migration.contains(contract),
                "missing receipt contract {contract}"
            );
        }
        assert!(!migration.contains("updated_at"));
        assert!(!migration.contains("INSERT INTO import_confirm_receipts"));
        assert!(!migration.contains("UPDATE import_sessions"));
    }

    #[derive(Debug)]
    struct FakePgDatabaseError {
        code: Option<&'static str>,
        message: &'static str,
    }

    impl std::fmt::Display for FakePgDatabaseError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(self.message)
        }
    }

    impl std::error::Error for FakePgDatabaseError {}

    impl sqlx::error::DatabaseError for FakePgDatabaseError {
        fn message(&self) -> &str {
            self.message
        }

        fn code(&self) -> Option<std::borrow::Cow<'_, str>> {
            self.code.map(std::borrow::Cow::Borrowed)
        }

        fn as_error(&self) -> &(dyn std::error::Error + Send + Sync + 'static) {
            self
        }

        fn as_error_mut(&mut self) -> &mut (dyn std::error::Error + Send + Sync + 'static) {
            self
        }

        fn into_error(self: Box<Self>) -> Box<dyn std::error::Error + Send + Sync + 'static> {
            self
        }

        fn kind(&self) -> sqlx::error::ErrorKind {
            sqlx::error::ErrorKind::Other
        }
    }

    fn fake_db_migrate_error(code: Option<&'static str>) -> sqlx::migrate::MigrateError {
        sqlx::migrate::MigrateError::Execute(sqlx::Error::Database(Box::new(FakePgDatabaseError {
            code,
            message: "synthetic database error",
        })))
    }

    #[test]
    fn transient_migration_error_classifier_matches_only_startup_and_connection_faults() {
        assert!(is_transient_postgres_migration_error(
            &sqlx::migrate::MigrateError::Execute(sqlx::Error::PoolTimedOut)
        ));
        assert!(!is_transient_postgres_migration_error(
            &sqlx::migrate::MigrateError::Execute(sqlx::Error::PoolClosed)
        ));
        assert!(!is_transient_postgres_migration_error(
            &sqlx::migrate::MigrateError::ExecuteMigration(sqlx::Error::PoolTimedOut, 1)
        ));
        assert!(is_transient_postgres_migration_error(
            &sqlx::migrate::MigrateError::Execute(sqlx::Error::Io(std::io::Error::new(
                std::io::ErrorKind::ConnectionRefused,
                "connection refused"
            )))
        ));
        for code in [
            "57P03", "57P01", "57P02", "53300", "08000", "08001", "08003", "08006",
        ] {
            assert!(
                is_transient_postgres_migration_error(&fake_db_migrate_error(Some(code))),
                "expected SQLSTATE {code} to be classified transient"
            );
        }
        for code in [Some("28P01"), Some("3D000"), Some("42601"), None] {
            assert!(
                !is_transient_postgres_migration_error(&fake_db_migrate_error(code)),
                "expected SQLSTATE {code:?} to fail fast"
            );
        }
        assert!(!is_transient_postgres_migration_error(
            &sqlx::migrate::MigrateError::Execute(sqlx::Error::Protocol("bad protocol".into()))
        ));
        assert!(!is_transient_postgres_migration_error(
            &sqlx::migrate::MigrateError::Dirty(1)
        ));
        assert!(!is_transient_postgres_migration_error(
            &sqlx::migrate::MigrateError::VersionMismatch(1)
        ));
    }

    #[tokio::test]
    async fn retry_startup_migration_succeeds_after_transient_failures() {
        let policy = StartupMigrationRetryPolicy {
            total_budget: Duration::from_secs(2),
            initial_backoff: Duration::from_millis(5),
            max_backoff: Duration::from_millis(10),
        };
        let mut attempts = 0usize;
        let result = retry_startup_migration_operation(policy, || {
            attempts += 1;
            let current = attempts;
            async move {
                match current {
                    1 => Err(sqlx::migrate::MigrateError::Execute(
                        sqlx::Error::PoolTimedOut,
                    )),
                    2 => Err(fake_db_migrate_error(Some("57P03"))),
                    _ => Ok(()),
                }
            }
        })
        .await;

        assert!(result.is_ok());
        assert_eq!(attempts, 3);
    }

    #[tokio::test]
    async fn retry_startup_migration_fails_fast_on_non_transient_errors() {
        let policy = StartupMigrationRetryPolicy::default();
        let mut attempts = 0usize;
        let result = retry_startup_migration_operation(policy, || {
            attempts += 1;
            async move { Err(fake_db_migrate_error(Some("28P01"))) }
        })
        .await;

        assert!(result.is_err());
        assert_eq!(attempts, 1);
    }

    #[tokio::test]
    async fn retry_startup_migration_stops_when_budget_is_exhausted() {
        let policy = StartupMigrationRetryPolicy {
            total_budget: Duration::from_millis(25),
            initial_backoff: Duration::from_millis(10),
            max_backoff: Duration::from_millis(10),
        };
        let mut attempts = 0usize;
        let result = retry_startup_migration_operation(policy, || {
            attempts += 1;
            async move {
                Err(sqlx::migrate::MigrateError::Execute(
                    sqlx::Error::PoolTimedOut,
                ))
            }
        })
        .await;

        assert!(matches!(
            result,
            Err(sqlx::migrate::MigrateError::Execute(
                sqlx::Error::PoolTimedOut
            ))
        ));
        assert!(attempts >= 2);
    }

    #[tokio::test]
    async fn run_postgres_migrations_with_retry_returns_error_when_zero_budget_cannot_connect() {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_millis(20))
            .connect_lazy("postgres://bill:secret@127.0.0.1:1/bill_analyser")
            .unwrap();

        let result = run_postgres_migrations_with_retry(
            &pool,
            StartupMigrationRetryPolicy::with_budget(Duration::ZERO),
        )
        .await;

        assert!(result.is_err());
    }

    #[tokio::test]
    async fn retry_startup_migration_clamps_extreme_duration_without_panicking() {
        let policy = StartupMigrationRetryPolicy {
            total_budget: Duration::MAX,
            initial_backoff: Duration::from_millis(1),
            max_backoff: Duration::from_millis(1),
        };
        let mut attempts = 0usize;
        let result = retry_startup_migration_operation(policy, || {
            attempts += 1;
            let current = attempts;
            async move {
                if current == 1 {
                    Err(sqlx::migrate::MigrateError::Execute(
                        sqlx::Error::PoolTimedOut,
                    ))
                } else {
                    Ok(())
                }
            }
        })
        .await;

        assert!(result.is_ok());
        assert_eq!(attempts, 2);
    }
}
