//! One physical writer for category row creation and replacement. Adapters
//! retain their own request decoding, user intent, and transaction envelope.
use serde_json::Value;
use sqlx::{PgExecutor, Row};

use crate::DbResult;

pub(super) struct CategoryRowWrite {
    pub parent_id: Option<i64>,
    pub name: String,
    pub category_type: Option<String>,
    pub path: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub display_order: i32,
    pub is_active: bool,
    pub metadata: Value,
}

pub(super) struct CategoryIdentity {
    pub id: i64,
    pub name: String,
    pub path: Option<String>,
}

pub(super) async fn load_category_identities<'a>(
    executor: impl PgExecutor<'a>,
    user_id: i64,
) -> DbResult<Vec<CategoryIdentity>> {
    sqlx::query("SELECT id, name, path FROM categories WHERE user_id = $1 ORDER BY id")
        .bind(user_id)
        .fetch_all(executor)
        .await?
        .into_iter()
        .map(|row| {
            Ok(CategoryIdentity {
                id: row.try_get("id")?,
                name: row.try_get("name")?,
                path: row.try_get("path")?,
            })
        })
        .collect()
}

pub(super) async fn insert_category_row<'a>(
    executor: impl PgExecutor<'a>,
    user_id: i64,
    row: CategoryRowWrite,
) -> DbResult<i64> {
    let id = sqlx::query_scalar(
        r#"
        INSERT INTO categories (user_id, parent_id, name, category_type, path,
            icon, color, display_order, is_active, metadata)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(row.parent_id)
    .bind(row.name)
    .bind(row.category_type)
    .bind(row.path)
    .bind(row.icon)
    .bind(row.color)
    .bind(row.display_order)
    .bind(row.is_active)
    .bind(row.metadata)
    .fetch_one(executor)
    .await?;
    Ok(id)
}

pub(super) async fn update_category_row<'a>(
    executor: impl PgExecutor<'a>,
    user_id: i64,
    id: i64,
    row: CategoryRowWrite,
) -> DbResult<bool> {
    let result = sqlx::query(
        r#"
        UPDATE categories
        SET parent_id = $1, name = $2, category_type = $3, path = $4, icon = $5,
            color = $6, display_order = $7, is_active = $8, metadata = $9,
            updated_at = now(), version = version + 1
        WHERE id = $10 AND user_id = $11
        "#,
    )
    .bind(row.parent_id)
    .bind(row.name)
    .bind(row.category_type)
    .bind(row.path)
    .bind(row.icon)
    .bind(row.color)
    .bind(row.display_order)
    .bind(row.is_active)
    .bind(row.metadata)
    .bind(id)
    .bind(user_id)
    .execute(executor)
    .await?;
    Ok(result.rows_affected() > 0)
}
