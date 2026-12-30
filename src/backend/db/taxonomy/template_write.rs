//! Authoritative PostgreSQL writer for a complete template row. Adapters own
//! payload defaults and reference remapping, not SQL or lock ordering.
use serde_json::Value;
use sqlx::{Postgres, Transaction};

use crate::DbResult;

pub(super) struct TemplateRowWrite<'a> {
    pub name: &'a str,
    pub description: Option<&'a str>,
    pub transaction_type: Option<&'a str>,
    pub category_id: Option<&'a str>,
    pub source_account_id: Option<&'a str>,
    pub destination_account_id: Option<&'a str>,
    pub source_amount_minor_units: i64,
    pub destination_amount_minor_units: i64,
    pub hide_amount: bool,
    pub tag_ids: &'a Value,
    pub comment: Option<&'a str>,
    pub scheduled_frequency_type: Option<i32>,
    pub scheduled_frequency: Option<&'a str>,
    pub scheduled_start_date: Option<&'a str>,
    pub scheduled_end_date: Option<&'a str>,
    pub scheduled_next_date: Option<&'a str>,
    pub enabled: bool,
    pub auto_create: bool,
    pub display_order: i32,
    pub hidden: bool,
    pub utc_offset: i32,
}

pub(super) async fn insert_template_row(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    template_type: i32,
    values: TemplateRowWrite<'_>,
) -> DbResult<i64> {
    crate::category_reference_coordination::lock_legacy_template_category_reference_on_tx(
        tx,
        user_id,
        values.category_id,
    )
    .await?;
    let id = sqlx::query_scalar(
        r#"
        INSERT INTO transaction_templates (
            user_id, template_type, name, description, transaction_type,
            category_id, source_account_id, destination_account_id,
            source_amount_minor_units, destination_amount_minor_units,
            hide_amount, tag_ids, comment, scheduled_frequency_type,
            scheduled_frequency, scheduled_start_date, scheduled_end_date,
            scheduled_next_date, enabled, auto_create, display_order, hidden,
            utc_offset
        )
        VALUES (
            $1, $2, $3, $4, $5,
            $6, $7, $8,
            $9, $10,
            $11, $12, $13, $14,
            $15, $16, $17,
            $18, $19, $20, $21, $22,
            $23
        )
        RETURNING id
        "#,
    )
    .bind(user_id)
    .bind(template_type)
    .bind(values.name)
    .bind(values.description)
    .bind(values.transaction_type)
    .bind(values.category_id)
    .bind(values.source_account_id)
    .bind(values.destination_account_id)
    .bind(values.source_amount_minor_units)
    .bind(values.destination_amount_minor_units)
    .bind(values.hide_amount)
    .bind(values.tag_ids)
    .bind(values.comment)
    .bind(values.scheduled_frequency_type)
    .bind(values.scheduled_frequency)
    .bind(values.scheduled_start_date)
    .bind(values.scheduled_end_date)
    .bind(values.scheduled_next_date)
    .bind(values.enabled)
    .bind(values.auto_create)
    .bind(values.display_order)
    .bind(values.hidden)
    .bind(values.utc_offset)
    .fetch_one(&mut **tx)
    .await?;
    Ok(id)
}

pub(super) async fn update_template_row(
    tx: &mut Transaction<'_, Postgres>,
    user_id: i64,
    template_type: i32,
    template_id: i64,
    values: TemplateRowWrite<'_>,
    write_enabled: bool,
) -> DbResult<bool> {
    crate::category_reference_coordination::lock_legacy_template_category_reference_on_tx(
        tx,
        user_id,
        values.category_id,
    )
    .await?;
    let result = sqlx::query(
        r#"
        UPDATE transaction_templates
        SET name = $1,
            description = $2,
            transaction_type = $3,
            category_id = $4,
            source_account_id = $5,
            destination_account_id = $6,
            source_amount_minor_units = $7,
            destination_amount_minor_units = $8,
            hide_amount = $9,
            tag_ids = $10,
            comment = $11,
            scheduled_frequency_type = $12,
            scheduled_frequency = $13,
            scheduled_start_date = $14,
            scheduled_end_date = $15,
            scheduled_next_date = $16,
            enabled = CASE WHEN $25 THEN $17 ELSE enabled END,
            auto_create = $18,
            display_order = $19,
            hidden = $20,
            utc_offset = $21,
            updated_at = now(),
            version = version + 1
        WHERE id = $22 AND user_id = $23 AND template_type = $24
        "#,
    )
    .bind(values.name)
    .bind(values.description)
    .bind(values.transaction_type)
    .bind(values.category_id)
    .bind(values.source_account_id)
    .bind(values.destination_account_id)
    .bind(values.source_amount_minor_units)
    .bind(values.destination_amount_minor_units)
    .bind(values.hide_amount)
    .bind(values.tag_ids)
    .bind(values.comment)
    .bind(values.scheduled_frequency_type)
    .bind(values.scheduled_frequency)
    .bind(values.scheduled_start_date)
    .bind(values.scheduled_end_date)
    .bind(values.scheduled_next_date)
    .bind(values.enabled)
    .bind(values.auto_create)
    .bind(values.display_order)
    .bind(values.hidden)
    .bind(values.utc_offset)
    .bind(template_id)
    .bind(user_id)
    .bind(template_type)
    .bind(write_enabled)
    .execute(&mut **tx)
    .await?;
    Ok(result.rows_affected() > 0)
}
