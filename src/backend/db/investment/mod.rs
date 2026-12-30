//! Investment reporting evidence is owned here; ledger amounts are read-only.

mod closure;
mod fees;
mod reports;
mod scopes;
mod snapshots;
mod types;

pub use closure::{
    close_investment_scope, close_investment_scope_with_offset, reopen_investment_scope,
    InvestmentCloseRequest,
};
pub use fees::{remove_investment_fee, set_investment_fee, InvestmentFeeView};
pub use reports::{get_investment_report, get_investment_report_with_offset, InvestmentReport};
pub use scopes::{create_investment_scope, delete_investment_scope, list_investment_scopes};
pub use snapshots::{
    delete_investment_snapshot, put_investment_snapshot, InvestmentSnapshot,
    InvestmentSnapshotDraft,
};
pub use types::{InvestmentError, InvestmentResult, InvestmentScopeDraft, InvestmentScopeRecord};
