use super::*;
use axum::{body::to_bytes, http::Request};
use tower::ServiceExt;

struct Fixture {
    state: HttpAppState,
    _root: tempfile::TempDir,
}

impl Fixture {
    async fn new() -> Option<Self> {
        let mut url = Url::parse(&std::env::var("BILL_ANALYSER_TEST_POSTGRES_URL").ok()?).unwrap();
        // Never resolve a production table, even if the single connection is replaced.
        url.query_pairs_mut()
            .append_pair("options", "-csearch_path=pg_temp");
        let root = tempfile::tempdir().unwrap();
        let config = HttpShellConfig::default()
            .with_postgres_url(url.to_string())
            .unwrap()
            .with_postgres_max_connections(1)
            .unwrap()
            .with_trusted_user_header_secret("backup-test")
            .with_data_dir(root.path().join("data").to_string_lossy())
            .with_backup_dir(root.path().join("backups").to_string_lossy())
            .with_backup_encryption_key("backup-test-key");
        let state = HttpAppState::new(config).unwrap();
        let runtime = state
            .open_postgres_repository_runtime("backup fixture")
            .unwrap();
        let schema = include_str!("../../db/postgres/migrations/0009_backup_ops.sql")
            .replace("CREATE TABLE IF NOT EXISTS", "CREATE TEMP TABLE");
        sqlx::raw_sql(&format!("CREATE TEMP TABLE users (id BIGINT PRIMARY KEY); INSERT INTO users VALUES (7); {schema}"))
            .execute(runtime.pool()).await.unwrap();
        Some(Self { state, _root: root })
    }

    fn data(&self) {
        let dir = data_dir(&self.state.config);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("statement.csv"), "test-data").unwrap();
    }

    async fn request(&self, method: &str, path: &str, body: &str, expected: u16) -> Value {
        let request = Request::builder()
            .method(method)
            .uri(format!("/api/backup/{path}"))
            .header(TRUSTED_USER_SECRET_HEADER, "backup-test")
            .header("x-user-id", "7")
            .header("user-agent", "test")
            .header("x-forwarded-for", "127.0.0.1, 10.0.0.1")
            .body(Body::from(body.to_owned()))
            .unwrap();
        let response = backup_ops_runtime_router()
            .with_state(self.state.clone())
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(
            status,
            expected,
            "{path}: {}",
            String::from_utf8_lossy(&bytes)
        );
        if path.starts_with("download/") && expected == 200 {
            assert!(!bytes.is_empty() && !bytes.starts_with(b"PK"));
            return Value::Null;
        }
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["success"], expected == 200);
        value
    }
}

#[tokio::test]
async fn async_backup_reuses_one_session_for_encrypted_files_records_and_audits() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.request("POST", "create", "", 400).await;
    f.data();
    let created = f.request("POST", "create", "", 200).await;
    let name = created["data"]["filename"].as_str().unwrap();
    assert!(name.ends_with(".zip.enc"));
    let list = f.request("GET", "", "", 200).await;
    assert_eq!(list["data"][0]["recordStatus"], "created");
    f.request("GET", &format!("download/{name}"), "", 200).await;
    f.request("DELETE", &format!("delete/{name}"), "", 200)
        .await;
    f.request("GET", &format!("download/{name}"), "", 404).await;
    f.request("DELETE", "delete/invalid", "", 400).await;
    let runtime = f.state.open_postgres_repository_runtime("audit").unwrap();
    let statuses: Vec<String> = sqlx::query_scalar(
        "SELECT status FROM backup_audit_logs WHERE details->>'user_id'='7' ORDER BY id",
    )
    .fetch_all(runtime.pool())
    .await
    .unwrap();
    assert_eq!(
        statuses,
        ["failed", "success", "success", "success", "failed", "failed"]
    );
    assert_eq!(
        list_postgres_backup_records(runtime.pool()).await.unwrap()[0].status,
        "deleted"
    );
    let dir = Path::new(&f.state.config.backup_dir);
    fs::create_dir(dir.join("backup_dir.zip")).unwrap();
    f.request("GET", "download/backup_dir.zip", "", 500).await;
    f.request("DELETE", "delete/backup_dir.zip", "", 500).await;
}

#[tokio::test]
async fn cancelled_delete_still_marks_the_record_and_audits_after_file_removal() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.data();
    let created = f.request("POST", "create", "", 200).await;
    let name = created["data"]["filename"].as_str().unwrap();
    let path = resolve_backup_path(Path::new(&f.state.config.backup_dir), name).unwrap();
    assert!(path.is_file());

    // Hold the only connection so the HTTP future can be dropped strictly between
    // unlinking the file and committing its status/audit, without a timing race.
    let runtime = f.state.open_postgres_repository_runtime("cancel").unwrap();
    let connection = runtime.pool().acquire().await.unwrap();
    let request = Request::delete(format!("/api/backup/delete/{name}"))
        .header(TRUSTED_USER_SECRET_HEADER, "backup-test")
        .header("x-user-id", "7")
        .body(Body::empty())
        .unwrap();
    let router = backup_ops_runtime_router().with_state(f.state.clone());
    let request = tokio::spawn(router.oneshot(request));
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while path.exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("delete did not remove the archive");
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    drop(connection);

    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let audited: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM backup_audit_logs WHERE operation_type = 'backup_deleted'
                 AND status = 'success' AND details->>'filename' = $1 AND details->>'user_id' = '7')",
            )
            .bind(name)
            .fetch_one(runtime.pool())
            .await
            .unwrap();
            if audited {
                break;
            }
        }
    })
    .await
    .expect("detached delete did not write its audit");
    let records = list_postgres_backup_records(runtime.pool()).await.unwrap();
    assert_eq!(records[0].status, "deleted");
    assert_eq!(records[0].metadata["deleted_reason"], "manual_delete");
}

#[tokio::test]
async fn cancelled_job_save_still_audits_the_committed_job() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let runtime = f.state.open_postgres_repository_runtime("cancel").unwrap();
    let pool = runtime.pool();
    let request = tokio::spawn(async move {
        f.request("POST", "jobs", r#"{"job_type":"daily"}"#, 200)
            .await
    });

    // Queue on the single FIFO connection between the job insert and the audit.
    // Keep it checked out until the HTTP task has actually been cancelled.
    let (connection, job_id) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let mut connection = pool.acquire().await.unwrap();
            let saved: Option<(i64, i64)> = sqlx::query_as(
                "SELECT id, (SELECT count(*) FROM backup_audit_logs) FROM backup_jobs
                 WHERE user_id = 7 AND job_type = 'daily'",
            )
            .fetch_optional(&mut *connection)
            .await
            .unwrap();
            if let Some((id, audits)) = saved {
                assert_eq!(audits, 0);
                break (connection, id);
            }
        }
    })
    .await
    .expect("job was not saved before cancellation");
    request.abort();
    assert!(request.await.unwrap_err().is_cancelled());
    drop(connection);

    let audited_jobs: Vec<i64> = sqlx::query_scalar(
        "SELECT j.id FROM backup_jobs j JOIN backup_audit_logs a
         ON a.details->>'job_id' = j.id::text AND a.details->>'user_id' = j.user_id::text
         WHERE j.user_id = 7 AND j.job_type = 'daily' AND a.operation_type = 'backup_job_saved'
         AND a.status = 'success' AND a.affected_count = 1 AND a.error_message IS NULL",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(audited_jobs, [job_id]);
}

#[tokio::test]
async fn jobs_survive_best_effort_audit_failure_and_keep_error_envelopes() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.request("POST", "jobs", "{", 400).await;
    f.request("POST", "jobs", "{}", 400).await;
    f.request("POST", "jobs", r#"{"id":999,"job_type":"daily"}"#, 404)
        .await;
    let runtime = f.state.open_postgres_repository_runtime("audit").unwrap();
    sqlx::query(
        "ALTER TABLE pg_temp.backup_audit_logs ADD CONSTRAINT reject_new CHECK (false) NOT VALID",
    )
    .execute(runtime.pool())
    .await
    .unwrap();
    f.request("POST", "jobs", r#"{"job_type":"daily"}"#, 200)
        .await;
    let jobs = f.request("GET", "jobs", "", 200).await;
    assert_eq!(jobs["data"].as_array().unwrap().len(), 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM backup_audit_logs")
            .fetch_one(runtime.pool())
            .await
            .unwrap(),
        3
    );
    f.request("GET", "download/backup_missing.zip", "", 404)
        .await;
}

#[tokio::test]
async fn cleanup_orders_file_removal_before_record_updates() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.data();
    f.request("POST", "cleanup", "{", 400).await;
    f.request("POST", "cleanup", r#"{"keep_count":-1}"#, 400)
        .await;
    f.request("POST", "create", "", 200).await;
    let dir = Path::new(&f.state.config.backup_dir);
    fs::write(dir.join("backup_stray.zip"), "stray").unwrap();
    let runtime = f.state.open_postgres_repository_runtime("cleanup").unwrap();
    sqlx::query("INSERT INTO backup_records (backup_name, file_path) VALUES ('backup_missing.zip', 'missing')")
        .execute(runtime.pool()).await.unwrap();
    let result = f
        .request("POST", "cleanup", r#"{"keep_count":0}"#, 200)
        .await;
    assert_eq!(result["data"]["deleted_count"], 2);
    assert!(list_local_backup_files(dir).unwrap().is_empty());
    assert!(list_postgres_backup_records(runtime.pool())
        .await
        .unwrap()
        .iter()
        .all(|record| record.status == "deleted"));
    fs::create_dir(dir.join("backup_dir.zip")).unwrap();
    sqlx::query(
        "INSERT INTO backup_records (backup_name, file_path) VALUES ('backup_dir.zip', 'dir')",
    )
    .execute(runtime.pool())
    .await
    .unwrap();
    f.request("POST", "cleanup", r#"{"keep_count":0}"#, 500)
        .await;
    assert_eq!(
        list_postgres_backup_records(runtime.pool()).await.unwrap()[0].status,
        "created"
    );
}

#[tokio::test]
async fn async_cloud_sync_keeps_validation_and_upload_audit_order() {
    // Isolate the endpoint allowlist from the process-wide SSRF tests.
    if std::env::var_os("BILL_TEST_BACKUP_SYNC_CHILD").is_none() {
        let outcome = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "async_cloud_sync_keeps_validation_and_upload_audit_order",
                "--nocapture",
            ])
            .env("BILL_TEST_BACKUP_SYNC_CHILD", "1")
            .status()
            .unwrap();
        assert!(outcome.success());
        return;
    }
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.request("POST", "sync", "{", 400).await;
    f.request("POST", "sync", r#"{"prefix":"../secret"}"#, 400)
        .await;
    f.request("POST", "sync", r#"{"provider":"unknown"}"#, 400)
        .await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    std::env::set_var("BILL_ANALYSER_BACKUP_SYNC_ENDPOINT_ALLOWLIST", &endpoint);
    let server = tokio::spawn(async move {
        let router =
            Router::new().fallback(
                |method: axum::http::Method,
                 uri: axum::http::Uri,
                 headers: HeaderMap,
                 bytes: Bytes| async move {
                    assert_eq!(
                        headers["user-agent"],
                        bill_analyser_core::outbound_user_agent::outbound_user_agent()
                    );
                    if method == axum::http::Method::PUT {
                        assert!(!bytes.is_empty());
                        if uri.path().starts_with("/redirect/") {
                            return axum::response::Redirect::temporary("/unexpected")
                                .into_response();
                        }
                    }
                    StatusCode::CREATED.into_response()
                },
            );
        axum::serve(listener, router).await.unwrap();
    });
    let config = json!({"provider":"webdav", "endpoint": endpoint, "prefix":""}).to_string();
    f.request("POST", "sync", &config, 400).await;
    f.data();
    let ok = f.request("POST", "sync", &config, 200).await;
    assert_eq!(ok["data"]["status_code"], 201);
    let redirect =
        json!({"provider":"webdav", "endpoint": endpoint, "prefix":"redirect"}).to_string();
    let failed = f.request("POST", "sync", &redirect, 502).await;
    assert!(failed["error"].as_str().unwrap().contains("307"));
    server.abort();
    let _ = server.await;
    let runtime = f.state.open_postgres_repository_runtime("sync").unwrap();
    let records = list_postgres_backup_records(runtime.pool()).await.unwrap();
    assert_eq!(records[0].metadata["sync_status"], "failed");
    assert_eq!(records[1].metadata["sync_status"], "success");
    let events: Vec<String> = sqlx::query_scalar(
        "SELECT operation_type || ':' || status FROM backup_audit_logs ORDER BY id DESC LIMIT 4",
    )
    .fetch_all(runtime.pool())
    .await
    .unwrap();
    assert_eq!(
        events,
        [
            "backup_cloud_synced:failed",
            "backup_created:success",
            "backup_cloud_synced:success",
            "backup_created:success"
        ]
    );
}

#[tokio::test]
async fn corrupt_archive_is_audited_without_publishing_a_record() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let mut headers = HeaderMap::new();
    headers.insert(TRUSTED_USER_SECRET_HEADER, "backup-test".parse().unwrap());
    headers.insert("x-user-id", "7".parse().unwrap());
    let auth = authenticated_backup_runtime(&f.state, &headers).unwrap();
    let path = backup_dir(&f.state.config)
        .await
        .unwrap()
        .join("backup_invalid.zip");
    fs::write(&path, b"not a zip").unwrap();
    let contract =
        build_sync_config_contract(&json!({"provider":"webdav"}), "backup_invalid.zip").unwrap();
    for sync in [None, Some(&contract)] {
        let response = inspect_created_backup(&auth, &headers, &path, None, sync)
            .await
            .unwrap_err();
        assert_eq!(response.status(), 500);
    }
    let pool = auth.runtime.pool();
    assert!(list_postgres_backup_records(pool).await.unwrap().is_empty());
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM backup_audit_logs WHERE status = 'failed' AND details->>'path'='backup/backup_invalid.zip'").fetch_one(pool).await.unwrap(), 2);
}
