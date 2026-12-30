// 中文导读：PostgreSQL taxonomy 仓储 facade，按账户、分类、规则、标签、模板与映射 helper 聚合功能文件。
// 维护重点：这里保持原有 public 函数路径和 user-scope SQL 合同；新增逻辑优先落到对应功能子文件。
// 不变式：只读/写路径必须按 user_id 过滤；金额字段从 Postgres 分显式投影为当前 cents DTO。

use std::collections::BTreeSet;

use bill_analyser_core::account_rules::{
    AccountRuleMatch, AccountRuleMatchContext, DEFAULT_FIELD_SCOPES,
};
use chrono::{DateTime, Utc};
use serde_json::{json, Map, Number, Value};
use sqlx::{postgres::PgRow, Postgres, QueryBuilder, Row, Transaction};

use crate::category_path::{
    category_names_from_postgres_path, push_postgres_bill_main_category_expr,
    push_postgres_bill_sub_category_expr,
};
use crate::{
    auth_registration::{
        RegisterDefaultSeedSummary, DEFAULT_DAILY_CATEGORIES, DEFAULT_DAILY_CATEGORY_RULES,
    },
    stored_rule_expression::{
        encode_rule_expression, rule_management_expression_text as rule_expression_string,
        rule_management_regex_enabled as rule_expression_regex_enabled, value_truthy,
    },
    taxonomy::{
        account_rules::AccountRuleRecord,
        accounts::{AccountDisplayOrder, AccountProfilePatch, AccountRecord, SubAccountEdit},
        categories::{CategoryRecord, CategoryStatistic},
        category_rules::CategoryRuleRecord,
        tags::{TagDisplayOrder, TagRecord},
        templates::{TemplateDisplayOrder, TemplateRecord},
    },
    DbError, DbResult, PostgresPool,
};

include!("postgres_reads/accounts.rs");
include!("postgres_reads/account_transactions.rs");

// Preserve taxonomy entry points while the ledger owns the bill mutations.
pub use crate::bills::postgres_reads::{
    clear_postgres_account_transactions, move_all_postgres_account_transactions,
    refresh_postgres_bill_categories,
};
include!("postgres_reads/categories.rs");
pub use crate::category_governance::{
    repair_postgres_legacy_preset, review_postgres_legacy_presets, LegacyPresetReview,
};
include!("postgres_reads/category_rules.rs");
include!("postgres_reads/learning_rules.rs");
include!("postgres_reads/learning_suggestions.rs");
include!("postgres_reads/account_rules.rs");
include!("postgres_reads/tags.rs");
include!("postgres_reads/templates.rs");
include!("postgres_reads/row_mapping.rs");
include!("postgres_reads/template_helpers.rs");
include!("postgres_reads/account_helpers.rs");
include!("postgres_reads/category_helpers.rs");
include!("postgres_reads/rule_helpers.rs");
#[cfg(test)]
include!("postgres_reads/tests.rs");
