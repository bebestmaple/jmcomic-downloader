//! 本地库存删除：按章节或整本清理已下载漫画文件。
//!
//! 删除前会校验目标目录必须位于下载根目录或其漫画目录内，并拦截排队中、下载中或已暂停的
//! 章节任务，避免和下载线程同时写同一目录。删除完成后同步清理内存阅读缓存、封面缓存、
//! 阅读进度与存储概览缓存；已经导出的 PDF/CBZ 文件不会被动到。

use std::{collections::BTreeSet, path::Path};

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

/// 单个异常章节的完整性问题。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChapterIntegrityIssue {
    /// 章节 ID。
    pub chapter_id: i64,
    /// 问题类型：`empty`、`corruptImage`、`missingPages` 或 `corruptArchive`。
    pub kind: String,
    /// 面向用户的详细说明。
    pub detail: String,
}

/// 一本漫画的库存完整性检查报告。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicIntegrityReport {
    /// 漫画 ID。
    pub comic_id: i64,
    /// 实际检查的本地章节目录或归档章节数量。
    pub checked_chapters: usize,
    /// 发现的异常章节列表。
    pub issues: Vec<ChapterIntegrityIssue>,
}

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

/// 汇总缺少页码的说明，最多列出前 10 个页码。
fn format_missing_pages(missing: &[u32]) -> String {
    let shown = missing
        .iter()
        .take(10)
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join("、");
    if missing.len() > 10 {
        format!("{shown} 等 {} 页", missing.len())
    } else {
        shown
    }
}

/// 从文件名中提取页码数字；只有以数字开头且大于 0 的名称才参与缺页判断。
fn page_number_from_name(name: &str) -> Option<u32> {
    let file_name = name.rsplit('/').next().unwrap_or(name);
    let stem = file_name
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(file_name);
    let digits: String = stem.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<u32>().ok().filter(|number| *number > 0)
}

/// 根据已收集的页码判断是否存在缺口，并返回最多列出前 10 页的说明。
fn missing_pages_detail(numbers: &[u32], all_numbered: bool) -> Option<String> {
    if !all_numbered {
        return None;
    }
    let max = numbers.iter().copied().max().unwrap_or(0);
    if max > 100_000 {
        return None;
    }
    let existing: std::collections::HashSet<u32> = numbers.iter().copied().collect();
    let missing: Vec<u32> = (1..=max)
        .filter(|number| !existing.contains(number))
        .collect();
    if missing.is_empty() {
        return None;
    }
    Some(format!("缺少页码：{}", format_missing_pages(&missing)))
}

/// 检查单个章节目录是否存在空目录、损坏图片或页码缺口。
fn inspect_chapter_integrity(chapter_id: i64, dir: &Path) -> Option<ChapterIntegrityIssue> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut image_files: Vec<std::path::PathBuf> = entries
        .flatten()
        .filter_map(|entry| {
            let file_type = entry.file_type().ok()?;
            let path = entry.path();
            (file_type.is_file() && utils::is_supported_image_path(&path)).then_some(path)
        })
        .collect();
    image_files.sort();
    if image_files.is_empty() {
        return Some(ChapterIntegrityIssue {
            chapter_id,
            kind: "empty".to_string(),
            detail: "章节目录为空或缺少可读图片".to_string(),
        });
    }

    let mut corrupt = Vec::new();
    let mut numbers = Vec::with_capacity(image_files.len());
    let mut all_numbered = true;
    for path in &image_files {
        let name = path
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_default();
        match page_number_from_name(&name) {
            Some(number) => numbers.push(number),
            None => all_numbered = false,
        }
        let readable = std::fs::metadata(path).is_ok_and(|metadata| metadata.len() > 0)
            && image::ImageReader::open(path)
                .ok()
                .and_then(|reader| reader.with_guessed_format().ok())
                .and_then(|reader| reader.into_dimensions().ok())
                .is_some();
        if !readable {
            corrupt.push(name);
        }
    }

    let mut kind = "missingPages";
    let mut details = Vec::new();
    if !corrupt.is_empty() {
        kind = "corruptImage";
        let shown = corrupt
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>()
            .join("、");
        if corrupt.len() > 5 {
            details.push(format!(
                "图片损坏或为空：{shown} 等 {} 个文件",
                corrupt.len()
            ));
        } else {
            details.push(format!("图片损坏或为空：{shown}"));
        }
    }
    if let Some(missing) = missing_pages_detail(&numbers, all_numbered) {
        details.push(missing);
    }
    if details.is_empty() {
        None
    } else {
        Some(ChapterIntegrityIssue {
            chapter_id,
            kind: kind.to_string(),
            detail: details.join("；"),
        })
    }
}

/// 检查单个归档章节是否存在无法解析、图片损坏或页码缺口。
fn inspect_archive_integrity(
    chapter_id: i64,
    archive_path: &Path,
) -> Option<ChapterIntegrityIssue> {
    let names = match crate::reader::inspect_archive_pages(archive_path) {
        Ok(names) => names,
        Err(detail) => {
            return Some(ChapterIntegrityIssue {
                chapter_id,
                kind: "corruptArchive".to_string(),
                detail,
            });
        }
    };
    let mut numbers = Vec::with_capacity(names.len());
    let mut all_numbered = true;
    for name in &names {
        match page_number_from_name(name) {
            Some(number) => numbers.push(number),
            None => all_numbered = false,
        }
    }
    missing_pages_detail(&numbers, all_numbered).map(|detail| ChapterIntegrityIssue {
        chapter_id,
        kind: "missingPages".to_string(),
        detail: format!("归档{detail}"),
    })
}

/// 同步检查一本漫画的库存完整性。
fn check_comic_integrity_sync(
    app: &AppHandle,
    comic_id: i64,
) -> Result<ComicIntegrityReport, AppError> {
    let comic_dir = resolve_comic_dir(app, comic_id)?;
    let cache_ttl_sec = app.config_ref().read().dir_scan_cache_ttl_sec;
    let comic = Comic::from_metadata(&comic_dir.join("元数据.json"), cache_ttl_sec)
        .map_err(|err| AppError::from_eyre("读取漫画元数据失败", err))?;
    // 目录扫描结果包含空目录/仅元数据目录，from_metadata 会把它们隐藏为未下载；
    // 检查完整性时仍要报告出来，方便用户直接重新下载修复。
    let scanned = utils::get_scanned_comic_chapters(&comic_dir, 0)
        .map_err(|err| AppError::from_eyre("扫描章节文件失败", err))?;
    let download_root = crate::reader::download_root(app);
    let export_root = crate::reader::export_root(app);
    let mut chapter_ids: BTreeSet<i64> = scanned.keys().copied().collect();
    for chapter in &comic.chapter_infos {
        chapter_ids.insert(chapter.chapter_id);
    }

    let mut checked_chapters = 0;
    let mut issues = Vec::new();
    for chapter_id in chapter_ids {
        let metadata_chapter = comic
            .chapter_infos
            .iter()
            .find(|chapter| chapter.chapter_id == chapter_id);
        let dir = scanned
            .get(&chapter_id)
            .map(|info| info.chapter_download_dir.clone())
            .or_else(|| metadata_chapter.and_then(|chapter| chapter.chapter_download_dir.clone()));
        if dir
            .as_deref()
            .is_some_and(utils::directory_has_readable_images)
        {
            checked_chapters += 1;
            if let Some(dir) = dir {
                if let Some(issue) = inspect_chapter_integrity(chapter_id, &dir) {
                    issues.push(issue);
                }
            }
            continue;
        }
        // 目录为空或缺失时阅读器会回退到同章节的 CBZ/ZIP；归档可读就不算异常。
        let archive = metadata_chapter.and_then(|chapter| {
            crate::reader::resolve_chapter_archive_path(
                app,
                &comic,
                chapter,
                &download_root,
                &export_root,
            )
        });
        if let Some(archive) = archive {
            checked_chapters += 1;
            if let Some(issue) = inspect_archive_integrity(chapter_id, &archive) {
                issues.push(issue);
            }
            continue;
        }
        if let Some(dir) = dir {
            checked_chapters += 1;
            if let Some(issue) = inspect_chapter_integrity(chapter_id, &dir) {
                issues.push(issue);
            }
        }
    }
    Ok(ComicIntegrityReport {
        comic_id,
        checked_chapters,
        issues,
    })
}

/// 检查指定已下载漫画的章节文件完整性，返回缺页或损坏的章节列表。
#[instrument(level = "error", skip_all, fields(comic_id))]
pub async fn check_comic_integrity(
    State(state): State<ServerState>,
    AxumPath(comic_id): AxumPath<i64>,
) -> ApiResult<Json<ComicIntegrityReport>> {
    let app = state.app.clone();
    let report = tokio::task::spawn_blocking(move || check_comic_integrity_sync(&app, comic_id))
        .await
        .map_err(AppError::internal)??;
    Ok(Json(report))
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
        .run_blocking(move |db| db.delete_reading_progress_for_comic(user.id, comic_id))
        .await;
    let detail = format!("删除漫画 {comic_id}，释放 {} 字节", result.freed_bytes);
    let username = user.username.clone();
    let _ = state
        .db
        .run_blocking(move |db| db.record_audit("delete_downloaded_comic", &username, &detail))
        .await;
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
        .run_blocking(move |db| {
            db.delete_reading_progress_for_chapter(user.id, comic_id, chapter_id)
        })
        .await;
    let detail = format!(
        "删除章节 {comic_id}/{chapter_id}，释放 {} 字节",
        result.freed_bytes
    );
    let username = user.username.clone();
    let _ = state
        .db
        .run_blocking(move |db| db.record_audit("delete_downloaded_chapter", &username, &detail))
        .await;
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

#[cfg(test)]
mod integrity_tests {
    use super::*;
    use crate::test_support::{seed_comic_for_routes, TestServer};
    use std::io::Cursor;

    /// 生成一张可解码的小 JPEG。
    fn jpeg_bytes() -> Vec<u8> {
        let image = image::RgbImage::from_pixel(2, 2, image::Rgb([30, 120, 200]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Jpeg)
            .unwrap();
        bytes
    }

    /// 单章检查覆盖目录不存在、空目录、损坏图片、缺页与正常章节。
    #[test]
    fn 单章完整性检查覆盖空目录损坏与缺页() {
        let dir = tempfile::tempdir().unwrap();
        assert!(inspect_chapter_integrity(1, &dir.path().join("missing")).is_none());

        let empty = dir.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        let issue = inspect_chapter_integrity(2, &empty).unwrap();
        assert_eq!(issue.kind, "empty");

        let valid = dir.path().join("valid");
        std::fs::create_dir_all(&valid).unwrap();
        std::fs::write(valid.join("1.jpg"), jpeg_bytes()).unwrap();
        std::fs::write(valid.join("2.jpg"), jpeg_bytes()).unwrap();
        assert!(inspect_chapter_integrity(3, &valid).is_none());

        // 非数字文件名不推断缺页，但损坏/空文件仍会报告。
        let loose = dir.path().join("loose");
        std::fs::create_dir_all(&loose).unwrap();
        std::fs::write(loose.join("cover.jpg"), b"not image").unwrap();
        let issue = inspect_chapter_integrity(4, &loose).unwrap();
        assert_eq!(issue.kind, "corruptImage");
        assert!(issue.detail.contains("图片损坏或为空：cover.jpg"));

        // 多于 5 个损坏文件时用总数摘要。
        let many_bad = dir.path().join("many-bad");
        std::fs::create_dir_all(&many_bad).unwrap();
        for index in 1..=6 {
            std::fs::write(many_bad.join(format!("{index}.jpg")), b"").unwrap();
        }
        let issue = inspect_chapter_integrity(5, &many_bad).unwrap();
        assert_eq!(issue.kind, "corruptImage");
        assert!(issue.detail.contains("等 6 个文件"), "{}", issue.detail);

        // 缺页超过 10 个时摘要剩余页数。
        let gaps = dir.path().join("gaps");
        std::fs::create_dir_all(&gaps).unwrap();
        for index in [1_u32, 13, 14, 15] {
            std::fs::write(gaps.join(format!("{index}.jpg")), jpeg_bytes()).unwrap();
        }
        let issue = inspect_chapter_integrity(6, &gaps).unwrap();
        assert_eq!(issue.kind, "missingPages");
        assert!(issue.detail.contains("等 11 页"), "{}", issue.detail);

        // 文件为非图片或子目录时忽略。
        let ignored = dir.path().join("ignored");
        std::fs::create_dir_all(ignored.join("sub.jpg")).unwrap();
        std::fs::write(ignored.join("note.txt"), b"x").unwrap();
        assert_eq!(
            inspect_chapter_integrity(7, &ignored).unwrap().kind,
            "empty"
        );
    }

    /// 漫画完整性检查能发现有效章节、空目录章节与损坏章节，并走并行接口返回。
    #[tokio::test]
    async fn 漫画完整性检查覆盖扫描章节与元数据章节() {
        let server = TestServer::new();
        let comic = seed_comic_for_routes(&server, 901);
        let app = server.app.clone();
        let report = check_comic_integrity_sync(&app, 901).unwrap();
        assert_eq!(report.comic_id, 901);
        assert_eq!(report.checked_chapters, 1);
        assert!(report.issues.is_empty());

        let comic_dir = comic.comic_download_dir.clone().unwrap();
        // 只有元数据、没有图片的章节目录也要报告异常。
        let empty_dir = comic_dir.join("第2话");
        std::fs::create_dir_all(&empty_dir).unwrap();
        std::fs::write(
            empty_dir.join("章节元数据.json"),
            r#"{"chapterId":2,"isPdfExported":false,"isCbzExported":false}"#,
        )
        .unwrap();
        let report = check_comic_integrity_sync(&app, 901).unwrap();
        assert_eq!(report.checked_chapters, 2);
        assert_eq!(report.issues.len(), 1);
        assert_eq!(report.issues[0].chapter_id, 2);
        assert_eq!(report.issues[0].kind, "empty");

        // 把第 1 话的图片写坏，检查接口应返回损坏章节。
        let chapter_dir = comic.chapter_infos[0].chapter_download_dir.clone().unwrap();
        for entry in std::fs::read_dir(&chapter_dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("jpg") {
                std::fs::write(path, b"broken").unwrap();
            }
        }
        let Json(handler_report) =
            check_comic_integrity(State(server.state.clone()), AxumPath(901))
                .await
                .unwrap();
        assert!(handler_report
            .issues
            .iter()
            .any(|issue| issue.chapter_id == 1 && issue.kind == "corruptImage"));
    }

    /// 写入一个测试用 CBZ：按给定文件名和内容写入 ZIP 归档。
    fn write_cbz(path: &std::path::Path, entries: &[(&str, &[u8])]) {
        use std::io::Write;
        use zip::{write::SimpleFileOptions, ZipWriter};
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut writer = ZipWriter::new(std::fs::File::create(path).unwrap());
        for (name, bytes) in entries {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    /// 漫画完整性检查覆盖仅导出归档的章节、损坏归档、归档缺页与可回退归档的空目录。
    #[tokio::test]
    async fn 漫画完整性检查覆盖归档章节() {
        use jmcomic_core::types::ChapterInfo;

        let server = TestServer::new();
        let mut comic = seed_comic_for_routes(&server, 905);
        let comic_dir = comic.comic_download_dir.clone().unwrap();
        let export_comic_dir = comic.get_comic_export_dir(&server.app).unwrap();
        let cbz_dir = export_comic_dir.join("cbz");

        // 第2话：有效归档（目录不存在）。
        write_cbz(
            &cbz_dir.join("第2话.cbz"),
            &[("1.jpg", &jpeg_bytes()), ("2.jpg", &jpeg_bytes())],
        );
        // 第3话：归档缺页（1、3 存在，缺第 2 页）。
        write_cbz(
            &cbz_dir.join("第3话.cbz"),
            &[("1.jpg", &jpeg_bytes()), ("3.jpg", &jpeg_bytes())],
        );
        // 第4话：根本不是 ZIP。
        std::fs::create_dir_all(&cbz_dir).unwrap();
        std::fs::write(cbz_dir.join("第4话.cbz"), b"not a zip").unwrap();
        // 第5话：归档内单张图片损坏。
        write_cbz(&cbz_dir.join("第5话.cbz"), &[("1.jpg", b"broken")]);
        // 第6话：超过 5 个损坏文件时使用总数摘要。
        let broken_names = ["1.jpg", "2.jpg", "3.jpg", "4.jpg", "5.jpg", "6.jpg"];
        let broken_entries: Vec<(&str, &[u8])> = broken_names
            .iter()
            .map(|name| (*name, b"broken".as_slice()))
            .collect();
        write_cbz(&cbz_dir.join("第6话.cbz"), &broken_entries);
        // 第7话：目录为空但同名归档有效，阅读器可回退读归档，不应误报。
        let empty_dir = comic_dir.join("第7话");
        std::fs::create_dir_all(&empty_dir).unwrap();
        std::fs::write(
            empty_dir.join("章节元数据.json"),
            r#"{"chapterId":7,"isPdfExported":false,"isCbzExported":true}"#,
        )
        .unwrap();
        write_cbz(&cbz_dir.join("第7话.cbz"), &[("1.jpg", &jpeg_bytes())]);

        for (chapter_id, title) in [
            (2, "第2话"),
            (3, "第3话"),
            (4, "第4话"),
            (5, "第5话"),
            (6, "第6话"),
            (7, "第7话"),
        ] {
            comic.chapter_infos.push(ChapterInfo {
                chapter_id,
                chapter_title: title.to_string(),
                order: chapter_id,
                is_cbz_exported: true,
                ..Default::default()
            });
        }
        std::fs::write(
            comic_dir.join("元数据.json"),
            serde_json::to_string(&comic).unwrap(),
        )
        .unwrap();

        let report = check_comic_integrity_sync(&server.app, 905).unwrap();
        assert_eq!(report.checked_chapters, 7, "{report:?}");
        let issues: std::collections::HashMap<i64, &ChapterIntegrityIssue> = report
            .issues
            .iter()
            .map(|issue| (issue.chapter_id, issue))
            .collect();
        assert_eq!(issues.len(), 4, "{report:?}");
        assert_eq!(issues[&3].kind, "missingPages");
        assert!(
            issues[&3].detail.contains("归档缺少页码：2"),
            "{}",
            issues[&3].detail
        );
        assert_eq!(issues[&4].kind, "corruptArchive");
        assert!(
            issues[&4].detail.contains("归档无法读取"),
            "{}",
            issues[&4].detail
        );
        assert_eq!(issues[&5].kind, "corruptArchive");
        assert!(
            issues[&5]
                .detail
                .contains("归档内图片损坏或无法识别：1.jpg"),
            "{}",
            issues[&5].detail
        );
        assert_eq!(issues[&6].kind, "corruptArchive");
        assert!(
            issues[&6].detail.contains("等 6 个文件"),
            "{}",
            issues[&6].detail
        );
        assert!(!issues.contains_key(&2));
        assert!(!issues.contains_key(&7));
    }

    /// 漫画不存在时返回 404，元数据损坏时返回读取失败。
    #[test]
    fn 漫画完整性检查拒绝缺失或损坏的漫画() {
        let server = TestServer::new();
        assert!(check_comic_integrity_sync(&server.app, 404).is_err());

        let comic = seed_comic_for_routes(&server, 902);
        let comic_dir = comic.comic_download_dir.clone().unwrap();
        // id 能被目录扫描识别，但完整元数据反序列化失败。
        std::fs::write(
            comic_dir.join("元数据.json"),
            br#"{"id":902,"chapter_infos":"broken"}"#,
        )
        .unwrap();
        let err = check_comic_integrity_sync(&server.app, 902).unwrap_err();
        assert!(err.message.contains("读取漫画元数据失败"));
    }
}
