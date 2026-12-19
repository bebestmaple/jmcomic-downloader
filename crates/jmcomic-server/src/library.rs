//! 本地库存删除：按章节或整本清理已下载漫画文件。
//!
//! 删除前会校验目标目录必须位于下载根目录或其漫画目录内，并拦截排队中、下载中或已暂停的
//! 章节任务，避免和下载线程同时写同一目录。删除完成后同步清理内存阅读缓存、封面缓存、
//! 阅读进度与存储概览缓存；已经导出的 PDF/CBZ 文件不会被动到。

use std::path::Path;

use axum::{
    extract::{Extension, Path as AxumPath, State},
    Json,
};
use jmcomic_core::{
    downloader::download_task_state::DownloadTaskState, types::Comic, utils, AppHandle,
};
use serde::Serialize;
use tracing::instrument;

use crate::{
    auth::CurrentUser,
    error::{ApiResult, AppError},
    reader::READER_CACHE_DIR,
    state::ServerState,
    storage::dir_stats,
};

/// 删除本地库存文件后的释放统计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteResult {
    /// 释放的字节数。
    pub freed_bytes: u64,
    /// 删除的文件数。
    pub freed_files: u64,
}

/// 检查指定漫画或章节是否存在排队中、下载中或已暂停的任务。
///
/// 返回 `Some(chapter_id)` 表示存在活动任务；整本检查时 `chapter_id` 为 `None`。
fn find_active_task(
    app: &AppHandle,
    comic_id: i64,
    chapter_id: Option<i64>,
) -> ApiResult<Option<i64>> {
    let Some(store) = app.task_store() else {
        return Ok(None);
    };
    let tasks = store.load_tasks().map_err(AppError::internal)?;
    Ok(tasks
        .iter()
        .find(|task| {
            task.comic_id == comic_id
                && chapter_id.is_none_or(|target| task.chapter_id == target)
                && matches!(
                    task.state,
                    DownloadTaskState::Pending
                        | DownloadTaskState::Downloading
                        | DownloadTaskState::Paused
                )
        })
        .map(|task| task.chapter_id))
}

/// 存在活动下载任务时返回 409，阻止删除正在写入的目录。
fn ensure_no_active_task(app: &AppHandle, comic_id: i64, chapter_id: Option<i64>) -> ApiResult<()> {
    if let Some(active_chapter) = find_active_task(app, comic_id, chapter_id)? {
        return Err(AppError::new(
            axum::http::StatusCode::CONFLICT,
            "download_in_progress",
            format!("章节 {active_chapter} 仍有下载任务进行中，请先取消或等待任务结束"),
        ));
    }
    Ok(())
}

/// 规范化下载根目录并校验漫画目录位于其中。
fn resolve_comic_dir(app: &AppHandle, comic_id: i64) -> Result<std::path::PathBuf, AppError> {
    let download_dir = app.config_ref().read().download_dir.clone();
    let root = download_dir
        .canonicalize()
        .map_err(|_| AppError::not_found("下载目录不存在"))?;
    let id_to_dir_map = utils::create_id_to_dir_map(app)
        .map_err(|err| AppError::from_eyre("扫描本地漫画失败", err))?;
    let comic_dir = id_to_dir_map
        .get(&comic_id)
        .ok_or_else(|| AppError::not_found("漫画不存在"))?;
    let canonical = comic_dir
        .canonicalize()
        .map_err(|_| AppError::not_found("漫画不存在"))?;
    if !canonical.starts_with(&root) || canonical == root || !canonical.is_dir() {
        return Err(AppError::not_found("漫画目录不在下载目录内"));
    }
    Ok(canonical)
}

/// 删除指定漫画目录下的一个章节目录。
fn delete_chapter_files(
    app: &AppHandle,
    comic_id: i64,
    chapter_id: i64,
) -> Result<DeleteResult, AppError> {
    let comic_dir = resolve_comic_dir(app, comic_id)?;
    let cache_ttl_sec = app.config_ref().read().dir_scan_cache_ttl_sec;
    let comic = Comic::from_metadata(&comic_dir.join("元数据.json"), cache_ttl_sec)
        .map_err(|err| AppError::from_eyre("读取漫画元数据失败", err))?;
    let chapter = comic
        .chapter_infos
        .iter()
        .find(|chapter| chapter.chapter_id == chapter_id)
        .ok_or_else(|| AppError::not_found("章节不存在"))?;
    let chapter_dir = chapter
        .chapter_download_dir
        .as_ref()
        .ok_or_else(|| AppError::not_found("章节尚未下载"))?;
    let canonical_chapter = chapter_dir
        .canonicalize()
        .map_err(|_| AppError::not_found("章节尚未下载"))?;
    if !canonical_chapter.starts_with(&comic_dir) || canonical_chapter == comic_dir {
        return Err(AppError::new(
            axum::http::StatusCode::BAD_REQUEST,
            "invalid_path",
            "章节路径不在漫画目录内",
        ));
    }
    if !canonical_chapter.is_dir() {
        return Err(AppError::not_found("章节尚未下载"));
    }
    let stats = dir_stats(&canonical_chapter);
    std::fs::remove_dir_all(&canonical_chapter)
        .map_err(|err| AppError::from_eyre("删除章节文件失败", err.into()))?;
    utils::invalidate_comic_chapter_cache();
    utils::invalidate_id_to_dir_map_cache();
    crate::reader::invalidate_reader_caches();
    Ok(DeleteResult {
        freed_bytes: stats.bytes,
        freed_files: stats.files,
    })
}

/// 删除整本漫画的下载目录，并清理对应封面缓存文件。
fn delete_comic_files(
    app: &AppHandle,
    data_dir: &Path,
    comic_id: i64,
) -> Result<DeleteResult, AppError> {
    let comic_dir = resolve_comic_dir(app, comic_id)?;
    let stats = dir_stats(&comic_dir);
    std::fs::remove_dir_all(&comic_dir)
        .map_err(|err| AppError::from_eyre("删除漫画文件失败", err.into()))?;
    utils::invalidate_comic_chapter_cache();
    utils::invalidate_id_to_dir_map_cache();
    crate::reader::invalidate_reader_caches();
    remove_cover_cache_files(&data_dir.join(READER_CACHE_DIR), comic_id);
    Ok(DeleteResult {
        freed_bytes: stats.bytes,
        freed_files: stats.files,
    })
}

/// 删除指定漫画在阅读缓存目录中的封面缩略图文件。
fn remove_cover_cache_files(cache_dir: &Path, comic_id: i64) -> u64 {
    let prefix = format!("cover-{comic_id}-");
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let matches = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(&prefix));
        if matches && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// 删除已下载的整本漫画。
#[instrument(level = "error", skip_all, fields(comic_id))]
pub async fn delete_downloaded_comic(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    AxumPath(comic_id): AxumPath<i64>,
) -> ApiResult<Json<DeleteResult>> {
    ensure_no_active_task(&state.app, comic_id, None)?;
    let app = state.app.clone();
    let data_dir = state.paths.data_dir.clone();
    let result = tokio::task::spawn_blocking(move || delete_comic_files(&app, &data_dir, comic_id))
        .await
        .map_err(AppError::internal)??;
    let _ = state
        .db
        .delete_reading_progress_for_comic(user.id, comic_id);
    let _ = state.db.record_audit(
        "delete_downloaded_comic",
        &user.username,
        &format!("删除漫画 {comic_id}，释放 {} 字节", result.freed_bytes),
    );
    state.storage_cache.invalidate();
    state.inventory_cache.invalidate();
    Ok(Json(result))
}

/// 删除已下载漫画中的指定章节。
#[instrument(level = "error", skip_all, fields(comic_id, chapter_id))]
pub async fn delete_downloaded_chapter(
    State(state): State<ServerState>,
    Extension(user): Extension<CurrentUser>,
    AxumPath((comic_id, chapter_id)): AxumPath<(i64, i64)>,
) -> ApiResult<Json<DeleteResult>> {
    ensure_no_active_task(&state.app, comic_id, Some(chapter_id))?;
    let app = state.app.clone();
    let result =
        tokio::task::spawn_blocking(move || delete_chapter_files(&app, comic_id, chapter_id))
            .await
            .map_err(AppError::internal)??;
    let _ = state
        .db
        .delete_reading_progress_for_chapter(user.id, comic_id, chapter_id);
    let _ = state.db.record_audit(
        "delete_downloaded_chapter",
        &user.username,
        &format!(
            "删除章节 {comic_id}/{chapter_id}，释放 {} 字节",
            result.freed_bytes
        ),
    );
    state.storage_cache.invalidate();
    state.inventory_cache.invalidate();
    Ok(Json(result))
}
#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用例：应用未挂载任务存储时认为没有活动任务。
    #[test]
    fn 未挂载任务存储时没有活动任务() {
        let app = jmcomic_core::test_support::TestApp::new().app;
        assert_eq!(find_active_task(&app, 1, None).unwrap(), None);
        assert_eq!(find_active_task(&app, 1, Some(2)).unwrap(), None);
    }
}
