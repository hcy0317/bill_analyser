use bill_analyser_db::{runtime_cluster::*, PostgresPool};
use serde_json::json;
#[test]
fn remote_ocr_configuration_validates_the_exact_service_address() {
    use bill_analyser_db::app_settings::normalize_ocr_config_for_storage;
    let configured=normalize_ocr_config_for_storage(Some(&json!({"provider":"remote_http_ocr","base_url":"https://api.openai.com/ocr","credential_config":{"credential_mode":"api_key","credential_json":{"api_key":"synthetic"}}}))).unwrap();
    assert_eq!(configured.provider, "remote_http_ocr");
    for endpoint in [
        "invalid",
        "https://api.openai.com/ocr?key=secret",
        "http://169.254.169.254/ocr",
    ] {
        assert!(normalize_ocr_config_for_storage(Some(
            &json!({"provider":"remote_http_ocr","base_url":endpoint})
        ))
        .is_err());
    }
    assert_eq!(
        normalize_ocr_config_for_storage(Some(&json!({"provider":"server_default"})))
            .unwrap()
            .base_url,
        ""
    );
}
#[path = "postgres_test_support.rs"]
mod postgres_test_support;
async fn user(pool: &PostgresPool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("INSERT INTO users(username) VALUES('recovery') RETURNING id")
        .fetch_one(pool)
        .await
}
#[tokio::test]
async fn ledger_identity_is_stable_and_managed_writes_require_current_active_node(
) -> Result<(), Box<dyn std::error::Error>> {
    let db = postgres_test_support::isolated_postgres_database("cluster_identity")
        .await?
        .ok_or("database required")?;
    let initial = read_cluster_state(&db.pool).await?;
    assert!(!initial.ledger_id.is_empty());
    assert!(!initial.in_recovery);
    assert!(initial.active_node_id.is_none());
    assert_eq!(
        initial.ledger_id,
        read_cluster_state(&db.pool).await?.ledger_id
    );
    assert!(!cluster_node_writable(&initial, Some("primary")));
    assert!(cluster_node_writable(&initial, None));
    assert!(
        activate_cluster_node(&db.pool, "primary", initial.epoch, false)
            .await
            .is_err()
    );
    let primary = activate_cluster_node(&db.pool, "primary", initial.epoch, true).await?;
    assert_eq!(primary.epoch, initial.epoch + 1);
    assert!(cluster_node_writable(&primary, Some("primary")));
    assert!(!cluster_node_writable(&primary, Some("standby")));
    assert!(
        activate_cluster_node(&db.pool, "standby", initial.epoch, true)
            .await
            .is_err()
    );
    let standby = activate_cluster_node(&db.pool, "standby", primary.epoch, true).await?;
    assert!(cluster_node_writable(&standby, Some("standby")));
    assert!(!cluster_node_writable(&standby, Some("primary")));
    db.cleanup().await?;
    Ok(())
}
#[tokio::test]
async fn operation_receipts_are_scoped_collision_checked_and_never_restart_pending_effects(
) -> Result<(), Box<dyn std::error::Error>> {
    let db = postgres_test_support::isolated_postgres_database("write_receipts")
        .await?
        .ok_or("database required")?;
    let user = user(&db.pool).await?;
    let operation = WriteOperationDraft {
        user_id: user,
        key: "operation-one",
        fingerprint: "fingerprint",
        method: "POST",
        path: "/api/bills",
    };
    assert!(matches!(
        begin_write_operation(&db.pool, &operation).await?,
        OperationAdmission::Fresh
    ));
    assert!(matches!(
        begin_write_operation(&db.pool, &operation).await?,
        OperationAdmission::Existing(_)
    ));
    let changed = WriteOperationDraft {
        fingerprint: "changed",
        ..operation
    };
    assert!(begin_write_operation(&db.pool, &changed).await.is_err());
    assert!(read_write_operation(&db.pool, user + 1, "operation-one")
        .await?
        .is_none());
    let pending = read_write_operation(&db.pool, user, "operation-one")
        .await?
        .unwrap();
    assert!(pending.status_code.is_none());
    assert!(!pending.reviewed);
    assert_eq!(
        pending_write_operations(&db.pool, user).await?,
        vec!["operation-one"]
    );
    assert!(!review_write_operation(&db.pool, user + 1, "operation-one").await?);
    assert_eq!(pending_write_operations(&db.pool, user).await?.len(), 1);
    assert!(review_write_operation(&db.pool, user, "operation-one").await?);
    assert!(review_write_operation(&db.pool, user, "operation-one").await?);
    assert!(pending_write_operations(&db.pool, user).await?.is_empty());
    let reviewed_pending = read_write_operation(&db.pool, user, "operation-one")
        .await?
        .unwrap();
    assert!(reviewed_pending.reviewed);
    assert!(matches!(
        begin_write_operation(&db.pool, &operation).await?,
        OperationAdmission::Existing(_)
    ));
    complete_write_operation(
        &db.pool,
        user,
        "operation-one",
        201,
        Some(&json!({"success":true,"result":{"id":"bill"}})),
    )
    .await?;
    let completed = read_write_operation(&db.pool, user, "operation-one")
        .await?
        .unwrap();
    assert_eq!(completed.status_code, Some(201));
    assert!(completed.reviewed);
    assert_eq!(completed.response.unwrap()["result"]["id"], "bill");
    assert!(
        complete_write_operation(&db.pool, user, "operation-one", 200, Some(&json!({})))
            .await
            .is_err()
    );
    let replay = WriteOperationDraft {
        fingerprint: "fingerprint",
        ..changed
    };
    assert!(matches!(
        begin_write_operation(&db.pool, &replay).await?,
        OperationAdmission::Existing(_)
    ));
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn readonly_startup_verifies_existing_migrations_without_applying(
) -> Result<(), Box<dyn std::error::Error>> {
    let db = postgres_test_support::isolated_postgres_database("readonly_startup")
        .await?
        .ok_or("database required")?;
    let options = std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?
        .parse::<sqlx::postgres::PgConnectOptions>()?
        .database(&db.db_name)
        .options([("default_transaction_read_only", "on")]);
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;
    bill_analyser_db::run_postgres_migrations(&pool).await?;
    sqlx::query("UPDATE _sqlx_migrations SET success=false WHERE version=49")
        .execute(&db.pool)
        .await?;
    assert!(bill_analyser_db::run_postgres_migrations(&pool)
        .await
        .is_err());
    sqlx::query("DELETE FROM _sqlx_migrations WHERE version=49")
        .execute(&db.pool)
        .await?;
    assert!(bill_analyser_db::run_postgres_migrations(&pool)
        .await
        .is_err());
    assert!(!cluster_node_writable(
        &read_cluster_state(&pool).await?,
        None
    ));
    pool.close().await;
    db.cleanup().await?;
    Ok(())
}

#[tokio::test]
async fn operator_cli_checks_epoch_without_running_migrations_or_promotion(
) -> Result<(), Box<dyn std::error::Error>> {
    let db = postgres_test_support::isolated_postgres_database("cluster_cli")
        .await?
        .ok_or("database required")?;
    let base = std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL")?;
    let (prefix, _) = base
        .rsplit_once('/')
        .ok_or("invalid synthetic database URL")?;
    let url = format!("{prefix}/{}", db.db_name);
    let run = |args: &[&str], database: Option<&str>| {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_bill_cluster_control"));
        cmd.args(args).env_remove("BILL_ANALYSER_POSTGRES_URL");
        if let Some(value) = database {
            cmd.env("BILL_ANALYSER_POSTGRES_URL", value);
        }
        cmd.output()
    };
    let help = run(&["--help"], None)?;
    assert!(help.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&help.stdout)?["runsMigrations"],
        false
    );
    assert!(!run(&["--status"], None)?.status.success());
    assert!(!run(&["--promote"], None)?.status.success());
    let status = run(&["--status"], Some(&url))?;
    assert!(status.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&status.stdout)?["epoch"],
        1
    );
    assert!(run(
        &[
            "--activate",
            "primary",
            "--expected-epoch",
            "1",
            "--old-primary-fenced"
        ],
        Some(&url)
    )?
    .status
    .success());
    assert!(run(&["--fence", "--expected-epoch", "2"], Some(&url))?
        .status
        .success());
    assert!(!run(&["--fence", "--expected-epoch", "2"], Some(&url))?
        .status
        .success());
    let state = read_cluster_state(&db.pool).await?;
    assert!(state.active_node_id.is_none());
    assert_eq!(state.epoch, 3);
    db.cleanup().await?;
    Ok(())
}
