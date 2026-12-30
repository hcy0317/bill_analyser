// 中文导读：HTTP 运行态层，负责 Axum 路由、认证上下文、请求 DTO 解析和前端当前响应投影。
// 维护重点：handler 只编排请求到 core/db 的调用，复杂 SQL、事务和跨表规则应下沉到 repository 或业务合同层。
// 不变式：所有 /api/... 路由保持 Rust-only 主链、user-scope 校验和既有 success/data 或 success/result envelope。

use super::*;

#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：生成备份列表响应，合并本地文件扫描结果和持久化备份记录状态。
pub(super) async fn list_backup_files_response(
    state: &HttpAppState,
    headers: &HeaderMap,
) -> RouteResult<Response> {
    let auth_runtime = authenticated_backup_runtime(state, headers)?;
    ensure_sensitive_backup_auth(&auth_runtime, state, headers, None)?;
    let dir = backup_dir(&state.config).await?;
    let key = state.config.backup_encryption_key.clone();
    let infos = backup_io("runtime", move || {
        list_local_backup_files(&dir)?
            .into_iter()
            .map(|path| build_runtime_backup_info(&path, key.as_deref()))
            .collect::<FileRouteResult<Vec<_>>>()
    })
    .await?
    .map_err(file_error_response)?;
    let records = list_postgres_backup_records(auth_runtime.runtime.pool())
        .await
        .map_err(|_| Box::new(db_error_response()))?;
    let record_map = records
        .into_iter()
        .map(|record| (record.backup_name.clone(), record))
        .collect::<BTreeMap<_, _>>();

    let mut payload = infos
        .into_iter()
        .map(|info| {
            let filename = info.filename.clone();
            backup_info_with_record(info, record_map.get(&filename))
        })
        .collect::<Vec<_>>();
    payload.sort_by(|left, right| {
        json_string_field(right, "created_at").cmp(&json_string_field(left, "created_at"))
    });

    Ok(json_response(
        StatusCode::OK,
        json!({ "success": true, "data": payload }),
    ))
}

#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：处理创建备份业务响应，负责敏感认证、文件创建、持久化记录和审计写入。
pub(super) async fn create_backup_response(
    state: HttpAppState,
    headers: HeaderMap,
) -> RouteResult<Response> {
    let auth_runtime = authenticated_backup_runtime(&state, &headers)?;
    ensure_sensitive_backup_auth(&auth_runtime, &state, &headers, None)?;
    backup_mutation("runtime", async move {
        create_and_record_backup(&state, &headers, auth_runtime.user_id).await
    })
    .await
}

async fn create_and_record_backup(
    state: &HttpAppState,
    headers: &HeaderMap,
    user_id: UserId,
) -> RouteResult<Response> {
    let (auth_runtime, _, backup_info) =
        create_validated_backup(state, headers, user_id, None).await?;
    upsert_backup_record_from_info(&auth_runtime.runtime, &backup_info)
        .await
        .map_err(|_| Box::new(db_error_response()))?;
    write_backup_audit_event(
        &auth_runtime.runtime,
        user_id,
        headers,
        "backup_created",
        json!({
            "filename": backup_info.filename,
            "path": backup_info.path,
            "checksum": backup_info.checksum,
        }),
        1,
        "success",
        None,
    )
    .await;

    Ok(json_response(
        StatusCode::OK,
        json!({ "success": true, "data": backup_info }),
    ))
}

// Keep the original authorization boundary: recheck the request after archive creation,
// before inspecting its metadata, writing records or auditing the result.
pub(super) async fn create_validated_backup(
    state: &HttpAppState,
    headers: &HeaderMap,
    user_id: UserId,
    sync: Option<&SyncConfigContract>,
) -> RouteResult<(AuthenticatedBackupRuntime, PathBuf, BackupFileInfoContract)> {
    let dir = backup_dir(&state.config).await?;
    let data = data_dir(&state.config);
    let key = state.config.backup_encryption_key.clone();
    let task = if sync.is_some() {
        "sync prepare"
    } else {
        "runtime"
    };
    let created = backup_io(task, move || {
        create_backup_file(&data, &dir, key.as_deref())
    })
    .await?;
    let auth = authenticated_backup_runtime(state, headers)?;
    let operation = if sync.is_some() {
        "backup_cloud_synced"
    } else {
        "backup_created"
    };
    let path = match created.and_then(|path| {
        path.ok_or_else(|| BackupFileRuntimeError::bad_request("数据未变化，无需备份"))
    }) {
        Ok(path) => path,
        Err(error) => {
            let details = sync
                .map(sync_config_audit_details)
                .unwrap_or_else(|| json!({"filename":"", "path":""}));
            write_backup_audit_event(
                &auth.runtime,
                user_id,
                headers,
                operation,
                details,
                0,
                "failed",
                Some(error.message.clone()),
            )
            .await;
            return Err(file_error_response(error));
        }
    };
    let info = inspect_created_backup(
        &auth,
        headers,
        &path,
        state.config.backup_encryption_key.clone(),
        sync,
    )
    .await?;
    Ok((auth, path, info))
}

pub(super) async fn inspect_created_backup(
    auth: &AuthenticatedBackupRuntime,
    headers: &HeaderMap,
    path: &Path,
    key: Option<String>,
    sync: Option<&SyncConfigContract>,
) -> RouteResult<BackupFileInfoContract> {
    let file = path.to_owned();
    let task = if sync.is_some() {
        "sync prepare"
    } else {
        "runtime"
    };
    let inspected = backup_io(task, move || {
        build_runtime_backup_info(&file, key.as_deref())
    })
    .await?;
    match inspected.and_then(|info| {
        if info.valid_zip {
            Ok(info)
        } else {
            Err(BackupFileRuntimeError::internal(if info.error.is_empty() {
                "backup archive is invalid".to_owned()
            } else {
                info.error
            }))
        }
    }) {
        Ok(info) => Ok(info),
        Err(error) => {
            let mut details =
                json!({"filename": backup_filename(path), "path": public_backup_reference(path)});
            if let Some(contract) = sync {
                details["sync"] = sync_config_audit_details(contract);
            }
            write_backup_audit_event(
                &auth.runtime,
                auth.user_id,
                headers,
                if sync.is_some() {
                    "backup_cloud_synced"
                } else {
                    "backup_created"
                },
                details,
                0,
                "failed",
                Some(error.message.clone()),
            )
            .await;
            Err(file_error_response(error))
        }
    }
}
