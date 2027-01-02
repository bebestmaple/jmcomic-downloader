//! 日志文件浏览、下载与分页读取接口。

use std::{
    collections::VecDeque,
    io::{BufRead, BufReader},
    path::PathBuf,
};

use axum::{
    extract::{Extension, Query, State},
    response::Response,
    Json,
};
use jmcomic_core::types::LogMetadata;
use serde::{Deserialize, Serialize};

use super::{record_audit_async, stream_path};
use crate::{
    auth::CurrentUser,
    error::{ApiResult, AppError},
    state::ServerState,
};

/// 日志文件默认返回的最近行数。
const LOG_CONTENT_DEFAULT_LINES: usize = 5000;
/// 日志文件单次最多返回的行数。
const LOG_CONTENT_MAX_LINES: usize = 20000;

/// 日志文件读取或下载参数。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogParams {
    /// 文件路径。
    pub path: String,
    /// 最多返回的最近行数；不传时默认返回最近 5000 行。
    #[serde(default)]
    pub limit: Option<usize>,
}

/// 日志文件元信息。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogFileInfo {
    /// 名称。
    pub name: String,
    /// 文件路径。
    pub path: String,
    /// 文件大小。
    pub size: u64,
    /// 修改时间。
    pub modified_at: i64,
}

/// 统计日志目录占用的字节数。
pub async fn get_logs_dir_size(State(state): State<ServerState>) -> ApiResult<Json<u64>> {
    let dir = state.paths.logs_dir.clone();
    // 目录扫描是阻塞 IO，放到阻塞线程池，避免日志很多时卡住异步运行时。
    let size = tokio::task::spawn_blocking(move || {
        std::fs::read_dir(&dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter_map(|entry| entry.metadata().ok())
                    .filter(|metadata| metadata.is_file())
                    .map(|metadata| metadata.len())
                    .sum()
            })
            .map_err(AppError::internal)
    })
    .await
    .map_err(AppError::internal)??;
    Ok(Json(size))
}

/// 列出日志文件及其大小、修改时间等元信息。
pub async fn list_log_files(State(state): State<ServerState>) -> ApiResult<Json<Vec<LogFileInfo>>> {
    let dir = state.paths.logs_dir.clone();
    let files = tokio::task::spawn_blocking(move || {
        let mut files = std::fs::read_dir(&dir)
            .map_err(AppError::internal)?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let metadata = entry.metadata().ok()?;
                if !metadata.is_file() {
                    return None;
                }
                Some(LogFileInfo {
                    name: entry.file_name().to_string_lossy().to_string(),
                    path: entry.path().to_string_lossy().to_string(),
                    size: metadata.len(),
                    modified_at: metadata
                        .modified()
                        .ok()
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|duration| duration.as_secs() as i64)
                        .unwrap_or(0),
                })
            })
            .collect::<Vec<_>>();
        files.sort_by_key(|file| std::cmp::Reverse(file.modified_at));
        Ok::<_, AppError>(files)
    })
    .await
    .map_err(AppError::internal)??;
    Ok(Json(files))
}

/// 校验日志路径，只允许日志目录内的普通文件。
fn resolve_log_path(state: &ServerState, requested: &str) -> ApiResult<PathBuf> {
    let canonical = PathBuf::from(requested)
        .canonicalize()
        .map_err(|_| AppError::not_found("日志文件不存在"))?;
    let logs_dir = state
        .paths
        .logs_dir
        .canonicalize()
        .unwrap_or_else(|_| state.paths.logs_dir.clone()); // coverage-exclude: 日志目录不存在时 canonicalize 失败的兜底
    if !canonical.starts_with(&logs_dir) {
        return Err(AppError::bad_request("只能读取日志目录内的文件"));
    }
    if !canonical.is_file() {
        return Err(AppError::not_found("日志文件不存在"));
    }
    Ok(canonical)
}

/// 读取日志文件内容，默认只返回最近 5000 行，可通过 `limit` 调整并限制在 20000 行内。
pub async fn read_log_file(
    State(state): State<ServerState>,
    Query(params): Query<LogParams>,
) -> ApiResult<Json<Vec<LogMetadata>>> {
    let canonical = resolve_log_path(&state, &params.path)?;
    // 单个日志文件限制 32MB，避免浏览器一次拉取过大的文件导致内存暴涨。
    let metadata = tokio::fs::metadata(&canonical)
        .await
        .map_err(AppError::internal)?;
    if metadata.len() > 32 * 1024 * 1024 {
        return Err(AppError::bad_request(
            "日志文件超过 32MB，请下载后查看或先清理",
        ));
    }
    let limit = params
        .limit
        .unwrap_or(LOG_CONTENT_DEFAULT_LINES)
        .clamp(1, LOG_CONTENT_MAX_LINES);
    let path = canonical.clone();
    let logs = tokio::task::spawn_blocking(move || {
        let file = std::fs::File::open(&path).map_err(AppError::internal)?;
        let reader = BufReader::new(file);
        let mut logs = VecDeque::with_capacity(limit.min(256));
        for (index, line) in reader.lines().enumerate() {
            let line = line.map_err(AppError::internal)?;
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<LogMetadata>(&line) {
                Ok(log) => {
                    if logs.len() >= limit {
                        logs.pop_front();
                    }
                    logs.push_back(log);
                }
                Err(err) => {
                    tracing::warn!(line = index + 1, error = %err, "日志行解析失败，已跳过");
                }
            }
        }
        Ok::<_, AppError>(logs.into_iter().collect::<Vec<_>>())
    })
    .await
    .map_err(AppError::internal)??;
    Ok(Json(logs))
}

/// 原始日志文件下载。页面里的“打开日志文件”为了解析 JSON 限制 32MB，
/// 超过限制或想离线排查时直接下载原文件。
pub async fn download_log_file(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    Query(params): Query<LogParams>,
) -> ApiResult<Response> {
    let canonical = resolve_log_path(&state, &params.path)?;
    let filename = canonical.file_name().map_or_else(
        || "jmcomic.log".to_string(), // coverage-exclude: 日志路径没有文件名时的兜底命名
        |name| name.to_string_lossy().to_string(),
    );
    record_audit_async(
        &state,
        "log_download",
        &user.username,
        &canonical.display().to_string(),
    )
    .await;
    stream_path(&canonical, &filename, "text/plain; charset=utf-8").await
}
