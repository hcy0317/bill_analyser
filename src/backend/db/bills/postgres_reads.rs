// 中文导读：PostgreSQL bills 读仓储，负责 当前交易列表与详情投影。
// 维护重点：金额从 PostgreSQL 分直接投影为显式 cents 字段，handler 不复制 SQL。
// 不变式：所有查询必须按 user_id 过滤且忽略 is_deleted，不允许回退 non-Postgres。

use std::collections::BTreeMap;

use bill_analyser_core::adapters::transaction::{
    validate_batch_route_update_fields, ReconciliationBill, ReconciliationCategoryRecord,
};
use bill_analyser_core::{
    derive_ledger_balance_effects, parse_bill_datetime, LedgerBalanceInput, LedgerEntry,
    LedgerEntryPage, LedgerListQuery, LedgerTag, Money, TransactionType, UserId,
};
use chrono::{DateTime, Utc};
use serde_json::{json, Map, Number, Value};
use sqlx::{postgres::PgRow, PgExecutor, Postgres, QueryBuilder, Row};

use super::calculate_bill_hash_from_record;
use crate::bills::{AccountTransactionsClearResult, AccountTransactionsMoveResult};
use crate::category_path::{
    category_names_from_postgres_path, push_postgres_bill_main_category_expr,
    push_postgres_bill_sub_category_expr,
};
use crate::{
    AccountBalanceDiscrepancy, BatchUpdateBillsResult, BillCategoryFilter, BillCreateDraft,
    BillFilters, BillPage, BillRecord, BillUpdateDraft, DbError, DbResult, PostgresPool,
    PostgresReconciliationBillRow, PostgresReconciliationBillWindows, SyncAllAccountBalancesResult,
};

include!("postgres_reads/types.rs");
include!("postgres_reads/category_queries.rs");
include!("postgres_reads/category_refresh.rs");
include!("postgres_reads/query.rs");
include!("postgres_reads/ledger_query.rs");
include!("postgres_reads/tags_accounts.rs");
include!("postgres_reads/create.rs");
include!("postgres_reads/update.rs");
include!("postgres_reads/delete.rs");
include!("postgres_reads/balance_effects.rs");
include!("postgres_reads/account_balance_sync.rs");
include!("postgres_reads/account_transaction_mutations.rs");
include!("postgres_reads/mutation_types.rs");
include!("postgres_reads/mutation_prepare.rs");
include!("postgres_reads/tags.rs");
include!("postgres_reads/mutation_sql.rs");
include!("postgres_reads/mutation_value_helpers.rs");
include!("postgres_reads/filters.rs");
include!("postgres_reads/row_mapping.rs");
include!("postgres_reads/value_helpers.rs");
#[cfg(test)]
include!("postgres_reads/tests.rs");
