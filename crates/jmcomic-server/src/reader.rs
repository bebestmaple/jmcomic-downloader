use std::{
    collections::HashMap,
    io::Cursor,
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
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use eyre::WrapErr;
use image::{
    codecs::{jpeg::JpegEncoder, webp::WebPEncoder},
    ExtendedColorType, ImageEncoder,
};
use jmcomic_core::{
    config::{Config, ReaderImageTranscodeFormat},
    types::Comic,
    utils, AppHandle,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt, SeekFrom},
    sync::Semaphore,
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
/// 阅读图片缓存目录，放在 data 下，Docker 备份或迁移时会一起带走。
pub const READER_CACHE_DIR: &str = "cache/reader-images";
/// 缓存键版本。转换策略变化时提升，避免读到旧算法的文件。
const READER_CACHE_KEY_VERSION: &str = "v3";
const CACHE_CONTROL_SHORT: &str = "private, max-age=600";
const CACHE_CONTROL_IMMUTABLE: &str = "private, max-age=31536000, immutable";
/// 转码是 CPU 和内存密集型操作；低配 NAS 上必须限制并发，不能跟随图片请求无限展开。
/// 按可用核心数的一半限制在 1..=4：双核 NAS 只跑 1 个转码，避免解码和编码同时抢内存；
/// 多核服务器最多 4 个，避免磁盘和内存带宽成为新的瓶颈。
fn transcode_max_concurrency() -> usize {
    std::thread::available_parallelism().map_or(1, |cores| (cores.get() / 2).clamp(1, 4))
}

static PAGE_CACHE: OnceLock<RwLock<HashMap<PathBuf, PageCacheEntry>>> = OnceLock::new();
static CHAPTER_CACHE: OnceLock<RwLock<HashMap<ChapterCacheKey, ChapterCacheEntry>>> =
    OnceLock::new();
static TRANSCODE_LIMITER: OnceLock<Semaphore> = OnceLock::new();

struct PageCacheEntry {
    modified: Option<SystemTime>,
    created_at: Instant,
    pages: Arc<Vec<PageFile>>,
}

#[derive(Clone, Debug)]
struct PageFile {
    path: PathBuf,
    /// 文件名相同但内容被替换时，ETag 和前端缓存键都要变化。
    version: String,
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

/// 前端页面清单里的版本号。命中时允许浏览器长期缓存；参数不匹配则只短暂缓存。
#[derive(Debug, Default, Deserialize)]
pub struct PageImageQuery {
    #[serde(default)]
    pub v: Option<String>,
    /// 转码配置指纹；转码开关、格式或质量变化后前端 URL 也会变化。
    #[serde(default)]
    pub m: Option<String>,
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
    serve_plain_image(path, headers).await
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

    let config = state.app.config_ref().read().clone();
    let media_token = reader_media_token(&config);
    let page_count = pages.len() as i64;
    let pages = pages
        .iter()
        .enumerate()
        .map(|(index, page)| PageInfo {
            page: index as i64 + 1,
            url: page_url(
                comic_id,
                chapter_id,
                index as i64 + 1,
                &page.version,
                &media_token,
            ),
        })
        .collect();
    Ok(Json(PageList { pages, page_count }))
}

/// 单页图片流。支持 Range 和 ETag，方便浏览器只取需要的字节并复用缓存。
pub async fn page_image(
    State(state): State<ServerState>,
    AxumPath((comic_id, chapter_id, page)): AxumPath<(i64, i64, i64)>,
    Query(query): Query<PageImageQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let app = state.app.clone();
    let page_file = tokio::task::spawn_blocking(move || {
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

    let config = state.app.config_ref().read().clone();
    let cache_dir = state.paths.data_dir.join(READER_CACHE_DIR);
    serve_image(&page_file, &headers, &config, &cache_dir, &query).await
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

fn page_url(comic_id: i64, chapter_id: i64, page: i64, version: &str, media_token: &str) -> String {
    format!(
        "/api/v1/library/comics/{comic_id}/chapters/{chapter_id}/pages/{page}?v={version}&m={media_token}"
    )
}

/// 转码配置指纹。它进入页面 URL，因此切换格式或质量后浏览器不会继续使用旧缓存。
fn reader_media_token(config: &Config) -> String {
    if !config.reader_image_transcode_enabled {
        return "orig".to_string();
    }
    format!(
        "{}-{}-q{}-p{}",
        READER_CACHE_KEY_VERSION,
        config.reader_image_transcode_format.cache_key(),
        config.reader_image_quality,
        config.reader_image_max_pixels_megapixels
    )
}

fn get_pages(chapter_dir: &Path) -> eyre::Result<Arc<Vec<PageFile>>> {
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
fn collect_page_files(chapter_dir: &Path) -> eyre::Result<Vec<PageFile>> {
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
        if !is_supported_image(&path) {
            continue;
        }
        let metadata = entry.metadata()?;
        files.push(PageFile {
            path,
            version: source_version(&metadata),
        });
    }
    // 下载器按 0001、0002 命名，按文件名排序即可保持阅读顺序。
    // 预先缓存小写排序键，避免比较器对每个文件名重复分配字符串。
    files.sort_by_cached_key(|page| {
        page.path
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    Ok(files)
}

fn source_version(metadata: &std::fs::Metadata) -> String {
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{modified:x}-{:x}", metadata.len())
}

fn is_supported_image(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
        return false;
    };
    ["jpg", "jpeg", "png", "webp", "gif", "avif", "bmp"]
        .iter()
        .any(|supported| extension.eq_ignore_ascii_case(supported))
}

async fn serve_plain_image(path: PathBuf, headers: HeaderMap) -> ApiResult<Response> {
    let metadata = tokio::fs::metadata(&path)
        .await
        .map_err(|_| AppError::not_found("图片不存在"))?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(AppError::not_found("图片不存在"));
    }
    let version = source_version(&metadata);
    let content_type = mime_guess::from_path(&path)
        .first_or_octet_stream()
        .to_string();
    let etag = format!("\"{version}-o\"");
    serve_file(
        &path,
        &headers,
        &etag,
        &content_type,
        CACHE_CONTROL_SHORT,
        false,
    )
    .await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImageTarget {
    Jpeg,
    Webp,
    Png,
}

impl ImageTarget {
    fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Png => "png",
        }
    }

    fn mime(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Png => "image/png",
        }
    }

    fn etag_suffix(self) -> &'static str {
        match self {
            Self::Jpeg => "j",
            Self::Webp => "w",
            Self::Png => "p",
        }
    }
}

fn choose_target(config: &Config, headers: &HeaderMap, source: &Path) -> Option<ImageTarget> {
    if !config.reader_image_transcode_enabled {
        return None;
    }
    let accept = headers
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("*/*");
    let explicit = match config.reader_image_transcode_format {
        ReaderImageTranscodeFormat::Auto => None,
        ReaderImageTranscodeFormat::Jpeg => Some(ImageTarget::Jpeg),
        ReaderImageTranscodeFormat::Webp => Some(ImageTarget::Webp),
        ReaderImageTranscodeFormat::Png => Some(ImageTarget::Png),
    };
    let target = explicit.unwrap_or_else(|| auto_target(source, accept));
    if !accepts_image(accept, target.mime()) {
        return None;
    }
    // 源文件已经是目标格式时不再重新编码：JPEG 再压一次只会掉画质，其他格式也没有收益。
    if source_extension(source) == target.extension() {
        return None;
    }
    Some(target)
}

fn auto_target(source: &Path, accept: &str) -> ImageTarget {
    let extension = source_extension(source);
    let accepts_webp = accepts_image(accept, "image/webp");
    let accepts_jpeg = accepts_image(accept, "image/jpeg");
    let accepts_png = accepts_image(accept, "image/png");
    // PNG/GIF/BMP 常带透明或大色块，优先无损 WebP；其余情况 JPEG 编码最快，适合低配设备。
    if matches!(extension.as_str(), "png" | "gif" | "bmp") && accepts_webp {
        return ImageTarget::Webp;
    }
    if accepts_jpeg {
        return ImageTarget::Jpeg;
    }
    if accepts_webp {
        return ImageTarget::Webp;
    }
    if accepts_png {
        return ImageTarget::Png;
    }
    ImageTarget::Png
}

fn accepts_image(accept: &str, mime: &str) -> bool {
    accept.split(',').any(|part| {
        let mut pieces = part.split(';');
        let media = pieces.next().unwrap_or("").trim();
        if media != mime && media != "image/*" && media != "*/*" {
            return false;
        }
        let mut quality = 1.0_f32;
        for parameter in pieces {
            let Some((name, value)) = parameter.trim().split_once('=') else {
                continue;
            };
            if name.eq_ignore_ascii_case("q") {
                quality = value.trim().parse().unwrap_or(0.0);
            }
        }
        quality > 0.0
    })
}

fn source_extension(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

async fn serve_image(
    page_file: &PageFile,
    headers: &HeaderMap,
    config: &Config,
    cache_dir: &Path,
    query: &PageImageQuery,
) -> ApiResult<Response> {
    let metadata = tokio::fs::metadata(&page_file.path)
        .await
        .map_err(|_| AppError::not_found("图片不存在"))?;
    if !metadata.is_file() {
        return Err(AppError::not_found("图片不存在"));
    }
    let source_len = metadata.len();
    if source_len == 0 {
        return Err(AppError::not_found("图片为空"));
    }
    // 使用请求时的真实 mtime，而不是页面清单缓存里的旧版本，避免文件被替换后 ETag 仍是旧的。
    let source_version = source_version(&metadata);
    let media_token = reader_media_token(config);
    let versioned = query.v.as_deref() == Some(source_version.as_str())
        && query.m.as_deref() == Some(media_token.as_str());
    let cache_control = if versioned {
        CACHE_CONTROL_IMMUTABLE
    } else {
        CACHE_CONTROL_SHORT
    };
    let target = choose_target(config, headers, &page_file.path);

    let mut served_path = page_file.path.clone();
    let mut content_type = mime_guess::from_path(&served_path)
        .first_or_octet_stream()
        .to_string();
    let mut etag = format!("\"{source_version}-o\"");

    if let Some(target) = target {
        let media_token = reader_media_token(config);
        let cache_path = transcode_cache_path(
            cache_dir,
            &page_file.path,
            &source_version,
            target,
            config.reader_image_quality,
            &media_token,
        );
        if cache_is_fresh(&cache_path, config.reader_image_cache_ttl_hours).await {
            touch_cache(&cache_path);
            served_path = cache_path;
            content_type = target.mime().to_string();
            etag = format!("\"{source_version}-{}\"", target.etag_suffix());
        } else {
            let converted = transcode_to_cache(
                &page_file.path,
                &cache_path,
                target,
                config.reader_image_quality,
                config.reader_image_max_pixels_megapixels,
            )
            .await;
            if converted.is_some() {
                served_path = cache_path;
                content_type = target.mime().to_string();
                etag = format!("\"{source_version}-{}\"", target.etag_suffix());
            } else {
                let _ = tokio::fs::remove_file(&cache_path).await;
            }
        }
    }

    serve_file(
        &served_path,
        headers,
        &etag,
        &content_type,
        cache_control,
        config.reader_image_transcode_enabled,
    )
    .await
}

async fn serve_file(
    path: &Path,
    headers: &HeaderMap,
    etag: &str,
    content_type: &str,
    cache_control: &'static str,
    vary_accept: bool,
) -> ApiResult<Response> {
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|_| AppError::not_found("图片不存在"))?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(AppError::not_found("图片不存在"));
    }
    let file_len = metadata.len();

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
            HeaderValue::from_str(etag).map_err(AppError::internal)?,
        );
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(cache_control),
        );
        if vary_accept {
            response
                .headers_mut()
                .insert(header::VARY, HeaderValue::from_static("Accept"));
        }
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
        None => (0, file_len - 1, StatusCode::OK),
    };
    let length = end - start + 1;

    let mut file = File::open(path)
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
        HeaderValue::from_str(content_type).map_err(AppError::internal)?,
    );
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(
        header::ETAG,
        HeaderValue::from_str(etag).map_err(AppError::internal)?,
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    if vary_accept {
        headers.insert(header::VARY, HeaderValue::from_static("Accept"));
    }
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

fn transcode_cache_path(
    cache_dir: &Path,
    source: &Path,
    source_version: &str,
    target: ImageTarget,
    quality: u8,
    media_token: &str,
) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(READER_CACHE_KEY_VERSION.as_bytes());
    hasher.update([0]);
    hasher.update(source.to_string_lossy().as_bytes());
    hasher.update([0]);
    hasher.update(source_version.as_bytes());
    hasher.update([0]);
    hasher.update(target.extension().as_bytes());
    hasher.update([0]);
    hasher.update(quality.to_string().as_bytes());
    hasher.update([0]);
    hasher.update(media_token.as_bytes());
    let key = URL_SAFE_NO_PAD.encode(hasher.finalize());
    cache_dir.join(format!("{key}.{}", target.extension()))
}

async fn cache_is_fresh(path: &Path, ttl_hours: u64) -> bool {
    let Ok(metadata) = tokio::fs::metadata(path).await else {
        return false;
    };
    if !metadata.is_file() || metadata.len() == 0 {
        return false;
    }
    let Ok(modified) = metadata.modified() else {
        return false;
    };
    let Ok(age) = SystemTime::now().duration_since(modified) else {
        return false;
    };
    age < Duration::from_secs(ttl_hours.max(1) * 3600)
}

fn touch_cache(path: &Path) {
    // 更新时间只用于缓存淘汰排序，不参与 ETag；ETag 来自源文件版本，命中后保持稳定。
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

async fn transcode_to_cache(
    source: &Path,
    cache_path: &Path,
    target: ImageTarget,
    quality: u8,
    max_pixels_megapixels: u64,
) -> Option<u64> {
    let permit = TRANSCODE_LIMITER
        .get_or_init(|| Semaphore::new(transcode_max_concurrency()))
        .acquire()
        .await
        .ok()?;
    let source = source.to_path_buf();
    let cache_path = cache_path.to_path_buf();
    let result = tokio::task::spawn_blocking(move || {
        transcode_image(&source, &cache_path, target, quality, max_pixels_megapixels)
    })
    .await
    .ok()?;
    drop(permit);
    result
}

fn transcode_image(
    source: &Path,
    cache_path: &Path,
    target: ImageTarget,
    quality: u8,
    max_pixels_megapixels: u64,
) -> Option<u64> {
    let source_len = std::fs::metadata(source).ok()?.len();
    let max_pixels = max_pixels_megapixels.saturating_mul(1_000_000);
    let dimensions = image::ImageReader::open(source)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    if u64::from(dimensions.0).saturating_mul(u64::from(dimensions.1)) > max_pixels {
        return None;
    }
    let image = image::ImageReader::open(source)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let mut bytes = Vec::new();
    match target {
        ImageTarget::Jpeg => {
            let rgb = image.to_rgb8();
            JpegEncoder::new_with_quality(&mut bytes, quality)
                .write_image(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    ExtendedColorType::Rgb8,
                )
                .ok()?;
        }
        ImageTarget::Png => {
            image
                .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
                .ok()?;
        }
        ImageTarget::Webp => {
            let (raw, width, height, color) = if image.color().has_alpha() {
                let rgba = image.to_rgba8();
                let (width, height) = rgba.dimensions();
                (
                    rgba.as_raw().to_vec(),
                    width,
                    height,
                    ExtendedColorType::Rgba8,
                )
            } else {
                let rgb = image.to_rgb8();
                let (width, height) = rgb.dimensions();
                (
                    rgb.as_raw().to_vec(),
                    width,
                    height,
                    ExtendedColorType::Rgb8,
                )
            };
            WebPEncoder::new_lossless(&mut Cursor::new(&mut bytes))
                .write_image(&raw, width, height, color)
                .ok()?;
        }
    }
    if bytes.is_empty() || bytes.len() >= source_len as usize {
        return None;
    }
    if let Some(parent) = cache_path.parent() {
        std::fs::create_dir_all(parent).ok()?;
    }
    utils::write_file_atomically(cache_path, &bytes).ok()?;
    Some(bytes.len() as u64)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ReaderCacheCleanupStats {
    pub expired: usize,
    pub oversize: usize,
    pub temporary: usize,
    pub freed_bytes: u64,
}

#[derive(Clone)]
struct CacheFile {
    path: PathBuf,
    len: u64,
    modified: SystemTime,
}

/// 维护任务调用：先按 TTL 删除长期未访问的缓存，再按上限从最旧的文件开始淘汰。
pub fn cleanup_reader_image_cache(
    cache_dir: &Path,
    ttl: Duration,
    max_bytes: u64,
) -> eyre::Result<ReaderCacheCleanupStats> {
    let mut stats = ReaderCacheCleanupStats::default();
    if !cache_dir.is_dir() {
        return Ok(stats);
    }
    let now = SystemTime::now();
    let cutoff = now.checked_sub(ttl).unwrap_or(SystemTime::UNIX_EPOCH);
    let temporary_cutoff = now
        .checked_sub(Duration::from_secs(3600))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(cache_dir)? {
        let entry = entry?;
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let is_temporary = name.starts_with('.') && name.contains(".tmp-");
        if !is_temporary && !is_cache_image(&path) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let len = metadata.len();
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if is_temporary {
            if modified < temporary_cutoff && std::fs::remove_file(&path).is_ok() {
                stats.temporary += 1;
                stats.freed_bytes += len;
            }
            continue;
        }
        if modified < cutoff && std::fs::remove_file(&path).is_ok() {
            stats.expired += 1;
            stats.freed_bytes += len;
            continue;
        }
        entries.push(CacheFile {
            path,
            len,
            modified,
        });
    }

    let mut total: u64 = entries.iter().map(|file| file.len).sum();
    if max_bytes > 0 && total > max_bytes {
        entries.sort_by_key(|file| file.modified);
        for file in entries {
            if total <= max_bytes {
                break;
            }
            if std::fs::remove_file(&file.path).is_ok() {
                total = total.saturating_sub(file.len);
                stats.oversize += 1;
                stats.freed_bytes += file.len;
            }
        }
    }
    Ok(stats)
}

fn is_cache_image(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "webp" | "png"
            )
        })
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
        accepts_image, auto_target, cached_chapter_dir, cleanup_reader_image_cache,
        collect_page_files, insert_chapter_cache, is_supported_image, parse_range,
        transcode_cache_path, transcode_image, ImageTarget,
    };
    use jmcomic_core::config::{Config, ReaderImageTranscodeFormat};
    use std::{
        path::Path,
        time::{Duration, SystemTime},
    };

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
    fn accept_header_negotiation_honors_wildcards_and_zero_quality() {
        assert!(accepts_image(
            "image/avif,image/webp,image/jpeg,*/*;q=0.8",
            "image/webp"
        ));
        assert!(accepts_image("image/*", "image/png"));
        assert!(!accepts_image("image/webp;q=0", "image/webp"));
        assert!(!accepts_image("text/html", "image/jpeg"));
    }

    #[test]
    fn auto_target_prefers_webp_for_alpha_sources_and_jpeg_otherwise() {
        assert_eq!(
            auto_target(Path::new("0001.png"), "image/webp,image/jpeg"),
            ImageTarget::Webp
        );
        assert_eq!(
            auto_target(Path::new("0001.jpg"), "image/webp,image/jpeg"),
            ImageTarget::Jpeg
        );
        assert_eq!(
            auto_target(Path::new("0001.jpg"), "image/png"),
            ImageTarget::Png
        );
    }

    #[test]
    fn transcode_target_skips_same_format_and_low_quality_variants() {
        let mut config = Config::default_for_dir(Path::new("."));
        config.reader_image_transcode_enabled = true;
        config.reader_image_transcode_format = ReaderImageTranscodeFormat::Auto;
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            axum::http::header::ACCEPT,
            "image/webp,image/jpeg".parse().unwrap(),
        );
        assert_eq!(
            super::choose_target(&config, &headers, Path::new("0001.png")),
            Some(ImageTarget::Webp)
        );
        assert_eq!(
            super::choose_target(&config, &headers, Path::new("0001.jpg")),
            None
        );

        headers.insert(
            axum::http::header::ACCEPT,
            "image/webp;q=0,image/jpeg;q=0".parse().unwrap(),
        );
        assert_eq!(
            super::choose_target(&config, &headers, Path::new("0001.png")),
            None
        );
    }

    #[test]
    fn transcode_encodes_small_png_and_writes_stable_cache_key() {
        let root = std::env::temp_dir().join(format!(
            "jmcomic-reader-transcode-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let source_path = root.join("0001.png");
        let mut source = image::RgbaImage::new(800, 1200);
        for (x, y, pixel) in source.enumerate_pixels_mut() {
            // 随机噪点让 PNG 体积接近真实漫画页，JPEG 才有压缩收益。
            *pixel = image::Rgba([
                ((x * 31 + y * 17) % 251) as u8,
                ((x * 13 + y * 47) % 241) as u8,
                ((x * 71 + y * 11) % 239) as u8,
                255,
            ]);
        }
        source.save(&source_path).unwrap();
        let cache_dir = root.join("cache");
        let cache_path = transcode_cache_path(
            &cache_dir,
            &source_path,
            "v1",
            ImageTarget::Jpeg,
            82,
            "orig",
        );
        let converted = transcode_image(&source_path, &cache_path, ImageTarget::Jpeg, 82, 48)
            .expect("PNG 应能转成 JPEG");
        assert!(converted > 0);
        assert!(cache_path.is_file());
        assert_eq!(
            transcode_cache_path(
                &cache_dir,
                &source_path,
                "v1",
                ImageTarget::Jpeg,
                82,
                "orig"
            ),
            cache_path
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cache_cleanup_removes_expired_oversize_and_stale_temp_files() {
        let dir = std::env::temp_dir().join(format!(
            "jmcomic-reader-cache-cleanup-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["old.jpg", "medium.webp", "recent.png", ".stale.tmp-1"] {
            std::fs::write(dir.join(name), vec![0_u8; 10]).unwrap();
        }
        let old = SystemTime::now() - Duration::from_secs(3 * 24 * 3600);
        let medium = SystemTime::now() - Duration::from_secs(2 * 3600);
        let stale_temp = SystemTime::now() - Duration::from_secs(2 * 3600);
        for (name, time) in [
            ("old.jpg", old),
            ("medium.webp", medium),
            (".stale.tmp-1", stale_temp),
        ] {
            let file = std::fs::OpenOptions::new()
                .write(true)
                .open(dir.join(name))
                .unwrap();
            file.set_modified(time).unwrap();
        }

        let stats = cleanup_reader_image_cache(&dir, Duration::from_secs(24 * 3600), 10).unwrap();
        assert_eq!(stats.expired, 1);
        assert_eq!(stats.temporary, 1);
        assert_eq!(stats.oversize, 1);
        assert!(!dir.join("old.jpg").exists());
        assert!(!dir.join(".stale.tmp-1").exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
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
            .map(|page| page.path.file_name().unwrap().to_string_lossy().to_string())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["0001.webp", "0002.jpg", "0010.png"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
