// 中文导读：PostgreSQL repository 层错误类型，负责统一仓储错误边界。
// 维护重点：SQL 与数据行映射集中在本层，HTTP handler 不应复制查询逻辑或绕过事务 helper。
// 不变式：业务写入默认 rollback-on-error，审计与缓存只有在注释明确时才能作为 best-effort。

use thiserror::Error;

pub type DbResult<T> = Result<T, DbError>;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("unsafe database path: {0}")]
    UnsafePath(String),
    #[error("invalid database operation: {0}")]
    InvalidOperation(String),
    #[error("preview source changed or the row is not eligible for source account assignment")]
    PreviewSourceConflict,
    #[error("invalid or unavailable preview source account")]
    InvalidPreviewSourceAccount,
    #[error("import recovery consent rejected: {code}")]
    ImportRecoveryConflict { code: &'static str },
    #[error("preview row {preview_id} version conflict: expected {expected}, actual {actual}")]
    PreviewVersionConflict {
        preview_id: i64,
        expected: i64,
        actual: i64,
    },
    #[error(
        "import session version conflict for {session_id}: expected {expected}, actual {actual}"
    )]
    ImportSessionVersionConflict {
        session_id: String,
        expected: i64,
        actual: i64,
    },
    #[error("preview selection version conflict: expected {expected}, actual {actual}")]
    PreviewSelectionConflict { expected: String, actual: String },
    #[error("preview selection target is outside session {session_id}")]
    PreviewSelectionTargetMismatch { session_id: String },
    #[error("LLM result is stale or the import session is no longer active")]
    PreviewLlmStateConflict,
    #[error("LLM candidate {candidate_id} is already {status}")]
    LlmCandidateStateConflict { candidate_id: i64, status: String },
    #[error("preview action selects {selected_count} rows, exceeding limit {limit}")]
    PreviewActionLimitExceeded {
        selected_count: usize,
        eligible_count: usize,
        limit: usize,
    },
    #[error("postgres error: {0}")]
    Postgres(#[from] sqlx::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl DbError {
    /// PostgreSQL aborted the transaction rather than applying a stale snapshot.
    pub fn is_ledger_snapshot_conflict(&self) -> bool {
        match self {
            Self::Postgres(error) => error
                .as_database_error()
                .and_then(|error| error.code())
                .is_some_and(|code| matches!(code.as_ref(), "40001" | "40P01" | "55P03")),
            _ => false,
        }
    }

    pub(crate) fn preview_version_conflict(preview_id: i64, expected: i64, actual: i64) -> Self {
        Self::PreviewVersionConflict {
            preview_id,
            expected,
            actual,
        }
    }

    pub(crate) fn preview_selection_conflict(expected: &str, actual: &str) -> Self {
        Self::PreviewSelectionConflict {
            expected: expected.to_string(),
            actual: actual.to_string(),
        }
    }

    pub(crate) fn import_session_version_conflict(
        session_id: &str,
        expected: i64,
        actual: i64,
    ) -> Self {
        Self::ImportSessionVersionConflict {
            session_id: session_id.to_string(),
            expected,
            actual,
        }
    }
}
