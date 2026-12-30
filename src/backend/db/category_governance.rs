//! Reversible legacy-category retirement; ordinary category CRUD does not own this policy.
use sqlx::{postgres::PgRow, Row};

use crate::{
    category_reference_coordination::LEGACY_PRESET_ROOT_SCOPE, DbError, DbResult, PostgresPool,
};

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyPresetReview {
    pub id: i64,
    pub name: String,
    pub version: i64,
    pub hidden: bool,
    pub references: i64,
    pub can_hide: bool,
}

// A reversible hide retains IDs, amounts, historical classification and all references.
const LEGACY_PRESET_VISIBILITY: &str =
    "AND (c.is_active OR c.metadata->>'preset_review_hidden'='true')";

// Cross-domain reference projection shared by advisory review and the locked command.
const CATEGORY_REFERENCE_COUNT: &str = r#"
    (SELECT COUNT(*) FROM categories WHERE parent_id=c.id) +
    (SELECT COUNT(*) FROM bills WHERE category_id=c.id) +
    (SELECT COUNT(*) FROM category_rules WHERE category_id=c.id) +
    (SELECT COUNT(*) FROM import_preview_rows WHERE category_id=c.id) +
    (SELECT COUNT(*) FROM import_learning_suggestions WHERE suggested_category_id=c.id) +
    (SELECT COUNT(*) FROM budgets WHERE user_id=c.user_id AND
       (category=c.name OR metadata->>'category_id'=c.id::text)) +
    (SELECT COUNT(*) FROM transaction_templates WHERE user_id=c.user_id AND category_id=c.id::text)
"#;

fn legacy_preset_from_row(row: PgRow) -> DbResult<LegacyPresetReview> {
    let references: i64 = row.try_get("reference_count")?;
    let hidden: bool = row.try_get("hidden")?;
    Ok(LegacyPresetReview {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        version: row.try_get("version")?,
        hidden,
        references,
        can_hide: !hidden && references == 0,
    })
}

pub async fn review_postgres_legacy_presets(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<Vec<LegacyPresetReview>> {
    let sql = format!(
        "SELECT c.id,c.name,c.version,NOT c.is_active AS hidden, ({CATEGORY_REFERENCE_COUNT}) AS reference_count {LEGACY_PRESET_ROOT_SCOPE} {LEGACY_PRESET_VISIBILITY} ORDER BY c.id"
    );
    sqlx::query(&sql)
        .bind(user_id)
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(legacy_preset_from_row)
        .collect()
}

pub async fn repair_postgres_legacy_preset(
    pool: &PostgresPool,
    user_id: i64,
    id: i64,
    expected_version: i64,
    hide: bool,
) -> DbResult<bool> {
    if id <= 0 || expected_version <= 0 {
        return Err(DbError::InvalidOperation(
            "positive category id and expectedVersion required".into(),
        ));
    }
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    // Acquire the row lock before taking the reference snapshot. A single SELECT with
    // count subqueries and FOR UPDATE can miss a reference committed while it waits.
    let lock = format!(
        "SELECT c.version,NOT c.is_active AS hidden {LEGACY_PRESET_ROOT_SCOPE} {LEGACY_PRESET_VISIBILITY} AND c.id=$2 FOR UPDATE OF c"
    );
    let Some((version, hidden)) = sqlx::query_as::<_, (i64, bool)>(&lock)
        .bind(user_id)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(false);
    };
    if version != expected_version || hide == hidden {
        return Ok(false);
    }
    if hide {
        let references = format!(
            "SELECT ({CATEGORY_REFERENCE_COUNT}) FROM categories c WHERE c.user_id=$1 AND c.id=$2"
        );
        let count = sqlx::query_scalar::<_, i64>(&references)
            .bind(user_id)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        if count > 0 {
            return Ok(false);
        }
    }
    sqlx::query(
        r#"UPDATE categories SET is_active=$1,version=version+1,updated_at=now(),
        metadata=jsonb_set(metadata,'{preset_review_hidden}',to_jsonb($2::boolean)) WHERE id=$3 AND user_id=$4"#,
    )
    .bind(!hide)
    .bind(hide)
    .bind(id)
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}
