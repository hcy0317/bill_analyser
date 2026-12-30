// 中文导读：PostgreSQL repository 层，负责运行态设置与 OCR 配置。
// 维护重点：配置保存在 user-scoped settings 表，不再初始化或读取 non-Postgres app_settings。
// 不变式：设置 key 必须非空；OCR provider 必须通过 core 合同校验。

use std::collections::BTreeMap;

use bill_analyser_core::{
    normalize_ocr_config, validate_llm_vision_base_url, OcrConfigContract,
    NETWORK_OCR_PROVIDER_NAME, OCR_AVAILABLE_PROVIDERS, OCR_DISABLED_PROVIDER_NAME,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::Row;

use crate::{DbError, DbResult, PostgresPool};

pub const OCR_CONFIG_SETTING_KEY: &str = "receipt_ocr_config";
const PARSER_DEFAULT_ACCOUNT_KEY_PREFIX: &str = "import_parser_default_account:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettingDraft {
    pub key: String,
    pub value: String,
    pub value_type: String,
    pub description: Option<String>,
    pub is_encrypted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettingRow {
    pub id: i64,
    pub key: String,
    pub value: Option<String>,
    pub value_type: String,
    pub description: Option<String>,
    pub is_encrypted: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[tracing::instrument(level = "debug", skip_all)]
pub async fn get_postgres_app_setting(
    pool: &PostgresPool,
    user_id: i64,
    key: &str,
) -> DbResult<Option<String>> {
    let row = get_postgres_app_setting_value(pool, user_id, key).await?;
    Ok(row.map(|value| value.to_string()))
}

#[tracing::instrument(level = "debug", skip_all)]
pub async fn get_postgres_app_setting_row(
    pool: &PostgresPool,
    user_id: i64,
    key: &str,
) -> DbResult<Option<AppSettingRow>> {
    let normalized_key = normalize_setting_key(key)?;
    let row = sqlx::query(
        "
        SELECT id, key, value, sensitive, created_at, updated_at
        FROM settings
        WHERE user_id = $1 AND key = $2
        ",
    )
    .bind(user_id)
    .bind(normalized_key)
    .fetch_optional(pool)
    .await?;

    row.map(|row| {
        let value: Value = row.try_get("value")?;
        let sensitive: bool = row.try_get("sensitive")?;
        Ok(AppSettingRow {
            id: row.try_get("id")?,
            key: row.try_get("key")?,
            value: Some(value.to_string()),
            value_type: "json".to_string(),
            description: None,
            is_encrypted: sensitive,
            created_at: timestamp_text(&row, "created_at")?,
            updated_at: timestamp_text(&row, "updated_at")?,
        })
    })
    .transpose()
}

#[tracing::instrument(level = "debug", skip_all)]
pub async fn set_postgres_app_setting(
    pool: &PostgresPool,
    user_id: i64,
    draft: &AppSettingDraft,
) -> DbResult<bool> {
    let key = normalize_setting_key(&draft.key)?;
    if key.starts_with(PARSER_DEFAULT_ACCOUNT_KEY_PREFIX) {
        return Err(DbError::InvalidOperation(
            "parser default accounts require the dedicated settings writer".into(),
        ));
    }
    let value = parse_setting_json(&draft.value)?;
    upsert_postgres_app_setting(pool, user_id, &key, value, draft.is_encrypted).await?;
    Ok(true)
}

async fn upsert_postgres_app_setting<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    user_id: i64,
    key: &str,
    value: Value,
    sensitive: bool,
) -> DbResult<()> {
    sqlx::query(
        "
        INSERT INTO settings (user_id, key, value, sensitive, created_at, updated_at)
        VALUES ($1, $2, $3, $4, now(), now())
        ON CONFLICT (user_id, key) DO UPDATE SET
            value = EXCLUDED.value,
            sensitive = EXCLUDED.sensitive,
            updated_at = now(),
            version = settings.version + 1
        ",
    )
    .bind(user_id)
    .bind(key)
    .bind(value)
    .bind(sensitive)
    .execute(executor)
    .await?;
    Ok(())
}

/// Loads configured defaults by parser ID. Callers still use their current active account catalog.
#[tracing::instrument(level = "debug", skip_all)]
pub async fn load_postgres_parser_default_accounts(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<BTreeMap<String, i64>> {
    let rows = sqlx::query_as::<_, (String, Value)>(
        "SELECT key, value FROM settings WHERE user_id = $1 AND starts_with(key, $2)",
    )
    .bind(user_id)
    .bind(PARSER_DEFAULT_ACCOUNT_KEY_PREFIX)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(key, value)| parser_default_account_from_setting(&key, &value))
        .collect())
}

/// Changes one parser default; `None` clears it even when its old account no longer exists.
#[tracing::instrument(level = "debug", skip_all)]
pub async fn store_postgres_parser_default_account(
    pool: &PostgresPool,
    user_id: i64,
    parser_id: &str,
    account_id: Option<i64>,
) -> DbResult<()> {
    let key = parser_default_account_key(parser_id)?;
    if account_id.is_some_and(|id| id <= 0) {
        return Err(DbError::InvalidOperation(
            "parser default account ID must be positive".into(),
        ));
    }

    let mut tx = pool.begin().await?;
    if let Some(account_id) = account_id {
        // Hold the account active and owned until the setting write commits.
        let account = sqlx::query_scalar::<_, i64>(
            "SELECT id FROM accounts WHERE id = $1 AND user_id = $2 AND is_active FOR SHARE",
        )
        .bind(account_id)
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?;
        if account.is_none() {
            return Err(DbError::InvalidOperation(
                "parser default account must be an active account owned by the user".into(),
            ));
        }
        upsert_postgres_app_setting(&mut *tx, user_id, &key, json!(account_id), false).await?;
    } else {
        sqlx::query("DELETE FROM settings WHERE user_id = $1 AND key = $2")
            .bind(user_id)
            .bind(&key)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

fn parser_default_account_key(parser_id: &str) -> DbResult<String> {
    let parser = bill_analyser_parsers::find_dedicated_parser_info(parser_id)
        .ok_or_else(|| DbError::InvalidOperation("invalid parser ID".into()))?;
    Ok(format!("{PARSER_DEFAULT_ACCOUNT_KEY_PREFIX}{}", parser.id))
}

fn parser_default_account_from_setting(key: &str, value: &Value) -> Option<(String, i64)> {
    let parser_id = key.strip_prefix(PARSER_DEFAULT_ACCOUNT_KEY_PREFIX)?;
    let parser = bill_analyser_parsers::find_dedicated_parser_info(parser_id)?;
    let account_id = value.as_i64()?;
    (account_id > 0).then(|| (parser.id.to_owned(), account_id))
}

#[tracing::instrument(level = "debug", skip_all)]
pub async fn load_postgres_ocr_config_setting(
    pool: &PostgresPool,
    user_id: i64,
) -> DbResult<OcrConfigContract> {
    let stored = get_postgres_app_setting_value(pool, user_id, OCR_CONFIG_SETTING_KEY).await?;
    Ok(normalize_ocr_config(stored.as_ref()))
}

#[tracing::instrument(level = "debug", skip_all)]
pub fn normalize_ocr_config_for_storage(value: Option<&Value>) -> DbResult<OcrConfigContract> {
    let object = value.and_then(Value::as_object);
    let provider = object
        .and_then(|item| item.get("provider"))
        .and_then(Value::as_str)
        .unwrap_or(OCR_DISABLED_PROVIDER_NAME);
    validate_ocr_provider(provider)?;
    let config = normalize_ocr_config(value);
    if config.provider == NETWORK_OCR_PROVIDER_NAME {
        validate_llm_vision_base_url(&config.base_url).map_err(DbError::InvalidOperation)?;
    }
    if config.provider == "remote_http_ocr" {
        bill_analyser_core::ai_ocr_llm::validate_remote_ocr_base_url(&config.base_url)
            .map_err(DbError::InvalidOperation)?;
    }
    Ok(config)
}

#[tracing::instrument(level = "debug", skip_all)]
pub async fn store_postgres_ocr_config_setting(
    pool: &PostgresPool,
    user_id: i64,
    value: Option<&Value>,
) -> DbResult<OcrConfigContract> {
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "runtime",
        operation = "store_postgres_ocr_config_setting",
        "business operation entered"
    );
    let mut merged_value = value.cloned().unwrap_or_else(|| json!({}));
    let preserve_existing = merged_value
        .get("credential_config")
        .and_then(|credential| credential.get("preserve_existing"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if preserve_existing {
        let existing = load_postgres_ocr_config_setting(pool, user_id).await?;
        let incoming_provider = merged_value
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or(OCR_DISABLED_PROVIDER_NAME)
            .trim()
            .to_ascii_lowercase();
        if incoming_provider == existing.provider {
            if let Some(object) = merged_value.as_object_mut() {
                object.insert("credential_config".to_string(), existing.credential_config);
            }
        }
    }
    let config = normalize_ocr_config_for_storage(Some(&merged_value))?;
    let stored_value = json!({
        "provider": config.provider,
        "lang": config.lang,
        "model": config.model,
        "base_url": config.base_url,
        "parameters": config.parameters,
        "credential_config": config.credential_config,
    })
    .to_string();
    set_postgres_app_setting(
        pool,
        user_id,
        &AppSettingDraft {
            key: OCR_CONFIG_SETTING_KEY.to_string(),
            value: stored_value,
            value_type: "json".to_string(),
            description: Some("Receipt OCR runtime configuration".to_string()),
            is_encrypted: false,
        },
    )
    .await?;
    Ok(config)
}

async fn get_postgres_app_setting_value(
    pool: &PostgresPool,
    user_id: i64,
    key: &str,
) -> DbResult<Option<Value>> {
    let normalized_key = normalize_setting_key(key)?;
    let row = sqlx::query("SELECT value FROM settings WHERE user_id = $1 AND key = $2")
        .bind(user_id)
        .bind(normalized_key)
        .fetch_optional(pool)
        .await?;
    row.map(|row| row.try_get("value"))
        .transpose()
        .map_err(Into::into)
}

#[tracing::instrument(level = "debug", skip_all)]
fn normalize_setting_key(key: &str) -> DbResult<String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err(DbError::InvalidOperation(
            "app setting key cannot be empty".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

fn parse_setting_json(value: &str) -> DbResult<Value> {
    serde_json::from_str(value).map_err(|error| {
        DbError::InvalidOperation(format!("app setting value must be valid JSON: {error}"))
    })
}

#[tracing::instrument(level = "debug", skip_all)]
fn validate_ocr_provider(provider: &str) -> DbResult<()> {
    let normalized = provider.trim().to_lowercase();
    let provider_name = if normalized.is_empty() || matches!(normalized.as_str(), "none" | "off") {
        OCR_DISABLED_PROVIDER_NAME
    } else {
        normalized.as_str()
    };
    if provider_name == OCR_DISABLED_PROVIDER_NAME
        || OCR_AVAILABLE_PROVIDERS.contains(&provider_name)
    {
        Ok(())
    } else {
        Err(DbError::InvalidOperation(
            "unknown OCR provider".to_string(),
        ))
    }
}

fn timestamp_text(row: &sqlx::postgres::PgRow, column: &str) -> sqlx::Result<String> {
    row.try_get::<chrono::DateTime<chrono::Utc>, _>(column)
        .map(|value| value.to_rfc3339())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parser_default_settings_keep_exact_ids_in_independent_keys() {
        let defaults: BTreeMap<_, _> = [("cmb_debit", 42), ("bocom_credit", 19)]
            .into_iter()
            .map(|(parser_id, account_id)| {
                let key = parser_default_account_key(parser_id).unwrap();
                parser_default_account_from_setting(&key, &json!(account_id)).unwrap()
            })
            .collect();
        assert_eq!(
            defaults,
            BTreeMap::from([("bocom_credit".into(), 19), ("cmb_debit".into(), 42)])
        );
        for parser_id in [
            "",
            " ",
            " cmb_debit",
            "CMB_DEBIT",
            "auto",
            "generic",
            "招商银行",
        ] {
            assert!(matches!(
                parser_default_account_key(parser_id),
                Err(DbError::InvalidOperation(_))
            ));
        }
    }

    #[test]
    fn parser_default_settings_ignore_unrelated_keys_and_invalid_values() {
        for key in [
            OCR_CONFIG_SETTING_KEY,
            PARSER_DEFAULT_ACCOUNT_KEY_PREFIX,
            "import_parser_default_account: ",
            "import_parser_default_account:retired_parser",
            "import_parser_default_account:CMB_DEBIT",
            "import_parser_default_account:generic",
            "importXparser_default_account:cmb_debit",
        ] {
            assert_eq!(parser_default_account_from_setting(key, &json!(42)), None);
        }
        let key = parser_default_account_key("cmb_debit").unwrap();
        for value in [
            Value::Null,
            json!("42"),
            json!({"account_id": 42}),
            json!(true),
            json!(42.0),
            json!(1.5),
            json!(0),
            json!(-1),
            json!(i64::MAX as u64 + 1),
        ] {
            assert_eq!(parser_default_account_from_setting(&key, &value), None);
        }
        assert_eq!(
            parser_default_account_from_setting(&key, &json!(i64::MAX)),
            Some(("cmb_debit".into(), i64::MAX))
        );
    }
}
