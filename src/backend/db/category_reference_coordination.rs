//! Transaction coordination for legacy preset references not protected by a category FK.
use sqlx::{Postgres, Transaction};

use crate::DbResult;

pub(crate) const LEGACY_PRESET_ROOT_SCOPE: &str = r#"
FROM categories c
WHERE c.user_id=$1 AND c.parent_id IS NULL
  AND c.metadata->>'source'='register_preset'
"#;

/// Budget names are compared exactly as in the retirement reference check;
/// lock every such root, not an arbitrary match when old names are ambiguous.
/// The lock joins the reference write to retirement without changing which
/// names can be stored. Use the same transaction as the eventual write.
pub(crate) async fn lock_legacy_budget_category_reference_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    category_name: Option<&str>,
) -> DbResult<()> {
    let Some(name) = category_name else {
        return Ok(());
    };
    let sql = format!(
        "SELECT c.id {LEGACY_PRESET_ROOT_SCOPE} AND c.name=$2 ORDER BY c.id FOR KEY SHARE OF c"
    );
    sqlx::query_scalar::<_, i64>(&sql)
        .bind(user_id)
        .bind(name)
        .fetch_all(&mut **tx)
        .await?;
    Ok(())
}

/// Match the exact decimal string used by retirement; do not reinterpret
/// historical text such as a prefixed ID or a zero-padded value.
pub(crate) async fn lock_legacy_template_category_reference_on_tx(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    category_id_text: Option<&str>,
) -> DbResult<()> {
    let Some(category_id) = category_id_text
        .and_then(|text| text.parse::<i64>().ok().filter(|id| id.to_string() == text))
    else {
        return Ok(());
    };
    let sql = format!("SELECT c.id {LEGACY_PRESET_ROOT_SCOPE} AND c.id=$2 FOR KEY SHARE OF c");
    sqlx::query_scalar::<_, i64>(&sql)
        .bind(user_id)
        .bind(category_id)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(())
}
