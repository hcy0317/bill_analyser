// 中文导读：PostgreSQL account DTO。账户仓储读写在 `taxonomy::postgres_reads`。

use serde_json::{Map, Value};

pub type AccountRecord = Map<String, Value>;

/// Mutable account details, deliberately excluding balances, currency and parent identity.
#[derive(Debug, Default)]
pub struct AccountProfilePatch {
    pub name: Option<String>,
    pub account_type: Option<i64>,
    pub hidden: Option<bool>,
    pub display_order: Option<i32>,
    pub category: Option<i64>,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub comment: Option<String>,
    pub credit_card_statement_date: Option<Option<i64>>,
}

#[derive(Debug)]
pub enum SubAccountEdit {
    Update { id: i64, patch: AccountProfilePatch },
    Create(Value),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountDisplayOrder {
    pub account_id: i64,
    pub display_order: i64,
}

pub use crate::bills::{AccountTransactionsClearResult, AccountTransactionsMoveResult};
