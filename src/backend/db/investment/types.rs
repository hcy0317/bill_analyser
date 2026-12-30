use bill_analyser_core::{RuntimeError, UserId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum InvestmentError {
    #[error("{0}")]
    Invalid(String),
    #[error("Investment record not found")]
    NotFound,
    #[error("Investment record changed; reload before retrying")]
    Conflict,
    #[error("{0}")]
    Contract(#[from] RuntimeError),
    #[error("Investment database error")]
    Database(#[from] sqlx::Error),
}

pub type InvestmentResult<T> = Result<T, InvestmentError>;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InvestmentScopeDraft {
    pub name: String,
    pub account_ids: Vec<i64>,
    pub currency: String,
    pub start_time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InvestmentScopeRecord {
    pub id: i64,
    pub name: String,
    pub account_ids: Vec<i64>,
    pub currency: String,
    pub start_time: i64,
    pub version: i64,
    pub closed_at: Option<i64>,
}

pub(super) fn user_key(user: UserId) -> InvestmentResult<i64> {
    i64::try_from(user.get()).map_err(|_| InvestmentError::Invalid("invalid user id".to_owned()))
}

pub(super) fn timestamp(value: i64) -> InvestmentResult<DateTime<Utc>> {
    DateTime::from_timestamp(value, 0)
        .ok_or_else(|| InvestmentError::Invalid("invalid investment timestamp".to_owned()))
}
