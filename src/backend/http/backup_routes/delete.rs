// 中文导读：HTTP 运行态层，负责 Axum 路由、认证上下文、请求 DTO 解析和前端当前响应投影。
// 维护重点：handler 只编排请求到 core/db 的调用，复杂 SQL、事务和跨表规则应下沉到 repository 或业务合同层。
// 不变式：所有 /api/... 路由保持 Rust-only 主链、user-scope 校验和既有 success/data 或 success/result envelope。

use super::*;

#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：处理备份删除响应，删除物理文件和元数据，并把持久化记录标记为 deleted。
pub(super) async fn delete_backup_response(
    state: &HttpAppState,
    headers: &HeaderMap,
    filename: &str,
) -> RouteResult<Response> {
    let auth_runtime = authenticated_backup_runtime(state, headers)?;
    ensure_sensitive_backup_auth(&auth_runtime, state, headers, None)?;
    let file_path = existing_backup_path(
        state,
        &auth_runtime,
        headers,
        filename,
        "backup_deleted",
        "runtime",
    )
    .await?;

    backup_mutation(
        "runtime",
        remove_and_record_backup(auth_runtime, headers.clone(), file_path),
    )
    .await
}

async fn remove_and_record_backup(
    auth_runtime: AuthenticatedBackupRuntime,
    headers: HeaderMap,
    file_path: PathBuf,
) -> RouteResult<Response> {
    let headers = &headers;
    let safe_filename = backup_filename(&file_path);
    let removed = backup_io("runtime", move || {
        fs::remove_file(&file_path)?;
        remove_metadata_file(&file_path)
    })
    .await?;
    let result = match removed {
        Ok(()) => update_postgres_backup_record_by_filename(
            auth_runtime.runtime.pool(),
            &safe_filename,
            Some("deleted"),
            json!({ "deleted_reason": "manual_delete", "deleted_at": now_iso() }),
        )
        .await
        .map(|_| ())
        .map_err(BackupFileRuntimeError::internal),
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        write_backup_audit_event(
            &auth_runtime.runtime,
            auth_runtime.user_id,
            headers,
            "backup_deleted",
            json!({"filename": safe_filename}),
            0,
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
        "backup_deleted",
        json!({"filename": safe_filename}),
        1,
        "success",
        None,
    )
    .await;
    Ok(json_response(
        StatusCode::OK,
        json!({"success": true, "data": {"filename": safe_filename}}),
    ))
}
