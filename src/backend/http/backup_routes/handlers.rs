// 中文导读：HTTP 运行态层，负责 Axum 路由、认证上下文、请求 DTO 解析和前端当前响应投影。
// 维护重点：handler 只编排请求到 core/db 的调用，复杂 SQL、事务和跨表规则应下沉到 repository 或业务合同层。
// 不变式：所有 /api/... 路由保持 Rust-only 主链、user-scope 校验和既有 success/data 或 success/result envelope。

use super::*;

#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：备份文件列表路由入口，按顺序读取归档信息和数据库记录。
pub(super) async fn list_backup_files_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
) -> Response {
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "backup_user_data",
        operation = "list_backup_files_handler",
        "business operation entered"
    );
    list_backup_files_response(&state, &headers)
        .await
        .unwrap_or_else(|response| *response)
}

#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：创建备份路由入口，透传请求头并由业务响应层完成认证、打包和审计。
pub(super) async fn create_backup_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
) -> Response {
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "backup_user_data",
        operation = "create_backup_handler",
        "business operation entered"
    );
    create_backup_response(state, headers)
        .await
        .unwrap_or_else(|response| *response)
}

#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：云同步路由入口，根据路径区分 prepare/finish/config/validate 等同步动作。
pub(super) async fn sync_backup_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "backup_user_data",
        operation = "sync_backup_handler",
        "business operation entered"
    );
    let prepared = backup_mutation("sync prepare", async move {
        let prepared = prepare_sync_backup_response(&state, &headers, body).await?;
        Ok((state, headers, prepared))
    })
    .await;
    let (state, headers, prepared) = match prepared {
        Ok(value) => value,
        Err(response) => return *response,
    };
    backup_mutation("sync finish", async move {
        let upload_result = upload_backup_to_cloud(
            &prepared.config,
            &prepared.contract,
            &prepared.file_path,
            state.config.timeout,
        )
        .await;
        finish_sync_backup_response(&state, &headers, prepared, upload_result).await
    })
    .await
    .unwrap_or_else(|response| *response)
}

#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：备份下载路由入口，准备下载上下文后以文件流响应客户端。
pub(super) async fn download_backup_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    AxumPath(filename): AxumPath<String>,
) -> Response {
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "backup_user_data",
        operation = "download_backup_handler",
        "business operation entered"
    );
    match prepare_download_backup_response(&state, &headers, &filename).await {
        Ok((file, safe_filename)) => stream_backup_download_response(file, &safe_filename),
        Err(response) => *response,
    }
}

#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：备份删除路由入口，委托业务响应层处理路径解析、删除和记录回写。
pub(super) async fn delete_backup_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    AxumPath(filename): AxumPath<String>,
) -> Response {
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "backup_user_data",
        operation = "delete_backup_handler",
        "business operation entered"
    );
    delete_backup_response(&state, &headers, &filename)
        .await
        .unwrap_or_else(|response| *response)
}

#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：备份清理路由入口，解析 JSON 请求体并执行保留策略。
pub(super) async fn cleanup_backups_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "backup_user_data",
        operation = "cleanup_backups_handler",
        "business operation entered"
    );
    cleanup_backups_response(&state, &headers, body)
        .await
        .unwrap_or_else(|response| *response)
}

#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：备份任务列表路由入口，返回当前用户可见的自动备份任务配置。
pub(super) async fn list_backup_jobs_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
) -> Response {
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "backup_user_data",
        operation = "list_backup_jobs_handler",
        "business operation entered"
    );
    list_backup_jobs_response(&state, &headers)
        .await
        .unwrap_or_else(|response| *response)
}

#[tracing::instrument(level = "debug", skip_all)]
/// 中文说明：备份任务保存路由入口，接收任务配置 JSON 并交由业务层校验写入。
pub(super) async fn save_backup_job_handler(
    State(state): State<HttpAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    #[cfg(not(coverage))]
    tracing::info!(
        domain = "backup_user_data",
        operation = "save_backup_job_handler",
        "business operation entered"
    );
    backup_mutation("runtime", async move {
        save_backup_job_response(&state, &headers, body).await
    })
    .await
    .unwrap_or_else(|response| *response)
}
