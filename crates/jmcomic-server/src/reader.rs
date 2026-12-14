use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, RwLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Body,
    extract::{Path as AxumPath, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use eyre::WrapErr;
use jmcomic_core::{types::Comic, utils, AppHandle};
use serde::{Deserialize, Serialize};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt, SeekFrom},
};
use tokio_util::io::ReaderStream;

use crate::{
    auth::CurrentUser,
    db::ReadingProgressRow,
    error::{ApiResult, AppError},
    state::ServerState,
};

/// 页面清单缓存时间。下载完成后章节目录 mtime 会变化，能及时失效。
const PAGE_CACHE_TTL: Duration = Duration::from_secs(30);
const PAGE_CACHE_MAX_ENTRIES: usize = 64;
/// 章节定位缓存。阅读时每张图片都会请求一次，不能每次都重新解析整本漫画的元数据。
const CHAPTER_CACHE_TTL: Duration = Duration::from_secs(30);
const CHAPTER_CACHE_MAX_ENTRIES: usize = 256;
/// 单页图片流缓冲。漫画单页通常几十 KB 到几 MB，64KB 能减少系统调用。
const IMAGE_STREAM_BUFFER: usize = 64 * 1024;

static PAGE_CACHE: OnceLock<RwLock<HashMap<PathBuf, PageCacheEntry>>> = OnceLock::new();
static CHAPTER_CACHE: OnceLock<RwLock<HashMap<ChapterCacheKey, ChapterCacheEntry>>> =
    OnceLock::new();

struct PageCacheEntry {
    modified: Option<SystemTime>,
    created_at: Instant,
    pages: Arc<Vec<PathBuf>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ChapterCacheKey {
    download_root: PathBuf,
    comic_id: i64,
    chapter_id: i64,
}

#[derive(Clone)]
struct ChapterCacheEntry {
    resolved: PathBuf,
    created_at: Instant,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageInfo {
    /// 从 1 开始，和前端页码、进度表保持一致。
    pub page: i64,
    pub url: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageList {
    pub pages: Vec<PageInfo>,
    pub page_count: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingProgressResponse {
    pub comic_id: i64,
    pub chapter_id: i64,
    pub page: i64,
    pub page_count: i64,
    pub completed: bool,
    pub updated_at: i64,
}

impl From<ReadingProgressRow> for ReadingProgressResponse {
    fn from(row: ReadingProgressRow) -> Self {
        Self {
            comic_id: row.comic_id,
            chapter_id: row.chapter_id,
            page: row.page,
            page_count: row.page_count,
            completed: row.completed,
            updated_at: row.updated_at,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressQuery {
    pub comic_id: i64,
    pub chapter_id: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProgressRequest {
    pub comic_id: i64,
    pub chapter_id: i64,
    pub page: i64,
    pub page_count: i64,
    #[serde(default)]
    pub completed: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct ContinueQuery {
    #[serde(default = "default_continue_limit")]
    pub limit: i64,
}

fn default_continue_limit() -> i64 {
    12
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinueReadingItem {
    pub comic_id: i64,
    pub comic_name: String,
    pub cover_url: String,
    pub chapter_id: i64,
    pub chapter_title: String,
    pub page: i64,
    pub page_count: i64,
    pub updated_at: i64,
}

/// 本地封面。只允许下载目录内、由元数据定位到的 `cover.jpg`。
pub async fn cover(
    State(state): State<ServerState>,
    AxumPath(comic_id): AxumPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let app = state.app.clone();
    let path = tokio::task::spawn_blocking(move || resolve_cover_sync(&app, comic_id))
        .await
        .map_err(AppError::internal)??;
    serve_image(path, headers).await
}

/// 章节页面清单。按章节按需读取目录，不在启动时扫描整库图片。
pub async fn pages(
    State(state): State<ServerState>,
    AxumPath((comic_id, chapter_id)): AxumPath<(i64, i64)>,
) -> ApiResult<Json<PageList>> {
    let app = state.app.clone();
    let pages = tokio::task::spawn_blocking(move || {
        let chapter_dir = resolve_chapter_dir_sync(&app, comic_id, chapter_id)?;
        get_pages(&chapter_dir).map_err(|err| AppError::from_eyre("读取章节页面失败", err))
    })
    .await
    .map_err(AppError::internal)??;

    let page_count = pages.len() as i64;
    let pages = pages
        .iter()
        .enumerate()
        .map(|(index, _)| PageInfo {
            page: index as i64 + 1,
            url: page_url(comic_id, chapter_id, index as i64 + 1),
        })
        .collect();
    Ok(Json(PageList { pages, page_count }))
}

/// 单页图片流。支持 Range 和 ETag，方便浏览器只取需要的字节并复用缓存。
pub async fn page_image(
    State(state): State<ServerState>,
    AxumPath((comic_id, chapter_id, page)): AxumPath<(i64, i64, i64)>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let app = state.app.clone();
    let path = tokio::task::spawn_blocking(move || {
        if page <= 0 {
            return Err(AppError::not_found("页码不存在"));
        }
        let chapter_dir = resolve_chapter_dir_sync(&app, comic_id, chapter_id)?;
        let pages =
            get_pages(&chapter_dir).map_err(|err| AppError::from_eyre("读取章节页面失败", err))?;
        let index = usize::try_from(page - 1).map_err(|_| AppError::not_found("页码不存在"))?;
        pages
            .get(index)
            .cloned()
            .ok_or_else(|| AppError::not_found("页码不存在"))
    })
    .await
    .map_err(AppError::internal)??;
    serve_image(path, headers).await
}

pub async fn get_progress(
    State(state): State<ServerState>,
    axum::extract::Extension(user): axum::extract::Extension<CurrentUser>,
    Query(query): Query<ProgressQuery>,
) -> ApiResult<Json<Option<ReadingProgressResponse>>> {
    let progress = state
        .db
        .get_reading_progress(user.id, query.comic_id, query.chapter_id)
        .map_err(AppError::internal)?;
    Ok(Json(progress.map(Into::into)))
}

/// 保存阅读进度。翻页时前端会节流调用，不要求每次滚动都写库。
pub async fn save_progress(
    State(state): State<ServerState>,
    axum::extract::Extension(user): axum::extract::Extension<CurrentUser>,
    Json(payload): Json<SaveProgressRequest>,
) -> ApiResult<Json<ReadingProgressResponse>> {
    if payload.comic_id <= 0 || payload.chapter_id <= 0 {
        return Err(AppError::bad_request("漫画或章节 ID 无效"));
    }
    if payload.page_count <= 0 || payload.page_count > 100_000 {
        return Err(AppError::bad_request("页面总数无效"));
    }
    if !(0..=payload.page_count).contains(&payload.page) {
        return Err(AppError::bad_request("页码超出范围"));
    }

    let completed = payload
        .completed
        .unwrap_or(payload.page >= payload.page_count && payload.page > 0);
    // “标记已读”可以只传 completed=true，页码会归一化到最后一页。
    let page = if completed {
        payload.page_count
    } else {
        payload.page
    };
    let progress = state
        .db
        .save_reading_progress(
            user.id,
            payload.comic_id,
            payload.chapter_id,
            page,
            payload.page_count,
            completed,
        )
        .map_err(AppError::internal)?;
    Ok(Json(progress.into()))
}

pub async fn continue_reading(
    State(state): State<ServerState>,
    axum::extract::Extension(user): axum::extract::Extension<CurrentUser>,
    Query(query): Query<ContinueQuery>,
) -> ApiResult<Json<Vec<ContinueReadingItem>>> {
    let limit = query.limit.clamp(1, 24);
    let rows = state
        .db
        .recent_reading_progress(user.id, limit)
        .map_err(AppError::internal)?;
    if rows.is_empty() {
        return Ok(Json(Vec::new()));
    }

    let app = state.app.clone();
    let items =
        tokio::task::spawn_blocking(move || build_continue_items(&app, rows, limit as usize))
            .await
            .map_err(AppError::internal)??;
    Ok(Json(items))
}

fn build_continue_items(
    app: &AppHandle,
    rows: Vec<ReadingProgressRow>,
    limit: usize,
) -> ApiResult<Vec<ContinueReadingItem>> {
    let id_to_dir_map = utils::create_id_to_dir_map(app).map_err(AppError::internal)?;
    let cache_ttl_sec = app.config_ref().read().dir_scan_cache_ttl_sec;
    let mut seen_comics = std::collections::HashSet::new();
    let mut items = Vec::new();

    for row in rows {
        // 同一本漫画只保留最近的一章，避免“继续阅读”被同一本漫画刷屏。
        if !seen_comics.insert(row.comic_id) {
            continue;
        }
        let Some(comic_dir) = id_to_dir_map.get(&row.comic_id) else {
            continue;
        };
        let metadata_path = comic_dir.join("元数据.json");
        let Ok(comic) = Comic::from_metadata(&metadata_path, cache_ttl_sec) else {
            continue;
        };
        let Some(chapter) = comic
            .chapter_infos
            .iter()
            .find(|chapter| chapter.chapter_id == row.chapter_id)
        else {
            continue;
        };
        if chapter.is_downloaded != Some(true) || chapter.chapter_download_dir.is_none() {
            continue;
        }
        items.push(ContinueReadingItem {
            comic_id: row.comic_id,
            comic_name: comic.name.clone(),
            cover_url: format!("/api/v1/library/comics/{}/cover", row.comic_id),
            chapter_id: row.chapter_id,
            chapter_title: chapter.chapter_title.clone(),
            page: row.page,
            page_count: row.page_count,
            updated_at: row.updated_at,
        });
        if items.len() >= limit {
            break;
        }
    }
    Ok(items)
}

fn resolve_cover_sync(app: &AppHandle, comic_id: i64) -> Result<PathBuf, AppError> {
    let root = download_root(app);
    let comic = load_comic_sync(app, comic_id)?;
    let path = comic
        .get_cover_path()
        .map_err(|_| AppError::not_found("封面不存在"))?;
    check_file_under_root(&root, &path)
}

fn resolve_chapter_dir_sync(
    app: &AppHandle,
    comic_id: i64,
    chapter_id: i64,
) -> Result<PathBuf, AppError> {
    let root = download_root(app);
    if let Some(path) = cached_chapter_dir(&root, comic_id, chapter_id) {
        return Ok(path);
    }

    let comic = load_comic_sync(app, comic_id)?;
    let chapter = comic
        .chapter_infos
        .iter()
        .find(|chapter| chapter.chapter_id == chapter_id)
        .ok_or_else(|| AppError::not_found("章节不存在"))?;
    if chapter.is_downloaded != Some(true) {
        return Err(AppError::not_found("章节尚未下载完成"));
    }
    let dir = chapter
        .chapter_download_dir
        .as_ref()
        .ok_or_else(|| AppError::not_found("章节目录不存在"))?;
    let resolved = check_dir_under_root(&root, dir)?;
    insert_chapter_cache(root, comic_id, chapter_id, resolved.clone());
    Ok(resolved)
}

fn cached_chapter_dir(root: &Path, comic_id: i64, chapter_id: i64) -> Option<PathBuf> {
    let cache = CHAPTER_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    let entry = cache
        .read()
        .ok()?
        .get(&ChapterCacheKey {
            download_root: root.to_path_buf(),
            comic_id,
            chapter_id,
        })?
        .clone();
    if entry.created_at.elapsed() >= CHAPTER_CACHE_TTL {
        return None;
    }
    // 缓存命中也要重新 canonicalize：章节目录可能在 TTL 内被替换成指向下载目录外的链接。
    let resolved = entry.resolved.canonicalize().ok()?;
    if !resolved.starts_with(root) || !resolved.is_dir() {
        return None;
    }
    Some(resolved)
}

fn insert_chapter_cache(root: PathBuf, comic_id: i64, chapter_id: i64, resolved: PathBuf) {
    let cache = CHAPTER_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    let Ok(mut cache) = cache.write() else {
        return;
    };
    if cache.len() >= CHAPTER_CACHE_MAX_ENTRIES {
        if let Some(oldest) = cache
            .iter()
            .min_by_key(|(_, entry)| entry.created_at)
            .map(|(key, _)| key.clone())
        {
            cache.remove(&oldest);
        }
    }
    cache.insert(
        ChapterCacheKey {
            download_root: root,
            comic_id,
            chapter_id,
        },
        ChapterCacheEntry {
            resolved,
            created_at: Instant::now(),
        },
    );
}

fn load_comic_sync(app: &AppHandle, comic_id: i64) -> Result<Comic, AppError> {
    let id_to_dir_map = utils::create_id_to_dir_map(app).map_err(AppError::internal)?;
    let comic_dir = id_to_dir_map
        .get(&comic_id)
        .ok_or_else(|| AppError::not_found("漫画不存在"))?;
    let cache_ttl_sec = app.config_ref().read().dir_scan_cache_ttl_sec;
    Comic::from_metadata(&comic_dir.join("元数据.json"), cache_ttl_sec)
        .map_err(|err| AppError::from_eyre("读取漫画元数据失败", err))
}

fn download_root(app: &AppHandle) -> PathBuf {
    let dir = app.config_ref().read().download_dir.clone();
    dir.canonicalize().unwrap_or(dir)
}

fn check_file_under_root(root: &Path, path: &Path) -> Result<PathBuf, AppError> {
    let canonical = path
        .canonicalize()
        .map_err(|_| AppError::not_found("文件不存在"))?;
    if !canonical.starts_with(root) || !canonical.is_file() {
        return Err(AppError::not_found("文件不存在"));
    }
    Ok(canonical)
}

fn check_dir_under_root(root: &Path, path: &Path) -> Result<PathBuf, AppError> {
    let canonical = path
        .canonicalize()
        .map_err(|_| AppError::not_found("章节目录不存在"))?;
    if !canonical.starts_with(root) || !canonical.is_dir() {
        return Err(AppError::not_found("章节目录不存在"));
    }
    Ok(canonical)
}

fn page_url(comic_id: i64, chapter_id: i64, page: i64) -> String {
    format!("/api/v1/library/comics/{comic_id}/chapters/{chapter_id}/pages/{page}")
}

fn get_pages(chapter_dir: &Path) -> eyre::Result<Arc<Vec<PathBuf>>> {
    let modified = chapter_dir
        .metadata()
        .ok()
        .and_then(|metadata| metadata.modified().ok());
    let cache = PAGE_CACHE.get_or_init(|| RwLock::new(HashMap::new()));

    if let Ok(cache) = cache.read() {
        if let Some(entry) = cache.get(chapter_dir) {
            if entry.modified == modified && entry.created_at.elapsed() < PAGE_CACHE_TTL {
                return Ok(Arc::clone(&entry.pages));
            }
        }
    }

    let pages = Arc::new(collect_page_files(chapter_dir)?);
    if let Ok(mut cache) = cache.write() {
        if cache.len() >= PAGE_CACHE_MAX_ENTRIES {
            if let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, entry)| entry.created_at)
                .map(|(path, _)| path.clone())
            {
                cache.remove(&oldest);
            }
        }
        cache.insert(
            chapter_dir.to_path_buf(),
            PageCacheEntry {
                modified,
                created_at: Instant::now(),
                pages: Arc::clone(&pages),
            },
        );
    }
    Ok(pages)
}

/// 只接受浏览器能直接显示的图片格式；`章节元数据.json` 等文件会被过滤。
fn collect_page_files(chapter_dir: &Path) -> eyre::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(chapter_dir)
        .wrap_err_with(|| format!("读取章节目录 `{}` 失败", chapter_dir.display()))?
    {
        let entry = entry?;
        // 不跟随符号链接，避免通过章节目录里的链接读取下载目录之外的文件。
        let file_type = entry.file_type()?;
        if !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        if is_supported_image(&path) {
            files.push(path);
        }
    }
    // 下载器按 0001、0002 命名，按文件名排序即可保持阅读顺序。
    // 预先缓存小写排序键，避免比较器对每个文件名重复分配字符串。
    files.sort_by_cached_key(|path| {
        path.file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    Ok(files)
}

fn is_supported_image(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    ["jpg", "jpeg", "png", "webp", "gif", "avif", "bmp"]
        .iter()
        .any(|supported| extension.eq_ignore_ascii_case(supported))
}

async fn serve_image(path: PathBuf, headers: HeaderMap) -> ApiResult<Response> {
    let metadata = tokio::fs::metadata(&path)
        .await
        .map_err(|_| AppError::not_found("图片不存在"))?;
    if !metadata.is_file() {
        return Err(AppError::not_found("图片不存在"));
    }
    let file_len = metadata.len();
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let etag = format!("\"{modified:x}-{file_len:x}\"");

    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .any(|part| part.trim() == etag || part.trim() == "*")
        })
    {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        response.headers_mut().insert(
            header::ETAG,
            HeaderValue::from_str(&etag).map_err(AppError::internal)?,
        );
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=600"),
        );
        return Ok(response);
    }

    let range = match headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
    {
        Some(value) => match parse_range(value, file_len) {
            Some(range) => Some(range),
            None => return range_not_satisfiable(file_len),
        },
        None => None,
    };

    let (start, end, status) = match range {
        Some((start, end)) => (start, end, StatusCode::PARTIAL_CONTENT),
        None => {
            if file_len == 0 {
                return Err(AppError::not_found("图片为空"));
            }
            (0, file_len - 1, StatusCode::OK)
        }
    };
    let length = end - start + 1;

    let mut file = File::open(&path)
        .await
        .map_err(|_| AppError::not_found("图片不存在"))?;
    if start > 0 {
        file.seek(SeekFrom::Start(start))
            .await
            .map_err(AppError::internal)?;
    }
    let stream = ReaderStream::with_capacity(file.take(length), IMAGE_STREAM_BUFFER);
    let mut response = Response::new(Body::from_stream(stream));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(
            mime_guess::from_path(&path)
                .first_or_octet_stream()
                .as_ref(),
        )
        .map_err(AppError::internal)?,
    );
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(
        header::ETAG,
        HeaderValue::from_str(&etag).map_err(AppError::internal)?,
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=600"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("inline"),
    );
    if status == StatusCode::PARTIAL_CONTENT {
        headers.insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{file_len}"))
                .map_err(AppError::internal)?,
        );
    }
    Ok(response)
}

/// 只支持单段 Range；浏览器正常加载单张图片只会发送一段。
fn parse_range(value: &str, file_len: u64) -> Option<(u64, u64)> {
    if file_len == 0 {
        return None;
    }
    let value = value.strip_prefix("bytes=")?;
    if value.contains(',') {
        return None;
    }
    let (start, end) = value.split_once('-')?;
    if start.is_empty() {
        // bytes=-500：取最后 500 字节。
        let suffix = end.parse::<u64>().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = file_len.saturating_sub(suffix);
        return Some((start, file_len - 1));
    }
    let start = start.parse::<u64>().ok()?;
    let end = if end.is_empty() {
        file_len - 1
    } else {
        end.parse::<u64>().ok()?
    };
    if start >= file_len || end >= file_len || start > end {
        return None;
    }
    Some((start, end))
}

fn range_not_satisfiable(file_len: u64) -> ApiResult<Response> {
    let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
    response.headers_mut().insert(
        header::CONTENT_RANGE,
        HeaderValue::from_str(&format!("bytes */{file_len}")).map_err(AppError::internal)?,
    );
    Ok(response)
}

/// 读取章节内的图片时，章节元数据只用来定位目录；具体页码由目录内文件名顺序决定。
#[cfg(test)]
mod tests {
    use super::{
        cached_chapter_dir, collect_page_files, insert_chapter_cache, is_supported_image,
        parse_range,
    };
    use std::path::Path;

    #[test]
    fn range_parser_handles_normal_open_and_suffix_ranges() {
        assert_eq!(parse_range("bytes=0-99", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=50-", 100), Some((50, 99)));
        assert_eq!(parse_range("bytes=-20", 100), Some((80, 99)));
        assert_eq!(parse_range("bytes=100-200", 100), None);
        assert_eq!(parse_range("bytes=0-1,3-4", 100), None);
    }

    #[test]
    fn image_filter_is_case_insensitive_and_rejects_metadata() {
        assert!(is_supported_image(Path::new("0001.JPG")));
        assert!(is_supported_image(Path::new("0002.webp")));
        assert!(!is_supported_image(Path::new("章节元数据.json")));
        assert!(!is_supported_image(Path::new("0001.txt")));
    }

    #[test]
    fn chapter_cache_revalidates_directory_after_replacement() {
        let root = std::env::temp_dir().join(format!(
            "jmcomic-reader-chapter-cache-{}-{}",
            std::process::id(),
            line!()
        ));
        let chapter = root.join("chapter");
        std::fs::create_dir_all(&chapter).unwrap();
        let root = root.canonicalize().unwrap();
        let chapter = chapter.canonicalize().unwrap();
        insert_chapter_cache(root.clone(), 1, 2, chapter.clone());
        assert_eq!(cached_chapter_dir(&root, 1, 2), Some(chapter.clone()));

        std::fs::remove_dir_all(&chapter).unwrap();
        assert_eq!(cached_chapter_dir(&root, 1, 2), None);

        #[cfg(unix)]
        {
            let outside = root.parent().unwrap().join(format!(
                "jmcomic-reader-outside-{}-{}",
                std::process::id(),
                line!()
            ));
            std::fs::create_dir_all(&outside).unwrap();
            std::os::unix::fs::symlink(&outside, &chapter).unwrap();
            // 章节目录被替换成指向下载目录外的链接后，缓存不能继续放行。
            assert_eq!(cached_chapter_dir(&root, 1, 2), None);
            std::fs::remove_dir_all(&outside).unwrap();
        }

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn page_files_are_sorted_and_non_images_ignored() {
        let dir = std::env::temp_dir().join(format!(
            "jmcomic-reader-pages-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("0010.png"), b"x").unwrap();
        std::fs::write(dir.join("0002.jpg"), b"x").unwrap();
        std::fs::write(dir.join("0001.webp"), b"x").unwrap();
        std::fs::write(dir.join("章节元数据.json"), b"{}").unwrap();

        let pages = collect_page_files(&dir).unwrap();
        let names = pages
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().to_string())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["0001.webp", "0002.jpg", "0010.png"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
