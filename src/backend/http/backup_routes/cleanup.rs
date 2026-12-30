// 中文导读：HTTP 运行态层，负责 Axum 路由、认证上下文、请求 DTO 解析和前端当前响应投影。
// 维护重点：handler 只编排请求到 core/db 的调用，复杂 SQL、事务和跨表规则应下沉到 repository 或业务合同层。
// 不变式：所有 /api/... 路由保持 Rust-only 主链、user-scope 校验和既有 success/data 或 success/result envelope。

use super::*;

#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：执行备份清理请求，校验保留数量、删除本地文件和元数据，并回写持久化状态。
pub(super) async fn cleanup_backups_response(
    state: &HttpAppState,
    headers: &HeaderMap,
    body: Bytes,
) -> RouteResult<Response> {
    let auth_runtime = authenticated_backup_runtime(state, headers)?;
    let payload = match optional_json_body(&body) {
        Ok(payload) => payload,
        Err(message) => {
            write_backup_audit_event(
                &auth_runtime.runtime,
                auth_runtime.user_id,
                headers,
                "backup_cleanup",
                json!({"keep_count": "", "deleted_count": 0}),
                0,
                "failed",
                Some(message.clone()),
            )
            .await;
            return Ok(error_response(StatusCode::BAD_REQUEST, message));
        }
    };
    ensure_sensitive_backup_auth(&auth_runtime, state, headers, Some(&payload))?;
    let keep_count = match parse_keep_count(&payload) {
        Ok(value) => value,
        Err(message) => {
            write_backup_audit_event(
                &auth_runtime.runtime,
                auth_runtime.user_id,
                headers,
                "backup_cleanup",
                json!({"keep_count": audit_safe_json_field(&payload, "keep_count"), "deleted_count": 0}),
                0,
                "failed",
                Some(message.clone()),
            ).await;
            return Ok(error_response(StatusCode::BAD_REQUEST, message));
        }
    };

    let backup_dir = backup_dir(&state.config).await?;
    let records = list_postgres_backup_records(auth_runtime.runtime.pool())
        .await
        .map_err(|_| Box::new(db_error_response()))?;
    let (record_contracts, stray_files, backup_dir) =
        backup_io("runtime", move || -> FileRouteResult<_> {
            let record_contracts = records
                .iter()
                .map(|record| {
                    let file_exists = resolve_backup_path(&backup_dir, &record.backup_name)
                        .map(|path| path.exists())
                        .unwrap_or(false);
                    BackupRecordContract {
                        id: record.id,
                        backup_name: record.backup_name.clone(),
                        storage_type: record.storage_type.clone(),
                        status: record.status.clone(),
                        created_at: record.created_at.clone(),
                        file_exists,
                    }
                })
                .collect::<Vec<_>>();
            let stray_files = list_local_backup_files(&backup_dir)?
                .into_iter()
                .map(|path| {
                    Ok(BackupFileCandidate {
                        filename: backup_filename(&path),
                        modified_at: file_modified_at(&path)?,
                    })
                })
                .collect::<FileRouteResult<Vec<_>>>()?;
            Ok((record_contracts, stray_files, backup_dir))
        })
        .await?
        .map_err(file_error_response)?;

    let plan = plan_backup_cleanup(&record_contracts, &stray_files, keep_count);

    backup_mutation(
        "runtime",
        cleanup_and_record_backups(auth_runtime, headers.clone(), backup_dir, plan, keep_count),
    )
    .await
}

async fn cleanup_and_record_backups(
    auth_runtime: AuthenticatedBackupRuntime,
    headers: HeaderMap,
    backup_dir: PathBuf,
    plan: bill_analyser_core::BackupCleanupPlan,
    keep_count: usize,
) -> RouteResult<Response> {
    let headers = &headers;
    let result = apply_cleanup_plan(&auth_runtime.runtime, &backup_dir, &plan.decisions).await;
    if let Err(error) = result {
        write_backup_audit_event(
            &auth_runtime.runtime,
            auth_runtime.user_id,
            headers,
            "backup_cleanup",
            json!({"keep_count": keep_count, "deleted_count": plan.deleted_count}),
            i64::try_from(plan.deleted_count).unwrap_or(i64::MAX),
            "failed",
            Some(error.message.clone()),
        )
        .await;
        return Ok(error_response(error.status, error.message));
    }

    write_backup_audit_event(
        &auth_runtime.runtime,
        auth_runtime.user_id,
        headers,
        "backup_cleanup",
        json!({"keep_count": keep_count, "deleted_count": plan.deleted_count}),
        i64::try_from(plan.deleted_count).unwrap_or(i64::MAX),
        "success",
        None,
    )
    .await;

    Ok(json_response(
        StatusCode::OK,
        json!({"success": true, "data": {"deleted_count": plan.deleted_count, "kept_count": plan.kept_count}}),
    ))
}

#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：解析备份保留数量，保证清理计划至少保留一个备份并拒绝非法类型。
pub(super) fn parse_keep_count(payload: &Value) -> Result<usize, String> {
    let Some(value) = payload.get("keep_count") else {
        return Ok(10);
    };
    let parsed = match value {
        Value::Null => 10,
        Value::Number(number) => number
            .as_i64()
            .ok_or_else(|| "keep_count must be an integer".to_string())?,
        Value::String(text) => text
            .trim()
            .parse::<i64>()
            .map_err(|_| "keep_count must be an integer".to_string())?,
        _ => return Err("keep_count must be an integer".to_string()),
    };
    if parsed < 0 {
        return Err("keep_count must be greater than or equal to 0".to_string());
    }
    usize::try_from(parsed).map_err(|_| "keep_count must be an integer".to_string())
}

#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：按清理计划更新备份记录状态，保留被留下的文件并把删除项标记为 deleted。
pub(super) async fn apply_cleanup_plan(
    runtime: &PostgresRepositoryRuntime,
    backup_dir: &Path,
    decisions: &[BackupCleanupDecision],
) -> FileRouteResult<()> {
    let mut seen = BTreeSet::new();
    for decision in decisions {
        if !seen.insert(decision.filename.clone()) {
            continue;
        }
        let action = decision.action.as_str();
        if matches!(action, "delete_file_and_mark_deleted" | "delete_stray_file") {
            let dir = backup_dir.to_owned();
            let name = decision.filename.clone();
            tokio::task::spawn_blocking(move || {
                let path = resolve_backup_path(&dir, &name)?;
                if path.exists() {
                    fs::remove_file(&path)?;
                }
                remove_metadata_file(&path)
            })
            .await
            .map_err(|error| {
                BackupFileRuntimeError::internal(format!("backup runtime task failed: {error}"))
            })??;
        }
        if matches!(action, "delete_file_and_mark_deleted" | "mark_deleted") {
            update_postgres_backup_record_by_filename(
                runtime.pool(),
                &decision.filename,
                Some("deleted"),
                json!({"deleted_reason": decision.reason, "deleted_at": now_iso()}),
            )
            .await
            .map_err(BackupFileRuntimeError::internal)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_keep_count_accepts_defaults_strings_and_rejects_bad_shapes() {
        assert_eq!(parse_keep_count(&json!({})), Ok(10));
        assert_eq!(parse_keep_count(&json!({"keep_count": null})), Ok(10));
        assert_eq!(parse_keep_count(&json!({"keep_count": "2"})), Ok(2));
        assert_eq!(parse_keep_count(&json!({"keep_count": 3})), Ok(3));
        assert_eq!(
            parse_keep_count(&json!({"keep_count": "x"})),
            Err("keep_count must be an integer".to_string())
        );
        assert_eq!(
            parse_keep_count(&json!({"keep_count": -1})),
            Err("keep_count must be greater than or equal to 0".to_string())
        );
        assert_eq!(
            parse_keep_count(&json!({"keep_count": {}})),
            Err("keep_count must be an integer".to_string())
        );
    }
}
