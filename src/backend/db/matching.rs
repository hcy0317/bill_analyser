// 中文导读：Postgres-only matching facade，导出当前 HTTP 层需要的查询/写入入口和请求 DTO。
// 维护重点：不再包含 non-Postgres schema/actions/reconciliation projection；所有运行态读写都走 Postgres。
// 不变式：正式转账审核在事务内重验账单与账户版本，不新增账务；未支持的候选类型仍明确拒绝。

use bill_analyser_core::UserId;

use crate::{
    DbError, ImportPreviewExpectedState, ImportPreviewLearningApply,
    ImportPreviewRecurringCandidate,
};

pub mod postgres_reads;
pub(crate) mod transfer_accounting;
mod transfer_allocation_capacity;
mod transfer_allocation_reads;
mod transfer_allocation_revoke;
pub use transfer_allocation_reads::query_postgres_transfer_allocation_context;
mod transfer_allocations;
mod transfer_settlements;
pub use transfer_settlements::TransferSettlementCommand;
mod transfer_candidates;
pub use transfer_allocation_revoke::revoke_postgres_transfer_allocation;
pub use transfer_allocations::{
    accept_postgres_transfer_allocation, TransferAllocationCommand, TransferAllocationMemberCommand,
};
mod transfer_path_evidence;
mod transfer_path_reads;
mod transfer_paths;
mod transfer_relation_commands;
mod transfer_relation_mapping;
mod transfer_relations;
pub use transfer_allocation_revoke::revoke_postgres_transfer_path;
pub use transfer_path_evidence::TransferPathSelection;
pub use transfer_path_reads::query_postgres_transfer_path_context;
pub use transfer_paths::{accept_postgres_transfer_path, TransferPathCommand};
pub use transfer_relation_mapping::map_postgres_legacy_transfer_pairs;
mod transfer_reviews;
pub use transfer_reviews::{
    clear_postgres_transfer_candidate_suppression, review_postgres_transfer_candidate,
    TransferCandidateVersions,
};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MatchingRuntimeError {
    #[error("{0}")]
    Precondition(String),
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Db(String),
}

impl MatchingRuntimeError {
    #[tracing::instrument(level = "debug", skip_all)]
    pub fn status_code(&self) -> u16 {
        match self {
            Self::Precondition(_) => 428,
            Self::BadRequest(_) => 400,
            Self::NotFound(_) => 404,
            Self::Conflict(_) => 409,
            Self::Db(_) => 500,
        }
    }

    #[tracing::instrument(level = "debug", skip_all)]
    pub fn message(&self) -> &str {
        match self {
            Self::Precondition(message)
            | Self::BadRequest(message)
            | Self::NotFound(message)
            | Self::Conflict(message)
            | Self::Db(message) => message,
        }
    }
}

impl From<DbError> for MatchingRuntimeError {
    fn from(error: DbError) -> Self {
        Self::Db(error.to_string())
    }
}

pub type MatchingResult<T> = Result<T, MatchingRuntimeError>;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MatchingPairExpectedState {
    #[serde(rename = "expectedPairVersion")]
    pub pair_version: i64,
    #[serde(rename = "expectedGroupVersion", default)]
    pub group_version: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReconciliationCandidateFilters {
    pub session_id: Option<String>,
    pub preview_id: Option<i64>,
    pub existing_bill_id: Option<i64>,
    pub candidate_type: Option<String>,
    pub status: Option<String>,
    pub limit: i64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PreviewMatchingActionRequest {
    pub expected_state: Option<ImportPreviewExpectedState>,
    pub response_mode_preview_item: bool,
    pub reviewed_type: Option<String>,
    pub recurring_id: Option<i64>,
    pub recurring_candidate_count: i64,
    pub recurring_candidate: Option<ImportPreviewRecurringCandidate>,
    pub learning_apply: Option<ImportPreviewLearningApply>,
}

#[tracing::instrument(level = "debug", skip_all)]
pub fn _matching_user_id_marker(_user_id: UserId) {}
