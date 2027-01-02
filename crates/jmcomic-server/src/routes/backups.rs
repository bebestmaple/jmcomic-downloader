//! 备份归档下载与已存储备份列表接口。

use std::path::PathBuf;

use axum::{
    extract::{Extension, Path as AxumPath, State},
    response::Response,
    Json,
};
use eyre::WrapErr;
use serde::Serialize;
use tokio::time::sleep;

use super::{record_audit_async, stream_path};
use crate::{
    auth::CurrentUser,
    backup,
    error::{ApiResult, AppError},
    state::ServerState,
};

/// 下载数据库与加密密钥的完整备份归档。备份文件放在临时目录，10 分钟后自动删除。
pub async fn download_database_backup(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
) -> ApiResult<Response> {
    let now = chrono::Local::now();
    let stamp = now.format("%Y%m%d-%H%M%S-%3f").to_string();
    let filename = format!("jmcomic-backup-{stamp}.zip");
    let archive_path = state.paths.temp_dir.join(&filename);
    if let Some(parent) = archive_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(AppError::internal)?;
    } // coverage-exclude: 创建备份目录的块尾
    let db = state.db.clone();
    let paths = state.paths.clone();
    let created_at = now.to_rfc3339();
    let archive_target = archive_path.clone();
    tokio::task::spawn_blocking(move || {
        backup::create_backup_archive(&db, &paths, &archive_target, &created_at).map(|_| ())
    })
    .await
    .map_err(AppError::internal)??;

    record_audit_async(&state, "database_backup", &user.username, &filename).await;

    let cleanup_path = archive_path.clone();
    tokio::spawn(async move {
        sleep(std::time::Duration::from_secs(600)).await;
        let _ = tokio::fs::remove_file(cleanup_path).await; // coverage-exclude: 备份归档十分钟延迟清理任务体（测试不等待）
    }); // coverage-exclude: 备份归档十分钟延迟清理任务体（测试不等待）

    stream_path(&archive_path, &filename, "application/zip").await
}

/// 备份目录中可供下载的归档信息。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupArchiveInfo {
    /// 归档文件名。
    pub name: String,
    /// 归档来源：`auto` 表示定时备份，`preRestore` 表示恢复前快照。
    pub kind: String,
    /// 文件字节数。
    pub size_bytes: u64,
    /// 最近修改时间（Unix 秒）。
    pub modified_at: i64,
}

/// 列出备份目录中的自动备份与恢复前快照，按最新修改时间倒序。
pub async fn list_stored_backups(
    State(state): State<ServerState>,
) -> ApiResult<Json<Vec<BackupArchiveInfo>>> {
    let dir = backup::backups_dir(&state.paths);
    let files = tokio::task::spawn_blocking(move || -> eyre::Result<Vec<BackupArchiveInfo>> {
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&dir)
            .wrap_err("读取备份目录失败")?
            .filter_map(Result::ok)
        {
            let Ok(metadata) = entry.metadata() else {
                continue; // coverage-exclude: 遍历期间备份文件被清理的 IO 竞态
            };
            if !metadata.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let kind = if name.starts_with(backup::AUTO_BACKUP_PREFIX) && name.ends_with(".zip") {
                "auto"
            } else if name.starts_with(backup::PRE_RESTORE_PREFIX) && name.ends_with(".zip") {
                "preRestore"
            } else {
                continue;
            };
            files.push(BackupArchiveInfo {
                name,
                kind: kind.to_string(),
                size_bytes: metadata.len(),
                modified_at: metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|duration| duration.as_secs() as i64)
                    .unwrap_or(0),
            });
        }
        files.sort_by(|left, right| {
            right
                .modified_at
                .cmp(&left.modified_at)
                .then_with(|| right.name.cmp(&left.name))
        });
        Ok(files)
    })
    .await
    .map_err(AppError::internal)??;
    Ok(Json(files))
}

/// 校验并解析备份文件名，只允许读取备份目录内的自动备份或恢复前快照。
pub(super) fn resolve_stored_backup_path(state: &ServerState, name: &str) -> ApiResult<PathBuf> {
    let valid_prefix = name.starts_with(backup::AUTO_BACKUP_PREFIX)
        || name.starts_with(backup::PRE_RESTORE_PREFIX);
    if !valid_prefix
        || !name.ends_with(".zip")
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
    {
        return Err(AppError::bad_request("备份文件名无效"));
    }
    let backups_dir = backup::backups_dir(&state.paths)
        .canonicalize()
        .map_err(|_| AppError::not_found("备份文件不存在"))?;
    let target = backups_dir
        .join(name)
        .canonicalize()
        .map_err(|_| AppError::not_found("备份文件不存在"))?;
    if !target.starts_with(&backups_dir) || !target.is_file() {
        return Err(AppError::not_found("备份文件不存在"));
    }
    Ok(target)
}

/// 下载备份目录中的自动备份或恢复前快照。
pub async fn download_stored_backup(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    AxumPath(name): AxumPath<String>,
) -> ApiResult<Response> {
    let target = resolve_stored_backup_path(&state, &name)?;
    record_audit_async(&state, "stored_backup_download", &user.username, &name).await;
    stream_path(&target, &name, "application/zip").await
}
