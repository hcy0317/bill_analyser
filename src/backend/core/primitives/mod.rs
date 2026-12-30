// 中文导读：核心业务合同层，负责把金额、时间、分类、导入、匹配、预算、统计等规则从 HTTP/DB 细节中隔离。
// 维护重点：在这里记录跨路由复用的业务不变式，避免 handler 或 repository 重复推导。
// 不变式：金额单位、用户可见类型和API payload 在进入或离开本层时必须显式转换。

pub mod auth;
pub mod currency;
pub mod date_time;
pub mod ids;
pub mod money;
pub mod pagination;
pub mod sorting;
pub mod transaction_type;

pub use auth::AuthContext;
pub use currency::CurrencyCode;
pub use date_time::{
    is_bill_calendar_date, normalize_bill_date_text,
    normalize_bill_date_text_with_calendar_witness, parse_bill_datetime, BillDateTime,
    UnixTimestampSeconds, UtcOffsetMinutes,
};
pub use ids::{EntityId, UserId};
pub use money::Money;
pub use pagination::Pagination;
pub use sorting::{SortField, SortOrder};
pub use transaction_type::TransactionType;
