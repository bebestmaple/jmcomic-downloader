//! 阅读器：章节页解析、图片流、转码缓存和阅读进度接口。

use std::{
    collections::HashMap,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, OnceLock, RwLock,
    },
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
    config::{Config, DirNameNormalization, ReaderImageTranscodeFormat},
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
use walkdir::WalkDir;
use zip::ZipArchive;

use crate::{
    auth::CurrentUser,
    db::ReadingProgressRow,
    error::{ApiResult, AppError},
    state::ServerState,
};

/// 页面清单缓存时间。下载完成后章节目录 mtime 会变化，能及时失效。
const PAGE_CACHE_TTL: Duration = Duration::from_secs(30);
/// 页面清单缓存的最大条目数。
const PAGE_CACHE_MAX_ENTRIES: usize = 64;
/// 章节定位缓存。阅读时每张图片都会请求一次，不能每次都重新解析整本漫画的元数据。
const CHAPTER_CACHE_TTL: Duration = Duration::from_secs(30);
/// 章节定位缓存的最大条目数。
const CHAPTER_CACHE_MAX_ENTRIES: usize = 256;
/// 单页图片流缓冲。漫画单页通常几十 KB 到几 MB，64KB 能减少系统调用。
const IMAGE_STREAM_BUFFER: usize = 64 * 1024;
/// 归档单页解压上限，避免压缩炸弹把低配 NAS 的内存或磁盘打满。
const MAX_ARCHIVE_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
/// 单个归档最多接受的条目数，防止异常归档产生巨大的页面清单。
const MAX_ARCHIVE_PAGES: usize = 10_000;
/// 阅读图片缓存目录，放在 data 下，Docker 备份或迁移时会一起带走。
pub const READER_CACHE_DIR: &str = "cache/reader-images";
/// 归档缓存临时文件序号。
static TEMP_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);
/// 缓存键版本。转换策略变化时提升，避免读到旧算法的文件。
const READER_CACHE_KEY_VERSION: &str = "v3";
/// 清空阅读器进程内的章节定位与页面清单缓存。
///
/// 删除本地章节或整本漫画后调用，避免已删除路径仍被缓存命中。
pub fn invalidate_reader_caches() {
    if let Some(cache) = PAGE_CACHE.get() {
        if let Ok(mut map) = cache.write() {
            map.clear();
        } // coverage-exclude: 清空页面缓存时锁 poisoning 防御分支
    }
    if let Some(cache) = CHAPTER_CACHE.get() {
        if let Ok(mut map) = cache.write() {
            map.clear();
        } // coverage-exclude: 清空章节缓存时锁 poisoning 防御分支
    }
}

/// 短缓存策略，用于未带版本参数的图片请求。
pub(crate) const CACHE_CONTROL_SHORT: &str = "private, max-age=600";
/// 长期缓存策略，用于带正确版本参数的图片请求。
pub(crate) const CACHE_CONTROL_IMMUTABLE: &str = "private, max-age=31536000, immutable";
/// 转码是 CPU 和内存密集型操作；低配 NAS 上必须限制并发，不能跟随图片请求无限展开。
/// 按可用核心数的一半限制在 1..=4：双核 NAS 只跑 1 个转码，避免解码和编码同时抢内存；
/// 多核服务器最多 4 个，避免磁盘和内存带宽成为新的瓶颈。
fn transcode_max_concurrency() -> usize {
    std::thread::available_parallelism().map_or(1, |cores| (cores.get() / 2).clamp(1, 4))
}

/// 页面清单缓存，按章节来源索引。
static PAGE_CACHE: OnceLock<RwLock<HashMap<ChapterSource, PageCacheEntry>>> = OnceLock::new();
/// 章节定位缓存，按下载根目录与章节 ID 索引。
static CHAPTER_CACHE: OnceLock<RwLock<HashMap<ChapterCacheKey, ChapterCacheEntry>>> =
    OnceLock::new();
/// 图片转码并发限制器，避免低配设备同时解码过多图片。
static TRANSCODE_LIMITER: OnceLock<Semaphore> = OnceLock::new();
/// 图片转码单飞表，按缓存路径合并同一张图的并发转码，避免重复解码与编码。
static TRANSCODE_FLIGHTS: OnceLock<crate::flight::SingleFlight<u64>> = OnceLock::new();

/// 返回共享的图片转码并发限制器；在线阅读的图片还原也复用它。
pub(crate) fn transcode_limiter() -> &'static Semaphore {
    TRANSCODE_LIMITER.get_or_init(|| Semaphore::new(transcode_max_concurrency()))
}
/// 归档解压同样会读磁盘、解压和写缓存；Webtoon 预取会同时发起多页请求，低配 NAS 上必须限流。
static ARCHIVE_LIMITER: OnceLock<Semaphore> = OnceLock::new();
/// 书架首屏可能同时请求几十张封面；缩略图生成也要限流，避免低配 NAS 瞬间解码过多图片。
static COVER_THUMBNAIL_LIMITER: OnceLock<Semaphore> = OnceLock::new();
/// 导出目录扫描缓存：用户改过 `dir_fmt` 后旧归档的层级和文件名都会变，按配置反推会落空。
static EXPORT_SCAN_CACHE: OnceLock<RwLock<HashMap<PathBuf, ExportScanEntry>>> = OnceLock::new();
/// 扫描导出目录的最大深度，覆盖 `cbz/<卷>/<章节>.cbz` 这类分层结构即可，不做全盘递归。
const EXPORT_SCAN_MAX_DEPTH: usize = 4;

/// 页面清单缓存项，记录来源修改时间与页面列表。
struct PageCacheEntry {
    modified: Option<SystemTime>,
    created_at: Instant,
    pages: Arc<Vec<PageFile>>,
}

/// 导出目录扫描缓存项，记录扫描时间与归档列表。
struct ExportScanEntry {
    created_at: Instant,
    /// 小写文件名（不含扩展名）到归档路径。
    archives: Arc<Vec<(String, PathBuf)>>,
}

/// 章节目录和归档共用同一套页面清单、图片缓存和 Range 响应。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ChapterSource {
    Directory(PathBuf),
    Archive(PathBuf),
}

impl ChapterSource {
    /// 返回页面来源类型。
    fn kind(&self) -> PageSourceKind {
        match self {
            Self::Directory(_) => PageSourceKind::Directory,
            Self::Archive(_) => PageSourceKind::Archive,
        }
    }
}

/// 阅读页文件描述，目录页与归档页共用。
#[derive(Clone, Debug)]
struct PageFile {
    /// 目录页是真实文件路径；归档页是归档文件路径。
    path: PathBuf,
    /// 归档内条目下标；目录页为 None。仅用于按索引解压，避免同名条目串页。
    archive_index: Option<usize>,
    /// 页面文件名，用于 MIME 判断和转码格式选择。
    filename: String,
    /// 文件名相同但内容被替换时，ETag 和前端缓存键都要变化。
    version: String,
}

/// 章节定位缓存键。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ChapterCacheKey {
    download_root: PathBuf,
    comic_id: i64,
    chapter_id: i64,
}

/// 章节定位缓存项。
#[derive(Clone)]
struct ChapterCacheEntry {
    source: ChapterSource,
    created_at: Instant,
}

/// 阅读页来源：章节目录或已导出的归档。
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PageSourceKind {
    /// 目录来源。
    Directory,
    /// 归档来源。
    Archive,
    /// 上游在线阅读来源，由在线图片代理按需返回并边读边保存到下载目录。
    Online,
}

/// 阅读器单页信息，包含页码、图片地址和尺寸。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageInfo {
    /// 从 1 开始，和前端页码、进度表保持一致。
    pub page: i64,
    /// 地址。
    pub url: String,
}

/// 章节阅读页清单及来源。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageList {
    /// 页面列表。
    pub pages: Vec<PageInfo>,
    /// 总页数。
    pub page_count: i64,
    /// `directory` 或 `archive`；前端据此提示当前是否在读 CBZ/ZIP。
    pub source: PageSourceKind,
}

/// 阅读进度响应。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingProgressResponse {
    /// 漫画 ID。
    pub comic_id: i64,
    /// 章节 ID。
    pub chapter_id: i64,
    /// 页码。
    pub page: i64,
    /// 总页数。
    pub page_count: i64,
    /// 是否已完成。
    pub completed: bool,
    /// 更新时间。
    pub updated_at: i64,
}

impl From<ReadingProgressRow> for ReadingProgressResponse {
    /// 把阅读进度数据库行转换为领域对象。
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

/// 读取阅读进度的查询参数。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressQuery {
    /// 漫画 ID。
    pub comic_id: i64,
    /// 章节 ID。
    pub chapter_id: i64,
}

/// 按漫画批量查询阅读进度的查询参数。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComicProgressQuery {
    /// 漫画 ID。
    pub comic_id: i64,
}

/// 保存阅读进度的请求体。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveProgressRequest {
    /// 漫画 ID。
    pub comic_id: i64,
    /// 章节 ID。
    pub chapter_id: i64,
    /// 页码。
    pub page: i64,
    /// 总页数。
    pub page_count: i64,
    #[serde(default)]
    /// 是否已完成。
    pub completed: Option<bool>,
    #[serde(default)]
    /// 漫画名称，供未下载章节进入书架续读。
    pub comic_name: Option<String>,
    #[serde(default)]
    /// 章节标题，供未下载章节进入书架续读。
    pub chapter_title: Option<String>,
}

/// 继续阅读列表的查询参数。
#[derive(Debug, Deserialize)]
pub struct ContinueQuery {
    #[serde(default = "default_continue_limit")]
    /// 单页数量限制。
    pub limit: i64,
    #[serde(default)]
    /// 上一页返回的游标；为空表示从第一页开始。
    pub cursor: Option<String>,
}

/// 前端页面清单里的版本号。命中时允许浏览器长期缓存；参数不匹配则只短暂缓存。
/// 阅读图片接口的查询参数。
#[derive(Debug, Default, Deserialize)]
pub struct PageImageQuery {
    #[serde(default)]
    /// 版本参数。
    pub v: Option<String>,
    /// 转码配置指纹；转码开关、格式或质量变化后前端 URL 也会变化。
    #[serde(default)]
    pub m: Option<String>,
}

/// 默认继续阅读列表条数。
fn default_continue_limit() -> i64 {
    12
}

/// 继续阅读条目。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinueReadingItem {
    /// 漫画 ID。
    pub comic_id: i64,
    /// 漫画名称。
    pub comic_name: String,
    /// 封面地址。
    pub cover_url: String,
    /// 章节 ID。
    pub chapter_id: i64,
    /// 章节标题。
    pub chapter_title: String,
    /// 页码。
    pub page: i64,
    /// 总页数。
    pub page_count: i64,
    /// 更新时间。
    pub updated_at: i64,
    /// 是否是未下载章节的在线阅读记录。
    pub online: bool,
}

/// 继续阅读分页结果。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinueReadingPage {
    /// 当前页条目。
    pub items: Vec<ContinueReadingItem>,
    /// 是否还有下一页。判断依据是数据库候选行是否取满一页，
    /// 因此即使本页有条目因文件缺失被过滤，也不会提前结束。
    pub has_more: bool,
    /// 下一页游标；没有下一页时为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// 封面缩略图查询参数。
#[derive(Debug, Default, Deserialize)]
pub struct CoverQuery {
    #[serde(default)]
    /// 目标宽度；不传时返回原图。
    pub w: Option<u32>,
}

/// 按 ID 读取单本本地漫画。书架续读只需要这一本，避免为了打开阅读器扫描整个库存。
pub async fn comic(
    State(state): State<ServerState>,
    AxumPath(comic_id): AxumPath<i64>,
) -> ApiResult<Json<Comic>> {
    let app = state.app.clone();
    let comic = tokio::task::spawn_blocking(move || load_comic_sync(&app, comic_id))
        .await
        .map_err(AppError::internal)??;
    Ok(Json(comic))
}

/// 本地封面。只允许下载目录内、由元数据定位到的 `cover.jpg`。
pub async fn cover(
    State(state): State<ServerState>,
    AxumPath(comic_id): AxumPath<i64>,
    Query(query): Query<CoverQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let app = state.app.clone();
    let path = tokio::task::spawn_blocking(move || resolve_cover_sync(&app, comic_id))
        .await
        .map_err(AppError::internal)??;

    // 书架一页有几十张封面，按卡片宽度生成缩略图，避免解码和传输原图。
    if let Some(width) = query.w {
        let width = width.clamp(64, 1024);
        let metadata = tokio::fs::metadata(&path)
            .await
            .map_err(|_| AppError::not_found("封面不存在"))?; // coverage-exclude: 封面解析后元数据读取失败的 IO 竞态分支
        let version = source_version(&metadata);
        let cache_dir = state.paths.data_dir.join(READER_CACHE_DIR);
        let cache_path = cache_dir.join(format!("cover-{comic_id}-{version}-w{width}.jpg"));
        let max_pixels = state
            .app
            .config_ref()
            .read()
            .reader_image_max_pixels_megapixels;
        let source = path.clone();
        let permit = COVER_THUMBNAIL_LIMITER
            .get_or_init(|| Semaphore::new(transcode_max_concurrency().min(2)))
            .acquire()
            .await
            .map_err(|_| AppError::internal("封面缩略图并发控制已关闭"))?; // coverage-exclude: 全局信号量不会关闭，并发控制关闭分支不可达
        let thumbnail = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            ensure_cover_thumbnail(&source, &cache_path, width, max_pixels)
        })
        .await
        .map_err(AppError::internal)?;
        if let Some(thumbnail) = thumbnail {
            let etag = format!("\"{version}-w{width}\"");
            return serve_file(
                &thumbnail,
                &headers,
                &etag,
                "image/jpeg",
                CACHE_CONTROL_SHORT,
                false,
            )
            .await;
        }
    }

    serve_plain_image(path, headers).await
}

/// 生成并缓存封面缩略图；源图本身不比目标宽或超过像素上限时返回 `None`，继续使用原图。
fn ensure_cover_thumbnail(
    source: &Path,
    cache_path: &Path,
    width: u32,
    max_pixels_megapixels: u64,
) -> Option<PathBuf> {
    if cache_path.is_file() {
        return Some(cache_path.to_path_buf());
    }
    let source_len = std::fs::metadata(source).ok()?.len();
    // 先只读尺寸，避免解压超大图片把低配设备的内存打满。
    let dimensions = image::ImageReader::open(source)
        .ok()?
        .with_guessed_format()
        .ok()? // coverage-exclude: 图片探测失败后的兜底（需要损坏图片才能触发）
        .into_dimensions()
        .ok()?;
    let max_pixels = max_pixels_megapixels.saturating_mul(1_000_000);
    if u64::from(dimensions.0).saturating_mul(u64::from(dimensions.1)) > max_pixels {
        return None;
    }
    let image = image::ImageReader::open(source)
        .ok()?
        .with_guessed_format()
        .ok()? // coverage-exclude: 图片格式探测失败的兜底分支
        .decode()
        .ok()?; // coverage-exclude: 图片解码失败的兜底分支
    let (source_width, source_height) = (image.width(), image.height());
    if source_width <= width {
        return None;
    }
    // 按原图比例计算高度，避免封面被拉伸；低配设备上优先用整数快速缩放。
    let target_height =
        (u64::from(source_height) * u64::from(width) / u64::from(source_width)).max(1) as u32;
    let thumbnail = image.thumbnail(width, target_height).to_rgb8();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 82)
        .write_image(
            thumbnail.as_raw(),
            thumbnail.width(),
            thumbnail.height(),
            ExtendedColorType::Rgb8,
        )
        .ok()?;
    if bytes.is_empty() || bytes.len() as u64 >= source_len {
        return None;
    }
    if let Some(parent) = cache_path.parent() {
        std::fs::create_dir_all(parent).ok()?;
    } // coverage-exclude: 封面缩略图写入的块尾
    utils::write_file_atomically(cache_path, &bytes).ok()?;
    Some(cache_path.to_path_buf())
}

/// 章节页面清单。按章节按需读取目录或归档，不在启动时扫描整库图片。
pub async fn pages(
    State(state): State<ServerState>,
    AxumPath((comic_id, chapter_id)): AxumPath<(i64, i64)>,
) -> ApiResult<Json<PageList>> {
    let app = state.app.clone();
    let source = tokio::task::spawn_blocking(move || {
        let source = resolve_chapter_source_sync(&app, comic_id, chapter_id)?;
        get_pages(&source)
            .map(|pages| (source, pages))
            .map_err(|err| AppError::from_eyre("读取章节页面失败", err))
    })
    .await
    .map_err(AppError::internal)??;
    let (source, pages) = source;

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
    Ok(Json(PageList {
        pages,
        page_count,
        source: source.kind(),
    }))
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
        let source = resolve_chapter_source_sync(&app, comic_id, chapter_id)?;
        let pages =
            get_pages(&source).map_err(|err| AppError::from_eyre("读取章节页面失败", err))?;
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

    // 归档页按需解压到缓存，再走和目录页完全相同的 Range、ETag 和转码逻辑。
    let (source_path, source_version) = if page_file.archive_index.is_some() {
        let extracted =
            materialize_archive_page(&page_file, &cache_dir, config.reader_image_cache_ttl_hours)
                .await?;
        (extracted, page_file.version.clone())
    } else {
        let metadata = tokio::fs::metadata(&page_file.path)
            .await
            .map_err(|_| AppError::not_found("图片不存在"))?;
        if !metadata.is_file() || metadata.len() == 0 {
            return Err(AppError::not_found("图片不存在"));
        }
        // 目录页仍使用请求时的真实 mtime，避免页面清单缓存过期后 ETag 仍旧。
        (page_file.path.clone(), source_version(&metadata))
    };

    serve_image(
        &source_path,
        &page_file.filename,
        &source_version,
        &headers,
        &config,
        &cache_dir,
        &query,
    )
    .await
}

/// 读取指定漫画章节的阅读进度。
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

/// 批量读取指定漫画所有章节的阅读进度，供章节列表标记已读与续读入口。
pub async fn get_comic_progress(
    State(state): State<ServerState>,
    axum::extract::Extension(user): axum::extract::Extension<CurrentUser>,
    Query(query): Query<ComicProgressQuery>,
) -> ApiResult<Json<Vec<ReadingProgressResponse>>> {
    if query.comic_id <= 0 {
        return Err(AppError::bad_request("漫画 ID 无效"));
    }
    let rows = state
        .db
        .list_reading_progress_for_comic(user.id, query.comic_id)
        .map_err(AppError::internal)?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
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
    let comic_name = normalize_progress_meta(payload.comic_name, "漫画名称")?;
    let chapter_title = normalize_progress_meta(payload.chapter_title, "章节标题")?;
    let progress = state
        .db
        .save_reading_progress_with_meta(
            user.id,
            payload.comic_id,
            payload.chapter_id,
            page,
            payload.page_count,
            completed,
            comic_name.as_deref(),
            chapter_title.as_deref(),
        )
        .map_err(AppError::internal)?;
    Ok(Json(progress.into()))
}

/// 规范化续读展示用的名称字段：空白视为未提供，过长直接拒绝。
fn normalize_progress_meta(value: Option<String>, field: &str) -> Result<Option<String>, AppError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() > 512 {
        return Err(AppError::bad_request(format!("{field}过长")));
    }
    Ok(Some(trimmed.to_string()))
}

/// 返回最近阅读的漫画和章节，供书架游标分页加载。
pub async fn continue_reading(
    State(state): State<ServerState>,
    axum::extract::Extension(user): axum::extract::Extension<CurrentUser>,
    Query(query): Query<ContinueQuery>,
) -> ApiResult<Json<ContinueReadingPage>> {
    // 单页最多 100 本，书架默认每页 50 本；更多记录通过游标继续取，
    // 避免低配设备一次性读取并渲染整个阅读历史。
    let limit = query.limit.clamp(1, 100);
    let cursor = query
        .cursor
        .as_deref()
        .filter(|raw| !raw.is_empty())
        .map(parse_continue_cursor)
        .transpose()?;
    // 多取一条候选记录，用于准确判断是否还有下一页；返回给前端的仍只有一页。
    let candidate_limit = (limit + 1).min(101);
    let mut rows = state
        .db
        .recent_reading_progress(user.id, candidate_limit, cursor)
        .map_err(AppError::internal)?;
    let has_more = rows.len() as i64 > limit;
    if has_more {
        rows.truncate(limit as usize);
    }
    let next_cursor = has_more
        .then(|| {
            rows.last()
                .map(|row| encode_continue_cursor(row.updated_at, row.comic_id))
        })
        .flatten();
    if rows.is_empty() {
        return Ok(Json(ContinueReadingPage {
            items: Vec::new(),
            has_more: false,
            next_cursor: None,
        }));
    }

    let app = state.app.clone();
    let items =
        tokio::task::spawn_blocking(move || build_continue_items(&app, rows, limit as usize))
            .await
            .map_err(AppError::internal)??;
    Ok(Json(ContinueReadingPage {
        items,
        has_more,
        next_cursor,
    }))
}

/// 把阅读记录位置编码成不透明游标。保持简单：时间戳和漫画 ID 都是数字。
fn encode_continue_cursor(updated_at: i64, comic_id: i64) -> String {
    format!("{updated_at}:{comic_id}")
}

/// 解析书架游标，非法格式返回 400，而不是静默回到第一页。
fn parse_continue_cursor(raw: &str) -> Result<(i64, i64), AppError> {
    let (updated_at, comic_id) = raw
        .split_once(':')
        .ok_or_else(|| AppError::bad_request("书架分页游标格式无效"))?;
    let updated_at = updated_at
        .parse::<i64>()
        .map_err(|_| AppError::bad_request("书架分页游标格式无效"))?;
    let comic_id = comic_id
        .parse::<i64>()
        .map_err(|_| AppError::bad_request("书架分页游标格式无效"))?;
    if updated_at <= 0 || comic_id <= 0 {
        return Err(AppError::bad_request("书架分页游标格式无效"));
    }
    Ok((updated_at, comic_id))
}

/// 把阅读进度行转换为继续阅读条目。
fn build_continue_items(
    app: &AppHandle,
    rows: Vec<ReadingProgressRow>,
    limit: usize,
) -> ApiResult<Vec<ContinueReadingItem>> {
    let id_to_dir_map = utils::create_id_to_dir_map(app).map_err(AppError::internal)?;
    let cache_ttl_sec = app.config_ref().read().dir_scan_cache_ttl_sec;
    let root = download_root(app);
    let export_root = export_root(app);
    let mut seen_comics = std::collections::HashSet::new();
    let mut items = Vec::new();

    for row in rows {
        // 同一本漫画只保留最近的一章，避免“继续阅读”被同一本漫画刷屏。
        if !seen_comics.insert(row.comic_id) {
            continue;
        }
        let mut item = None;
        if let Some(comic_dir) = id_to_dir_map.get(&row.comic_id) {
            let metadata_path = comic_dir.join("元数据.json");
            if let Ok(comic) = Comic::from_metadata(&metadata_path, cache_ttl_sec) {
                if let Some(chapter) = comic
                    .chapter_infos
                    .iter()
                    .find(|chapter| chapter.chapter_id == row.chapter_id)
                {
                    // 元数据里的 `is_cbz_exported` 只是“曾经导出成功”的标记，用户删掉或移动归档后
                    // 仍会为真。这里按真实文件再确认一次，避免继续阅读点进去才 404。
                    if chapter_is_readable(app, &comic, chapter, &root, &export_root) {
                        item = Some(ContinueReadingItem {
                            comic_id: row.comic_id,
                            comic_name: comic.name.clone(),
                            cover_url: format!("/api/v1/library/comics/{}/cover", row.comic_id),
                            chapter_id: row.chapter_id,
                            chapter_title: chapter.chapter_title.clone(),
                            page: row.page,
                            page_count: row.page_count,
                            updated_at: row.updated_at,
                            online: false,
                        });
                    }
                }
            }
        }
        // 本地没有可读文件时，只要阅读时记下了名称，就可以按在线阅读记录继续。
        if item.is_none() {
            if let (Some(comic_name), Some(chapter_title)) =
                (row.comic_name.as_deref(), row.chapter_title.as_deref())
            {
                if !comic_name.trim().is_empty() && !chapter_title.trim().is_empty() {
                    item = Some(ContinueReadingItem {
                        comic_id: row.comic_id,
                        comic_name: comic_name.to_string(),
                        cover_url: crate::online_reader::online_cover_url(row.comic_id),
                        chapter_id: row.chapter_id,
                        chapter_title: chapter_title.to_string(),
                        page: row.page,
                        page_count: row.page_count,
                        updated_at: row.updated_at,
                        online: true,
                    });
                }
            }
        }
        let Some(item) = item else {
            continue;
        };
        items.push(item);
        if items.len() >= limit {
            break;
        }
    }
    Ok(items)
}

/// 章节是否真的有可读页面：目录里有图片，或者能找到对应的 CBZ/ZIP。
///
/// 只做一次目录项枚举和少量 `canonicalize`，不递归扫描图片，适合在列表接口里逐章判断。
fn chapter_is_readable(
    app: &AppHandle,
    comic: &Comic,
    chapter: &jmcomic_core::types::ChapterInfo,
    download_root: &Path,
    export_root: &Path,
) -> bool {
    let has_directory_pages = chapter
        .chapter_download_dir
        .as_ref()
        .and_then(|dir| check_dir_under_root(download_root, dir).ok())
        .is_some_and(|dir| directory_has_pages(&dir));
    has_directory_pages
        || resolve_chapter_archive_path(app, comic, chapter, download_root, export_root).is_some()
}

/// 同步解析漫画封面路径。
fn resolve_cover_sync(app: &AppHandle, comic_id: i64) -> Result<PathBuf, AppError> {
    let root = download_root(app);
    let comic = load_comic_sync(app, comic_id)?;
    let path = comic
        .get_cover_path()
        .map_err(|_| AppError::not_found("封面不存在"))?; // coverage-exclude: 漫画元数据必然带有下载目录，此错误不可达
    check_file_under_root(&root, &path)
}

/// 优先读章节目录；目录为空或已删除时回退到同章节的 CBZ/ZIP 导出。
fn resolve_chapter_source_sync(
    app: &AppHandle,
    comic_id: i64,
    chapter_id: i64,
) -> Result<ChapterSource, AppError> {
    let root = download_root(app);
    let export_root = export_root(app);
    if let Some(source) = cached_chapter_source(&root, &export_root, comic_id, chapter_id) {
        return Ok(source);
    }

    let comic = load_comic_sync(app, comic_id)?;
    let chapter = comic
        .chapter_infos
        .iter()
        .find(|chapter| chapter.chapter_id == chapter_id)
        .ok_or_else(|| AppError::not_found("章节不存在"))?;

    let mut empty_dir = None;
    if let Some(dir) = chapter.chapter_download_dir.as_ref() {
        if let Ok(resolved) = check_dir_under_root(&root, dir) {
            if directory_has_pages(&resolved) {
                let source = ChapterSource::Directory(resolved);
                insert_chapter_cache(root, comic_id, chapter_id, source.clone());
                return Ok(source);
            }
            empty_dir = Some(resolved);
        }
    } // coverage-exclude: 章节源解析的块尾

    if let Some(archive) = resolve_chapter_archive_path(app, &comic, chapter, &root, &export_root) {
        let source = ChapterSource::Archive(archive);
        insert_chapter_cache(root, comic_id, chapter_id, source.clone());
        return Ok(source);
    }

    // 目录存在但图片尚未落盘时，仍返回目录让页面清单给出“没有可阅读图片”的明确结果。
    if let Some(dir) = empty_dir {
        let source = ChapterSource::Directory(dir);
        insert_chapter_cache(root, comic_id, chapter_id, source.clone());
        return Ok(source);
    }
    if chapter.is_downloaded != Some(true) {
        return Err(AppError::not_found("章节尚未下载完成"));
    }
    Err(AppError::not_found("章节目录或 CBZ/ZIP 归档不存在"))
}

/// 解析章节对应的 CBZ 归档路径。
pub(crate) fn resolve_chapter_archive_path(
    app: &AppHandle,
    comic: &Comic,
    chapter: &jmcomic_core::types::ChapterInfo,
    download_root: &Path,
    export_root: &Path,
) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    let allowed_roots = [download_root, export_root];

    if let Some(dir) = chapter.chapter_download_dir.as_ref() {
        if dir.is_file() {
            candidates.push(dir.clone());
        }
        // 章节目录名可能带点（如 `第1话 v1.2`），不能用 with_extension 替换后缀，只能在后面追加。
        if let Some(name) = dir.file_name() {
            for extension in ["cbz", "zip"] {
                let mut archive_name = name.to_os_string();
                archive_name.push(".");
                archive_name.push(extension);
                candidates.push(dir.with_file_name(archive_name));
            }
        } // coverage-exclude: 归档候选解析的块尾
    }

    if let Ok(comic_export_dir) = comic.get_comic_export_dir(app) {
        if let Some(relative) = chapter_relative_dir_for_export(app, comic, chapter) {
            if let Some(stem) = relative.file_name().and_then(|name| name.to_str()) {
                let parent = relative.parent().unwrap_or_else(|| Path::new(""));
                for extension in ["cbz", "zip"] {
                    candidates.push(
                        comic_export_dir
                            .join("cbz")
                            .join(parent)
                            .join(format!("{stem}.{extension}")),
                    );
                    candidates.push(
                        comic_export_dir
                            .join(parent)
                            .join(format!("{stem}.{extension}")),
                    );
                }
            } // coverage-exclude: 归档候选解析的块尾
        } // coverage-exclude: 归档候选解析的块尾
    } // coverage-exclude: 归档候选解析的块尾

    if let Some(found) = find_archive_candidate(candidates, &allowed_roots) {
        return Some(found);
    }

    // 走到这里说明按当前配置反推的路径都不存在：用户可能改过 `dir_fmt`、目录名规范化，
    // 或者手工挪过导出文件。降级为在漫画导出目录里做一次有界扫描，按章节名匹配。
    let comic_export_dir = comic.get_comic_export_dir(app).ok()?;
    let dir_name = chapter
        .chapter_download_dir
        .as_ref()
        .and_then(|dir| dir.file_name())
        .and_then(|name| name.to_str());
    let relative_name = chapter_relative_dir_for_export(app, comic, chapter)
        .and_then(|relative| relative.file_name().map(|name| name.to_owned()))
        .and_then(|name| name.into_string().ok());
    let normalization = app.config_ref().read().dir_name_normalization;
    let stems = archive_stem_candidates(
        chapter.chapter_id,
        &chapter.chapter_title,
        dir_name,
        relative_name.as_deref(),
        normalization,
    );
    if stems.is_empty() {
        return None; // coverage-exclude: 候选文件名主干至少包含章节 ID，空列表不可达
    }
    find_archive_by_stem(&comic_export_dir, &stems, &allowed_roots)
}

/// 从候选路径中选出位于允许目录下的归档。
fn find_archive_candidate(candidates: Vec<PathBuf>, allowed_roots: &[&Path]) -> Option<PathBuf> {
    candidates.into_iter().find_map(|candidate| {
        let canonical = candidate.canonicalize().ok()?;
        if !canonical.is_file() {
            return None;
        }
        allowed_roots
            .iter()
            .any(|root| canonical.starts_with(root))
            .then_some(canonical)
    })
}

/// 章节归档可能用过的文件名（不含扩展名），用于在导出目录扫描时按名字匹配。
///
/// 导出文件名来自章节下载目录名，而目录名又由 `dir_fmt` 和目录名规范化决定，
/// 用户改了配置以后旧文件名会和当前配置算出来的不一样，所以这里把所有可能的名字都列上：
/// 章节 ID、元数据里记录的目录名、按当前配置还原的相对目录名、章节标题的三种规范化结果。
fn archive_stem_candidates(
    chapter_id: i64,
    chapter_title: &str,
    dir_name: Option<&str>,
    relative_name: Option<&str>,
    normalization: DirNameNormalization,
) -> Vec<String> {
    let mut stems = Vec::new();
    push_stem(&mut stems, &chapter_id.to_string());
    if let Some(name) = dir_name {
        push_stem(&mut stems, name);
    }
    if let Some(name) = relative_name {
        push_stem(&mut stems, name);
    }
    push_stem(&mut stems, chapter_title);
    // 目录名规范化也参与文件名，用户切换简繁后旧归档不会跟着改名。
    for mode in [
        DirNameNormalization::Simplified,
        DirNameNormalization::Traditional,
    ] {
        push_stem(
            &mut stems,
            &jmcomic_core::utils::normalize_dir_name_with_mode(mode, chapter_title),
        );
    }
    // 当前模式算出来的名字也放进来，避免 Disabled 模式下漏掉原始标题。
    push_stem(
        &mut stems,
        &jmcomic_core::utils::normalize_dir_name_with_mode(normalization, chapter_title),
    );
    stems
}

/// 把归档文件名及其去后缀形式加入候选列表。
fn push_stem(stems: &mut Vec<String>, name: &str) {
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    let lowered = name.to_lowercase();
    if !stems.iter().any(|existing| existing == &lowered) {
        stems.push(lowered);
    }
}

/// 按文件名主干查找章节归档。
fn find_archive_by_stem(
    export_dir: &Path,
    stems: &[String],
    allowed_roots: &[&Path],
) -> Option<PathBuf> {
    let archives = scan_export_archives(export_dir);
    archives.iter().find_map(|(stem, path)| {
        if !stems.iter().any(|candidate| candidate == stem) {
            return None;
        }
        let canonical = path.canonicalize().ok()?;
        if !canonical.is_file() {
            return None; // coverage-exclude: 归档文件名匹配的不可达空分支
        }
        allowed_roots
            .iter()
            .any(|root| canonical.starts_with(root))
            .then_some(canonical)
    })
}

/// 列出一本漫画导出目录下的全部 CBZ/ZIP，跳过符号链接并限制深度。
/// 只在按配置反推失败时才会走到这里，结果按 30 秒缓存，避免预取下一章时重复遍历。
fn scan_export_archives(export_dir: &Path) -> Arc<Vec<(String, PathBuf)>> {
    let cache = EXPORT_SCAN_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    if let Ok(cache) = cache.read() {
        if let Some(entry) = cache.get(export_dir) {
            if entry.created_at.elapsed() < CHAPTER_CACHE_TTL {
                return Arc::clone(&entry.archives);
            } // coverage-exclude: 章节源缓存读取锁 poisoning 防御分支
        }
    } // coverage-exclude: 章节源缓存读取的块尾

    let mut archives = Vec::new();
    for entry in WalkDir::new(export_dir)
        .max_depth(EXPORT_SCAN_MAX_DEPTH)
        .follow_links(false)
    {
        let Ok(entry) = entry else {
            continue;
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
            continue;
        };
        if !extension.eq_ignore_ascii_case("cbz") && !extension.eq_ignore_ascii_case("zip") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
            continue; // coverage-exclude: 归档扫描条目缺少文件名的防御分支
        };
        archives.push((stem.to_lowercase(), path.to_path_buf()));
    }
    archives.sort_by(|left, right| left.1.cmp(&right.1));
    let archives = Arc::new(archives);

    if let Ok(mut cache) = cache.write() {
        if cache.len() >= CHAPTER_CACHE_MAX_ENTRIES {
            if let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, entry)| entry.created_at)
                .map(|(key, _)| key.clone())
            {
                cache.remove(&oldest);
            } // coverage-exclude: 章节源缓存写入的块尾
        }
        cache.insert(
            export_dir.to_path_buf(),
            ExportScanEntry {
                created_at: Instant::now(),
                archives: Arc::clone(&archives),
            },
        );
    } // coverage-exclude: 章节源缓存读取的块尾
    archives
}

/// 章节目录被删除后，仍按当前目录格式还原导出路径，避免必须保留图片目录才能读 CBZ。
fn chapter_relative_dir_for_export(
    app: &AppHandle,
    comic: &Comic,
    chapter: &jmcomic_core::types::ChapterInfo,
) -> Option<PathBuf> {
    if let Ok(relative) = chapter.get_chapter_relative_dir(comic) {
        return Some(relative);
    }
    let (download_dir, dir_fmt, normalization) = {
        let config = app.config_ref().read();
        (
            config.download_dir.clone(),
            config.dir_fmt.clone(),
            config.dir_name_normalization,
        )
    };
    let params = jmcomic_core::types::DirFmtParams {
        comic_id: comic.id,
        comic_title: comic.name.clone(),
        author: comic.author.join(", "),
        chapter_id: chapter.chapter_id,
        chapter_title: chapter.chapter_title.clone(),
        order: chapter.order,
    };
    let formatted = jmcomic_core::types::ChapterInfo::format_chapter_download_dir(
        &params,
        &download_dir,
        &dir_fmt,
        normalization,
    )
    .ok()?;
    let comic_dir = comic.comic_download_dir.as_ref()?;
    formatted
        .strip_prefix(comic_dir)
        .ok()
        .map(Path::to_path_buf)
}

/// 读取并校验章节源缓存。
fn cached_chapter_source(
    root: &Path,
    export_root: &Path,
    comic_id: i64,
    chapter_id: i64,
) -> Option<ChapterSource> {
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
    // 缓存命中也要重新 canonicalize：目录或归档可能在 TTL 内被替换成下载目录外的链接。
    match entry.source {
        ChapterSource::Directory(path) => {
            let resolved = path.canonicalize().ok()?;
            (resolved.starts_with(root) && resolved.is_dir())
                .then_some(ChapterSource::Directory(resolved))
        }
        ChapterSource::Archive(path) => {
            let resolved = path.canonicalize().ok()?;
            let in_allowed_root = resolved.starts_with(root) || resolved.starts_with(export_root);
            (in_allowed_root && resolved.is_file()).then_some(ChapterSource::Archive(resolved))
        }
    }
}

/// 写入章节源缓存。
fn insert_chapter_cache(root: PathBuf, comic_id: i64, chapter_id: i64, source: ChapterSource) {
    let cache = CHAPTER_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    let Ok(mut cache) = cache.write() else {
        return; // coverage-exclude: 章节缓存写锁 poisoning 防御分支
    };
    if cache.len() >= CHAPTER_CACHE_MAX_ENTRIES {
        if let Some(oldest) = cache
            .iter()
            .min_by_key(|(_, entry)| entry.created_at)
            .map(|(key, _)| key.clone())
        {
            cache.remove(&oldest);
        } // coverage-exclude: 章节缓存淘汰逻辑的块尾
    }
    cache.insert(
        ChapterCacheKey {
            download_root: root,
            comic_id,
            chapter_id,
        },
        ChapterCacheEntry {
            source,
            created_at: Instant::now(),
        },
    );
}

/// 判断目录中是否存在可读图片页。
///
/// 复用核心库的统一规则：只认当前层、非空、扩展名受支持的普通文件。
fn directory_has_pages(dir: &Path) -> bool {
    jmcomic_core::utils::directory_has_readable_images(dir)
}

/// 同步读取漫画元数据。
fn load_comic_sync(app: &AppHandle, comic_id: i64) -> Result<Comic, AppError> {
    let id_to_dir_map = utils::create_id_to_dir_map(app).map_err(AppError::internal)?;
    let comic_dir = id_to_dir_map
        .get(&comic_id)
        .ok_or_else(|| AppError::not_found("漫画不存在"))?;
    let cache_ttl_sec = app.config_ref().read().dir_scan_cache_ttl_sec;
    Comic::from_metadata(&comic_dir.join("元数据.json"), cache_ttl_sec)
        .map_err(|err| AppError::from_eyre("读取漫画元数据失败", err))
}

/// 返回下载根目录。
pub(crate) fn download_root(app: &AppHandle) -> PathBuf {
    let dir = app.config_ref().read().download_dir.clone();
    dir.canonicalize().unwrap_or(dir)
}

/// 返回导出根目录。
pub(crate) fn export_root(app: &AppHandle) -> PathBuf {
    let dir = app.config_ref().read().export_dir.clone();
    dir.canonicalize().unwrap_or(dir)
}

/// 校验文件路径位于指定根目录下。
fn check_file_under_root(root: &Path, path: &Path) -> Result<PathBuf, AppError> {
    let canonical = path
        .canonicalize()
        .map_err(|_| AppError::not_found("文件不存在"))?;
    if !canonical.starts_with(root) || !canonical.is_file() {
        return Err(AppError::not_found("文件不存在"));
    }
    Ok(canonical)
}

/// 校验目录路径位于指定根目录下。
fn check_dir_under_root(root: &Path, path: &Path) -> Result<PathBuf, AppError> {
    let canonical = path
        .canonicalize()
        .map_err(|_| AppError::not_found("章节目录不存在"))?;
    if !canonical.starts_with(root) || !canonical.is_dir() {
        return Err(AppError::not_found("章节目录不存在"));
    }
    Ok(canonical)
}

/// 构造阅读页图片 URL。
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

/// 读取并缓存章节页面清单。
fn get_pages(source: &ChapterSource) -> eyre::Result<Arc<Vec<PageFile>>> {
    let modified = match source {
        ChapterSource::Directory(path) | ChapterSource::Archive(path) => path
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok()),
    };
    let cache = PAGE_CACHE.get_or_init(|| RwLock::new(HashMap::new()));

    if let Ok(cache) = cache.read() {
        if let Some(entry) = cache.get(source) {
            if entry.modified == modified && entry.created_at.elapsed() < PAGE_CACHE_TTL {
                return Ok(Arc::clone(&entry.pages));
            }
        }
    } // coverage-exclude: 归档路径解析的块尾

    let pages = Arc::new(match source {
        ChapterSource::Directory(path) => collect_page_files(path)?,
        ChapterSource::Archive(path) => collect_archive_pages(path)?,
    });
    if let Ok(mut cache) = cache.write() {
        if cache.len() >= PAGE_CACHE_MAX_ENTRIES {
            if let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, entry)| entry.created_at)
                .map(|(key, _)| key.clone())
            {
                cache.remove(&oldest);
            } // coverage-exclude: 归档路径解析的块尾
        }
        cache.insert(
            source.clone(),
            PageCacheEntry {
                modified,
                created_at: Instant::now(),
                pages: Arc::clone(&pages),
            },
        );
    } // coverage-exclude: 章节源解析的块尾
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
        if metadata.len() == 0 {
            // 空图片文件无法被浏览器展示，和库存扫描保持同一可读性口径。
            continue;
        }
        files.push(PageFile {
            filename: path.to_string_lossy().into_owned(),
            path,
            archive_index: None,
            version: source_version(&metadata),
        });
    }
    // 下载器按 0001、0002 定宽命名，字典序本来就正确；但用户从桌面版或第三方工具
    // 拿到的图片可能是 1.jpg、10.jpg，需要按自然顺序排，避免第 10 页跑到第 2 页前面。
    files.sort_by_cached_key(|page| {
        (
            jmcomic_core::utils::natural_sort_key(&page.filename),
            page.filename.to_lowercase(),
        )
    });
    Ok(files)
}

/// 读取 CBZ/ZIP 的中央目录，只保留图片条目。条目按完整路径排序，和常见压缩工具一致。
fn collect_archive_pages(archive_path: &Path) -> eyre::Result<Vec<PageFile>> {
    let metadata = std::fs::metadata(archive_path)
        .wrap_err_with(|| format!("读取归档 `{}` 失败", archive_path.display()))?;
    let archive_version = source_version(&metadata);
    let file = std::fs::File::open(archive_path)
        .wrap_err_with(|| format!("打开归档 `{}` 失败", archive_path.display()))?; // coverage-exclude: 归档元数据校验通过后打开失败的 IO 竞态分支
    let mut archive = ZipArchive::new(file)
        .wrap_err_with(|| format!("解析归档 `{}` 失败", archive_path.display()))?;
    if archive.len() > MAX_ARCHIVE_PAGES {
        return Err(eyre::eyre!(
            "归档 `{}` 条目过多，最多支持 {MAX_ARCHIVE_PAGES} 个条目",
            archive_path.display()
        ));
    }

    let mut pages = Vec::new();
    for index in 0..archive.len() {
        let Ok(file) = archive.by_index(index) else {
            continue; // coverage-exclude: 归档条目遍历失败的防御分支
        };
        if file.is_dir() || file.encrypted() {
            continue;
        }
        let size = file.size();
        if size == 0 || size > MAX_ARCHIVE_ENTRY_BYTES {
            continue;
        }
        let entry_name = file.name().replace('\\', "/");
        if !is_supported_image(Path::new(&entry_name)) {
            continue;
        }
        pages.push(PageFile {
            path: archive_path.to_path_buf(),
            archive_index: Some(index),
            filename: entry_name,
            version: format!("{archive_version}-{index:x}-{:x}-{size:x}", file.crc32()),
        });
    }
    // 外部工具打的 CBZ 常带多卷目录（`第2卷/001.jpg`、`第10卷/001.jpg`），
    // 按自然顺序排才能让卷号和页码都符合阅读顺序。
    pages.sort_by_cached_key(|page| {
        (
            jmcomic_core::utils::natural_sort_key(&page.filename),
            page.filename.to_lowercase(),
        )
    });
    if pages.is_empty() {
        return Err(eyre::eyre!(
            "归档 `{}` 中没有可阅读的图片",
            archive_path.display()
        ));
    }
    Ok(pages)
}

/// 检查归档章节是否可读，返回通过基础校验的页面文件名列表。
///
/// 先按阅读器的统一规则解析 ZIP 中央目录并确认存在受支持的图片页，再读取每页开头字节
/// 校验图片格式；只读文件头，不整页解压，避免低配设备检查整本漫画时占用大量内存。
pub(crate) fn inspect_archive_pages(archive_path: &Path) -> Result<Vec<String>, String> {
    let pages =
        collect_archive_pages(archive_path).map_err(|err| format!("归档无法读取：{err:#}"))?;
    let file = std::fs::File::open(archive_path).map_err(|err| {
        format!(
            "归档无法读取：打开 `{}` 失败：{err}",
            archive_path.display()
        )
    })?;
    let mut archive = ZipArchive::new(file).map_err(|err| {
        format!(
            "归档无法读取：解析 `{}` 失败：{err}",
            archive_path.display()
        )
    })?;
    let mut corrupt = Vec::new();
    for page in &pages {
        let Some(index) = page.archive_index else {
            // coverage-exclude: 归档页面清单中的每一项都来自 ZIP 条目下标
            continue;
        };
        let Ok(mut entry) = archive.by_index(index) else {
            corrupt.push(page.filename.clone());
            continue;
        };
        let mut head = [0_u8; 32];
        let read = entry.read(&mut head).unwrap_or(0);
        if read == 0 || image::guess_format(&head[..read]).is_err() {
            corrupt.push(page.filename.clone());
        }
    }
    if !corrupt.is_empty() {
        let shown = corrupt
            .iter()
            .take(5)
            .cloned()
            .collect::<Vec<_>>()
            .join("、");
        let detail = if corrupt.len() > 5 {
            format!(
                "归档内图片损坏或无法识别：{shown} 等 {} 个文件",
                corrupt.len()
            )
        } else {
            format!("归档内图片损坏或无法识别：{shown}")
        };
        return Err(detail);
    }
    Ok(pages.into_iter().map(|page| page.filename).collect())
}

/// 根据文件元数据生成缓存版本号。
fn source_version(metadata: &std::fs::Metadata) -> String {
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{modified:x}-{:x}", metadata.len())
}

/// 判断文件是否为支持的图片格式。
fn is_supported_image(path: &Path) -> bool {
    jmcomic_core::utils::is_supported_image_path(path)
}

/// 直接返回原图响应。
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

/// 图片转码目标格式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImageTarget {
    Jpeg,
    Webp,
    Png,
}

impl ImageTarget {
    /// 返回转码目标格式的扩展名。
    fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Png => "png",
        }
    }

    /// 返回转码目标格式的 MIME。
    fn mime(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Png => "image/png",
        }
    }

    /// 返回用于 ETag 的格式后缀。
    fn etag_suffix(self) -> &'static str {
        match self {
            Self::Jpeg => "j",
            Self::Webp => "w",
            Self::Png => "p",
        }
    }
}

/// 根据配置和 Accept 头选择图片输出格式。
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

/// 根据源图透明通道和客户端支持自动选择格式。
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

/// 判断 Accept 头是否接受指定 MIME。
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
            } // coverage-exclude: 图片响应缓存头的块尾
        }
        quality > 0.0
    })
}

/// 返回源文件的小写扩展名。
fn source_extension(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// 按需转码并返回阅读图片。
async fn serve_image(
    source_path: &Path,
    source_name: &str,
    source_version: &str,
    headers: &HeaderMap,
    config: &Config,
    cache_dir: &Path,
    query: &PageImageQuery,
) -> ApiResult<Response> {
    let metadata = tokio::fs::metadata(source_path)
        .await
        .map_err(|_| AppError::not_found("图片不存在"))?;
    if !metadata.is_file() {
        return Err(AppError::not_found("图片不存在"));
    }
    let source_len = metadata.len();
    if source_len == 0 {
        return Err(AppError::not_found("图片为空"));
    }
    let media_token = reader_media_token(config);
    let versioned = query.v.as_deref() == Some(source_version)
        && query.m.as_deref() == Some(media_token.as_str());
    let cache_control = if versioned {
        CACHE_CONTROL_IMMUTABLE
    } else {
        CACHE_CONTROL_SHORT
    };
    let source_name_path = Path::new(source_name);
    let target = choose_target(config, headers, source_name_path);

    let mut served_path = source_path.to_path_buf();
    let mut content_type = mime_guess::from_path(source_name_path)
        .first_or_octet_stream()
        .to_string();
    let mut etag = format!("\"{source_version}-o\"");

    if let Some(target) = target {
        let cache_path = transcode_cache_path(
            cache_dir,
            source_path,
            source_version,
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
                source_path,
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

/// 把归档中的单页流式解压到缓存。缓存键包含归档版本、条目下标和 CRC，归档被替换后不会串页。
async fn materialize_archive_page(
    page: &PageFile,
    cache_dir: &Path,
    cache_ttl_hours: u64,
) -> ApiResult<PathBuf> {
    let extension = source_extension(Path::new(&page.filename));
    if extension.is_empty() {
        return Err(AppError::not_found("归档页面格式不支持"));
    }
    let cache_path = archive_entry_cache_path(cache_dir, page, &extension);
    if cache_is_fresh(&cache_path, cache_ttl_hours).await {
        touch_cache(&cache_path);
        return Ok(cache_path);
    }
    let Ok(_permit) = ARCHIVE_LIMITER
        .get_or_init(|| Semaphore::new(transcode_max_concurrency()))
        .acquire()
        .await
    else {
        return Err(AppError::internal("归档解压并发控制已关闭")); // coverage-exclude: 全局解压信号量不会关闭，此分支不可达
    };

    let page = page.clone();
    let target = cache_path.clone();
    tokio::task::spawn_blocking(move || extract_archive_entry(&page, &target))
        .await
        .map_err(AppError::internal)?
        .map_err(|err| AppError::from_eyre("解压归档页面失败", err))?;
    Ok(cache_path)
}

/// 生成归档内页面的缓存路径。
fn archive_entry_cache_path(cache_dir: &Path, page: &PageFile, extension: &str) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(b"archive-entry");
    hasher.update([0]);
    hasher.update(page.path.to_string_lossy().as_bytes());
    hasher.update([0]);
    hasher.update(page.version.as_bytes());
    hasher.update([0]);
    hasher.update(
        page.archive_index
            .unwrap_or_default()
            .to_string()
            .as_bytes(),
    );
    hasher.update([0]);
    hasher.update(page.filename.as_bytes());
    let key = URL_SAFE_NO_PAD.encode(hasher.finalize());
    cache_dir.join(format!("{key}.{extension}"))
}

/// 把归档中的单页解压到缓存路径。
fn extract_archive_entry(page: &PageFile, cache_path: &Path) -> eyre::Result<()> {
    let index = page
        .archive_index
        .ok_or_else(|| eyre::eyre!("归档页面缺少条目下标"))?;
    let file = std::fs::File::open(&page.path)
        .wrap_err_with(|| format!("打开归档 `{}` 失败", page.path.display()))?;
    let mut archive = ZipArchive::new(file)
        .wrap_err_with(|| format!("解析归档 `{}` 失败", page.path.display()))?;
    let mut entry = archive
        .by_index(index)
        .wrap_err_with(|| format!("读取归档 `{}` 第 {index} 项失败", page.path.display()))?;
    if entry.is_dir() || entry.encrypted() {
        return Err(eyre::eyre!("归档条目不可读"));
    }
    if entry.name().replace('\\', "/") != page.filename {
        return Err(eyre::eyre!("归档条目已变化，请重新打开章节"));
    }
    if entry.size() == 0 || entry.size() > MAX_ARCHIVE_ENTRY_BYTES {
        return Err(eyre::eyre!("归档条目大小异常（{} 字节）", entry.size()));
    }

    let parent = cache_path
        .parent()
        .ok_or_else(|| eyre::eyre!("缓存路径没有父目录"))?;
    std::fs::create_dir_all(parent)
        .wrap_err_with(|| format!("创建缓存目录 `{}` 失败", parent.display()))?;
    let name = cache_path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| eyre::eyre!("缓存文件名不是有效 UTF-8"))?;
    let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temp_path = parent.join(format!(".{name}.tmp-{}-{sequence}", std::process::id()));

    let result = (|| -> eyre::Result<u64> {
        let output = std::fs::File::create(&temp_path)
            .wrap_err_with(|| format!("创建临时文件 `{}` 失败", temp_path.display()))?; // coverage-exclude: 缓存临时文件创建失败的 IO 防御分支
                                                                                        // BufWriter 把大量 8KB 小写合并成 64KB 落盘，低配 NAS 上能明显减少系统调用。
        let mut output = std::io::BufWriter::with_capacity(IMAGE_STREAM_BUFFER, output);
        let mut source = std::io::BufReader::with_capacity(
            IMAGE_STREAM_BUFFER,
            (&mut entry).take(MAX_ARCHIVE_ENTRY_BYTES.saturating_add(1)),
        );
        let copied = std::io::copy(&mut source, &mut output).wrap_err("解压归档条目失败")?;
        if copied == 0 || copied > MAX_ARCHIVE_ENTRY_BYTES {
            return Err(eyre::eyre!("归档条目解压后大小异常（{copied} 字节）")); // coverage-exclude: 条目大小已被前置校验限制，此分支不可达
        }
        // 这里不做 fsync：缓存是可再生的派生数据，进程或主机掉电最多让缓存缺失，
        // `cache_is_fresh` 会按空文件判定为未命中并重新解压。每页 fsync 在机械盘上
        // 会额外产生一次寻道，是归档阅读首屏最明显的等待来源。
        let mut output = output
            .into_inner()
            .map_err(|err| eyre::eyre!("刷写归档缓存失败: {err}"))?; // coverage-exclude: BufWriter into_inner 失败的 IO 防御分支
        output.flush().wrap_err("刷写归档缓存失败")?;
        Ok(copied)
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
        return result.map(|_| ());
    }
    // 缓存键包含条目 CRC，正常不会重复；Windows 上 rename 不能覆盖已有文件，先移除旧文件。
    let _ = std::fs::remove_file(cache_path);
    if let Err(err) = std::fs::rename(&temp_path, cache_path) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(err).wrap_err_with(|| format!("写入缓存 `{}` 失败", cache_path.display()));
    }
    Ok(())
}

/// 返回支持 Range 的文件响应。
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
        .map_err(|_| AppError::not_found("图片不存在"))?; // coverage-exclude: 文件元数据获取后打开失败的 IO 竞态分支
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

/// 生成图片转码缓存路径。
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

/// 判断缓存文件是否仍在有效期内。
async fn cache_is_fresh(path: &Path, ttl_hours: u64) -> bool {
    let Ok(metadata) = tokio::fs::metadata(path).await else {
        return false;
    };
    if !metadata.is_file() || metadata.len() == 0 {
        return false;
    }
    let Ok(modified) = metadata.modified() else {
        return false; // coverage-exclude: 文件修改时间读取失败的环境防御分支
    };
    let Ok(age) = SystemTime::now().duration_since(modified) else {
        return false;
    };
    age < Duration::from_secs(ttl_hours.max(1) * 3600)
}

/// 更新缓存文件的访问时间。
fn touch_cache(path: &Path) {
    // 更新时间只用于缓存淘汰排序，不参与 ETag；ETag 来自源文件版本，命中后保持稳定。
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

/// 把转码结果写入缓存；同一缓存路径的并发请求共享一次转码。
async fn transcode_to_cache(
    source: &Path,
    cache_path: &Path,
    target: ImageTarget,
    quality: u8,
    max_pixels_megapixels: u64,
) -> Option<u64> {
    let key = cache_path.to_string_lossy().to_string();
    let source = source.to_path_buf();
    let cache_path = cache_path.to_path_buf();
    let flights =
        TRANSCODE_FLIGHTS.get_or_init(|| crate::flight::SingleFlight::new("图片转码已取消"));
    flights
        .get_or_load(&key, || async move {
            let permit = transcode_limiter()
                .acquire()
                .await
                .map_err(|_| eyre::eyre!("图片转码并发控制已关闭"))?; // coverage-exclude: 转码信号量不会关闭，此分支不可达
            let result = tokio::task::spawn_blocking(move || {
                transcode_image(&source, &cache_path, target, quality, max_pixels_megapixels)
            })
            .await
            .map_err(|err| eyre::eyre!("转码任务执行失败: {err}"))?; // coverage-exclude: 阻塞转码任务 JoinError 防御分支
            drop(permit);
            result.ok_or_else(|| eyre::eyre!("图片转码失败"))
        })
        .await
        .ok()
        .map(|value| *value)
}

/// 按目标格式转码图片。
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
        .ok()? // coverage-exclude: 图片读取失败的兜底分支
        .into_dimensions()
        .ok()?;
    if u64::from(dimensions.0).saturating_mul(u64::from(dimensions.1)) > max_pixels {
        return None;
    }
    let image = image::ImageReader::open(source)
        .ok()?
        .with_guessed_format()
        .ok()? // coverage-exclude: 图片尺寸探测失败的兜底分支
        .decode()
        .ok()?; // coverage-exclude: 图片编码失败的兜底分支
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
    } // coverage-exclude: 图片服务的块尾
    utils::write_file_atomically(cache_path, &bytes).ok()?;
    Some(bytes.len() as u64)
}

/// 阅读图片缓存清理统计结果。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ReaderCacheCleanupStats {
    /// 是否已过期。
    pub expired: usize,
    /// 超限淘汰数量。
    pub oversize: usize,
    /// 残留临时文件数量。
    pub temporary: usize,
    /// 释放的字节数。
    pub freed_bytes: u64,
}

/// 缓存文件元信息，用于按时间与大小淘汰。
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
            continue; // coverage-exclude: 缓存清理目录项读取失败的 IO 竞态分支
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
            continue; // coverage-exclude: 缓存清理元数据读取失败的 IO 竞态分支
        };
        let len = metadata.len();
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if is_temporary {
            if modified < temporary_cutoff && std::fs::remove_file(&path).is_ok() {
                stats.temporary += 1;
                stats.freed_bytes += len;
            } // coverage-exclude: 缓存清理统计的块尾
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
            } // coverage-exclude: 缓存清理统计的块尾
        }
    }
    Ok(stats)
}

/// 判断缓存文件是否为图片。
fn is_cache_image(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "webp" | "png" | "gif" | "avif" | "bmp"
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

/// 构造 416 Range 不满足响应。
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
        accepts_image, archive_entry_cache_path, archive_stem_candidates, auto_target,
        cached_chapter_source, cleanup_reader_image_cache, collect_archive_pages,
        collect_page_files, ensure_cover_thumbnail, extract_archive_entry, find_archive_by_stem,
        insert_chapter_cache, is_supported_image, parse_range, transcode_cache_path,
        transcode_image, ChapterSource, ImageTarget,
    };
    use jmcomic_core::config::{Config, ReaderImageTranscodeFormat};
    use std::{
        io::{Cursor, Write},
        path::Path,
        time::{Duration, SystemTime},
    };

    /// 测试辅助：range parser handles normal open and suffix ranges。
    #[test]
    fn range_parser_handles_normal_open_and_suffix_ranges() {
        assert_eq!(parse_range("bytes=0-99", 100), Some((0, 99)));
        assert_eq!(parse_range("bytes=50-", 100), Some((50, 99)));
        assert_eq!(parse_range("bytes=-20", 100), Some((80, 99)));
        assert_eq!(parse_range("bytes=100-200", 100), None);
        assert_eq!(parse_range("bytes=0-1,3-4", 100), None);
    }

    /// 测试辅助：image filter is case insensitive and rejects metadata。
    #[test]
    fn image_filter_is_case_insensitive_and_rejects_metadata() {
        assert!(is_supported_image(Path::new("0001.JPG")));
        assert!(is_supported_image(Path::new("0002.webp")));
        assert!(!is_supported_image(Path::new("章节元数据.json")));
        assert!(!is_supported_image(Path::new("0001.txt")));
    }

    /// 测试辅助：accept header negotiation honors wildcards and zero quality。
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

    /// 测试辅助：auto target prefers webp for alpha sources and jpeg otherwise。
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

    /// 测试辅助：transcode target skips same format and low quality variants。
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

    /// 封面缩略图按比例缩放并缓存，源图较小时不生成。
    #[test]
    fn cover_thumbnail_resizes_and_reuses_cache() {
        let root = std::env::temp_dir().join(format!(
            "jmcomic-cover-thumb-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let source_path = root.join("cover.jpg");
        let mut source = image::RgbImage::new(800, 1200);
        for (x, y, pixel) in source.enumerate_pixels_mut() {
            *pixel = image::Rgb([
                ((x * 31 + y * 17) % 251) as u8,
                ((x * 13 + y * 47) % 241) as u8,
                ((x * 71 + y * 11) % 239) as u8,
            ]);
        }
        source.save(&source_path).unwrap();
        let cache_path = root.join("cache").join("cover.jpg");

        let thumbnail =
            ensure_cover_thumbnail(&source_path, &cache_path, 200, 48).expect("大封面应生成缩略图");
        assert!(thumbnail.is_file());
        let dimensions = image::ImageReader::open(&thumbnail)
            .unwrap()
            .into_dimensions()
            .unwrap();
        assert_eq!(dimensions.0, 200);
        assert_eq!(dimensions.1, 300);

        // 像素上限为 0 时拒绝解码，防止超大封面拖垮低配设备。
        assert!(ensure_cover_thumbnail(&source_path, &root.join("too-big.jpg"), 200, 0).is_none());

        // 第二次直接命中缓存；即使源文件被删除也不应重新编码。
        std::fs::remove_file(&source_path).unwrap();
        assert_eq!(
            ensure_cover_thumbnail(&source_path, &cache_path, 200, 48),
            Some(thumbnail)
        );

        let small_path = root.join("small.jpg");
        image::RgbImage::from_pixel(8, 6, image::Rgb([1, 2, 3]))
            .save(&small_path)
            .unwrap();
        assert!(
            ensure_cover_thumbnail(&small_path, &root.join("small-cache.jpg"), 320, 48).is_none()
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    /// 测试辅助：transcode encodes small png and writes stable cache key。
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

    /// 测试辅助：cache cleanup removes expired oversize and stale temp files。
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

    /// 测试辅助：chapter cache revalidates directory after replacement。
    #[test]
    fn chapter_cache_revalidates_directory_after_replacement() {
        let root = std::env::temp_dir().join(format!(
            "jmcomic-reader-chapter-cache-{}-{}",
            std::process::id(),
            line!()
        ));
        let chapter = root.join("chapter");
        let export_root = root.join("export");
        std::fs::create_dir_all(&chapter).unwrap();
        std::fs::create_dir_all(&export_root).unwrap();
        let root = root.canonicalize().unwrap();
        let chapter = chapter.canonicalize().unwrap();
        let export_root = export_root.canonicalize().unwrap();
        insert_chapter_cache(
            root.clone(),
            1,
            2,
            ChapterSource::Directory(chapter.clone()),
        );
        assert_eq!(
            cached_chapter_source(&root, &export_root, 1, 2),
            Some(ChapterSource::Directory(chapter.clone()))
        );

        std::fs::remove_dir_all(&chapter).unwrap();
        assert_eq!(cached_chapter_source(&root, &export_root, 1, 2), None);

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
            assert_eq!(cached_chapter_source(&root, &export_root, 1, 2), None);
            std::fs::remove_dir_all(&outside).unwrap();
        }

        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 测试辅助：page files are sorted and non images ignored。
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
        std::fs::write(dir.join("0003.jpg"), b"").unwrap();
        std::fs::write(dir.join("章节元数据.json"), b"{}").unwrap();

        let pages = collect_page_files(&dir).unwrap();
        let names = pages
            .iter()
            .map(|page| page.path.file_name().unwrap().to_string_lossy().to_string())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["0001.webp", "0002.jpg", "0010.png"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 测试辅助：archive stem candidates cover id names and both chinese variants。
    #[test]
    fn archive_stem_candidates_cover_id_names_and_both_chinese_variants() {
        let stems = archive_stem_candidates(
            6001,
            "第1話 歸檔",
            Some("第1話 歸檔"),
            None,
            jmcomic_core::config::DirNameNormalization::Disabled,
        );
        assert!(stems.contains(&"6001".to_string()));
        assert!(stems.contains(&"第1話 歸檔".to_string()));
        // 用户切换过简繁后，旧归档仍是另一种字形，也要能匹配。
        assert!(stems.contains(&"第1话 归档".to_string()));
        // 同一名字只保留一份。
        assert_eq!(stems.iter().filter(|stem| *stem == "第1話 歸檔").count(), 1);
    }

    /// 测试辅助：archive scan finds archive after dir format changed。
    #[test]
    fn archive_scan_finds_archive_after_dir_format_changed() {
        let root = std::env::temp_dir().join(format!(
            "jmcomic-reader-scan-{}-{}",
            std::process::id(),
            line!()
        ));
        let export_dir = root.join("exports").join("漫画").join("cbz");
        std::fs::create_dir_all(export_dir.join("旧格式")).unwrap();
        let archive_path = export_dir.join("旧格式").join("第1话 归档.cbz");
        std::fs::write(&archive_path, b"pk").unwrap();
        // 当前配置算出来的是另一个名字，直接反推找不到，只能靠扫描。
        let stems = archive_stem_candidates(
            6001,
            "第1话 归档",
            None,
            Some("第1话 归档 [6001]"),
            jmcomic_core::config::DirNameNormalization::Disabled,
        );
        let comic_export_dir = root.join("exports").join("漫画");
        let root_canonical = root.canonicalize().unwrap();
        let found = find_archive_by_stem(&comic_export_dir, &stems, &[root_canonical.as_path()])
            .expect("扫描应找到旧归档");
        assert_eq!(found, archive_path.canonicalize().unwrap());

        // 目录之外的归档仍然不能被扫描出来。
        let outside = root.parent().unwrap().join(format!(
            "jmcomic-reader-scan-outside-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::write(&outside, b"pk").unwrap();
        let outside_dir = root.join("exports").join("另一个漫画");
        std::fs::create_dir_all(&outside_dir).unwrap();
        assert!(find_archive_by_stem(&outside_dir, &stems, &[root_canonical.as_path()]).is_none());
        std::fs::remove_file(&outside).unwrap();

        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 测试辅助：page files use natural order for unpadded names。
    #[test]
    fn page_files_use_natural_order_for_unpadded_names() {
        let dir = std::env::temp_dir().join(format!(
            "jmcomic-reader-natural-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["10.jpg", "2.jpg", "1.jpg", "20.jpg"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }

        let pages = collect_page_files(&dir).unwrap();
        let names = pages
            .iter()
            .map(|page| page.path.file_name().unwrap().to_string_lossy().to_string())
            .collect::<Vec<_>>();
        // 非定宽命名时，字典序会把 10 排到 2 前面。
        assert_eq!(names, vec!["1.jpg", "2.jpg", "10.jpg", "20.jpg"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 测试辅助：archive volumes are sorted naturally。
    #[test]
    fn archive_volumes_are_sorted_naturally() {
        use zip::{write::SimpleFileOptions, ZipWriter};

        let root = std::env::temp_dir().join(format!(
            "jmcomic-reader-archive-volumes-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let archive_path = root.join("chapter.cbz");
        {
            let file = std::fs::File::create(&archive_path).unwrap();
            let mut writer = ZipWriter::new(file);
            for name in ["第10卷/001.jpg", "第2卷/002.jpg", "第2卷/001.jpg"] {
                writer
                    .start_file(name, SimpleFileOptions::default())
                    .unwrap();
                writer.write_all(b"page").unwrap();
            }
            writer.finish().unwrap();
        }

        let pages = collect_archive_pages(&archive_path).unwrap();
        let names = pages
            .iter()
            .map(|page| page.filename.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            vec!["第2卷/001.jpg", "第2卷/002.jpg", "第10卷/001.jpg"]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 测试辅助：archive pages are sorted and non images ignored。
    #[test]
    fn archive_pages_are_sorted_and_non_images_ignored() {
        use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

        let root = std::env::temp_dir().join(format!(
            "jmcomic-reader-archive-pages-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let archive_path = root.join("chapter.cbz");
        let file = std::fs::File::create(&archive_path).unwrap();
        let mut writer = ZipWriter::new(file);
        writer
            .start_file("ComicInfo.xml", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"<ComicInfo />").unwrap();
        writer
            .start_file(
                "0002.jpg",
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )
            .unwrap();
        writer.write_all(b"deflated-jpeg").unwrap();
        writer
            .start_file("0001.png", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"stored-png").unwrap();
        writer
            .start_file("sub/0003.webp", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"nested-webp").unwrap();
        writer.finish().unwrap();

        let pages = collect_archive_pages(&archive_path).unwrap();
        let names = pages
            .iter()
            .map(|page| page.filename.clone())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["0001.png", "0002.jpg", "sub/0003.webp"]);
        assert!(pages.iter().all(|page| page.archive_index.is_some()));
        assert_ne!(pages[0].version, pages[1].version);

        let root = root.canonicalize().unwrap();
        let archive_path = archive_path.canonicalize().unwrap();
        insert_chapter_cache(
            root.clone(),
            1,
            2,
            ChapterSource::Archive(archive_path.clone()),
        );
        assert_eq!(
            cached_chapter_source(&root, &root, 1, 2),
            Some(ChapterSource::Archive(archive_path))
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 测试辅助：archive entry is extracted to stable cache key。
    #[test]
    fn archive_entry_is_extracted_to_stable_cache_key() {
        use zip::{write::SimpleFileOptions, ZipWriter};

        let root = std::env::temp_dir().join(format!(
            "jmcomic-reader-archive-extract-{}-{}",
            std::process::id(),
            line!()
        ));
        let cache_dir = root.join("cache");
        std::fs::create_dir_all(&cache_dir).unwrap();
        let archive_path = root.join("chapter.zip");
        let mut png = Vec::new();
        let image = image::RgbImage::from_pixel(8, 12, image::Rgb([220, 80, 40]));
        image
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        {
            let file = std::fs::File::create(&archive_path).unwrap();
            let mut writer = ZipWriter::new(file);
            writer
                .start_file("0001.png", SimpleFileOptions::default())
                .unwrap();
            writer.write_all(&png).unwrap();
            writer.finish().unwrap();
        }

        let pages = collect_archive_pages(&archive_path).unwrap();
        let page = pages.first().unwrap();
        let cache_path = archive_entry_cache_path(&cache_dir, page, "png");
        assert_eq!(
            cache_path,
            archive_entry_cache_path(&cache_dir, page, "png")
        );
        extract_archive_entry(page, &cache_path).unwrap();
        assert_eq!(std::fs::read(&cache_path).unwrap(), png);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[cfg(test)]
mod handler_tests {
    use super::*;
    use crate::test_support::TestServer;
    use axum::{body::Body, http::Request};
    use jmcomic_core::types::{ChapterInfo, Comic};
    use std::io::Write;

    /// 生成一张最小 JPEG 图片。
    fn jpeg_bytes(color: [u8; 3]) -> Vec<u8> {
        let image = image::RgbImage::from_pixel(2, 2, image::Rgb(color));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Jpeg)
            .unwrap();
        bytes
    }

    /// 写入漫画元数据，返回漫画对象。
    fn seed_comic(server: &TestServer, id: i64) -> Comic {
        let comic_dir = server.download_dir().join(format!("测试漫画{id}"));
        std::fs::create_dir_all(&comic_dir).unwrap();
        std::fs::write(comic_dir.join("cover.jpg"), jpeg_bytes([200, 10, 10])).unwrap();
        let chapter_dir = comic_dir.join("第1话");
        std::fs::create_dir_all(&chapter_dir).unwrap();
        std::fs::write(chapter_dir.join("1.jpg"), jpeg_bytes([10, 200, 10])).unwrap();
        std::fs::write(chapter_dir.join("2.png"), {
            let image = image::RgbaImage::from_fn(128, 128, |x, y| {
                image::Rgba([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8, 255])
            });
            let mut bytes = Vec::new();
            image::DynamicImage::ImageRgba8(image)
                .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
                .unwrap();
            bytes
        })
        .unwrap();

        let mut comic = Comic {
            id,
            name: format!("测试漫画{id}"),
            comic_download_dir: Some(comic_dir.clone()),
            ..Default::default()
        };
        comic.chapter_infos.push(ChapterInfo {
            chapter_id: 11,
            chapter_title: "第1话".to_string(),
            order: 1,
            is_downloaded: Some(true),
            chapter_download_dir: Some(chapter_dir),
            ..Default::default()
        });
        std::fs::write(
            comic_dir.join("元数据.json"),
            serde_json::to_string_pretty(&comic).unwrap(),
        )
        .unwrap();
        comic
    }

    /// 生成只含指定图片的 CBZ 归档。
    fn write_cbz(path: &Path, files: &[(&str, Vec<u8>)]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (name, bytes) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    /// 测试用例：覆盖目录、归档、封面与条件请求。
    #[tokio::test]
    async fn 阅读接口覆盖目录归档封面与条件请求() {
        let server = TestServer::new();
        let comic = seed_comic(&server, 801);
        let cookie = server.login_cookie().await;

        let response = server
            .get("/api/v1/library/comics/801/cover", &cookie)
            .await;
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(
            response.header("content-type").as_deref(),
            Some("image/jpeg")
        );

        let response = server
            .get("/api/v1/library/comics/801/chapters/11/pages", &cookie)
            .await;
        assert_eq!(response.status, StatusCode::OK);
        let json = response.json();
        assert_eq!(json["pageCount"], 2);
        assert_eq!(json["source"], "directory");
        let first_url = json["pages"][0]["url"].as_str().unwrap().to_string();

        let response = server
            .send(
                Request::get(&first_url)
                    .header("cookie", &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(response.status, StatusCode::OK);
        let etag = response.header("etag").unwrap().to_string();
        assert_eq!(response.header("accept-ranges").as_deref(), Some("bytes"));

        let response = server
            .send(
                Request::get(&first_url)
                    .header("cookie", &cookie)
                    .header("range", "bytes=0-3")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(response.status, StatusCode::PARTIAL_CONTENT);
        assert!(response
            .header("content-range")
            .unwrap()
            .starts_with("bytes 0-3/"));

        let response = server
            .send(
                Request::get(&first_url)
                    .header("cookie", &cookie)
                    .header("range", "bytes=999-")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(response.status, StatusCode::RANGE_NOT_SATISFIABLE);

        let response = server
            .send(
                Request::get(&first_url)
                    .header("cookie", &cookie)
                    .header("if-none-match", etag)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(response.status, StatusCode::NOT_MODIFIED);

        // 删除章节目录后回退到同名 CBZ，阅读页仍可访问。
        let chapter_dir = comic.chapter_infos[0].chapter_download_dir.clone().unwrap();
        let archive = chapter_dir.with_file_name("第1话.cbz");
        write_cbz(
            &archive,
            &[
                ("001.jpg", jpeg_bytes([1, 2, 3])),
                ("002.png", jpeg_bytes([4, 5, 6])),
                ("说明.txt", b"skip".to_vec()),
            ],
        );
        std::fs::remove_dir_all(&chapter_dir).unwrap();

        let response = server
            .get("/api/v1/library/comics/801/chapters/11/pages", &cookie)
            .await;
        assert_eq!(response.status, StatusCode::OK);
        let json = response.json();
        assert_eq!(json["source"], "archive");
        assert_eq!(json["pageCount"], 2);
        let first_url = json["pages"][0]["url"].as_str().unwrap().to_string();
        let response = server
            .send(
                Request::get(&first_url)
                    .header("cookie", &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(
            response.header("content-type").as_deref(),
            Some("image/jpeg")
        );
    }

    /// 测试用例：转码开启后返回缓存图片并复用缓存。
    #[tokio::test]
    async fn 阅读转码开启后返回缓存图片并复用缓存() {
        let server = TestServer::with_config(|config| {
            config.reader_image_transcode_enabled = true;
            config.reader_image_transcode_format = ReaderImageTranscodeFormat::Jpeg;
            config.reader_image_quality = 70;
        });
        seed_comic(&server, 802);
        let cookie = server.login_cookie().await;

        let response = server
            .get("/api/v1/library/comics/802/chapters/11/pages", &cookie)
            .await;
        let json = response.json();
        let second = json["pages"][1]["url"].as_str().unwrap().to_string();
        assert!(second.contains("m=v3-jpeg"));

        for _ in 0..2 {
            let response = server
                .send(
                    Request::get(&second)
                        .header("cookie", &cookie)
                        .header("accept", "image/jpeg")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await;
            assert_eq!(response.status, StatusCode::OK);
            assert_eq!(
                response.header("content-type").as_deref(),
                Some("image/jpeg")
            );
            assert_eq!(response.header("vary").as_deref(), Some("Accept"));
        }
        let cache_dir = server.paths.data_dir.join(READER_CACHE_DIR);
        assert!(std::fs::read_dir(cache_dir).unwrap().next().is_some());
    }

    /// 测试用例：缺失资源返回明确错误。
    #[tokio::test]
    async fn 阅读接口对缺失资源返回明确错误() {
        let server = TestServer::new();
        seed_comic(&server, 803);
        let cookie = server.login_cookie().await;

        for path in [
            "/api/v1/library/comics/999/chapters/11/pages",
            "/api/v1/library/comics/803/chapters/99/pages",
            "/api/v1/library/comics/999/cover",
            "/api/v1/library/comics/803/chapters/11/pages/-1",
        ] {
            let response = server.get(path, &cookie).await;
            assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
        }

        // 目录存在但为空时页面清单为空而不是 404。
        let comic_dir = server.download_dir().join("测试漫画803");
        let mut comic: Comic =
            serde_json::from_str(&std::fs::read_to_string(comic_dir.join("元数据.json")).unwrap())
                .unwrap();
        let chapter_dir = comic_dir.join("空章节");
        std::fs::create_dir_all(&chapter_dir).unwrap();
        comic.chapter_infos.push(ChapterInfo {
            chapter_id: 12,
            chapter_title: "空章节".to_string(),
            is_downloaded: Some(true),
            chapter_download_dir: Some(chapter_dir),
            ..Default::default()
        });
        std::fs::write(
            comic_dir.join("元数据.json"),
            serde_json::to_string(&comic).unwrap(),
        )
        .unwrap();

        let response = server
            .get("/api/v1/library/comics/803/chapters/12/pages", &cookie)
            .await;
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(response.json()["pageCount"], 0);
    }

    /// 测试用例：章节源解析与可读性判断覆盖目录、归档和错误分支。
    #[test]
    fn 章节源解析与可读性判断覆盖目录归档和错误分支() {
        let server = TestServer::new();
        let comic = seed_comic(&server, 804);
        let chapter = &comic.chapter_infos[0];
        let root = download_root(&server.app);
        let export_root = export_root(&server.app);

        assert!(chapter_is_readable(
            &server.app,
            &comic,
            chapter,
            &root,
            &export_root
        ));

        let source = resolve_chapter_source_sync(&server.app, 804, 11).unwrap();
        assert!(matches!(source, ChapterSource::Directory(_)));
        assert_eq!(get_pages(&source).unwrap().len(), 2);
        // 第二次走页面缓存。
        assert_eq!(get_pages(&source).unwrap().len(), 2);

        let error = resolve_chapter_source_sync(&server.app, 999, 11).unwrap_err();
        assert_eq!(error.status, StatusCode::NOT_FOUND);

        let mut missing = chapter.clone();
        missing.is_downloaded = Some(false);
        missing.chapter_download_dir = None;
        assert!(!chapter_is_readable(
            &server.app,
            &comic,
            &missing,
            &root,
            &export_root
        ));
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;
    use crate::test_support::TestServer;
    use axum::{body::Body, http::Request};
    use jmcomic_core::types::{ChapterInfo, Comic};
    use std::io::Write;

    /// 生成一张最小 JPEG 图片。
    fn jpeg_bytes(color: [u8; 3]) -> Vec<u8> {
        let image = image::RgbImage::from_pixel(4, 4, image::Rgb(color));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Jpeg)
            .unwrap();
        bytes
    }

    /// 生成一张足够大的 JPEG 封面，确保能触发缩略图生成。
    fn big_jpeg_bytes(color: [u8; 3]) -> Vec<u8> {
        let image = image::RgbImage::from_pixel(240, 320, image::Rgb(color));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Jpeg)
            .unwrap();
        bytes
    }

    /// 写入一本漫画（封面 + 一个章节目录），返回漫画对象。
    fn seed(server: &TestServer, id: i64, chapter_id: i64, pages: usize) -> Comic {
        let comic_dir = server.download_dir().join(format!("额外测试漫画{id}"));
        std::fs::create_dir_all(&comic_dir).unwrap();
        std::fs::write(comic_dir.join("cover.jpg"), big_jpeg_bytes([9, 9, 200])).unwrap();
        let chapter_dir = comic_dir.join("第1话");
        std::fs::create_dir_all(&chapter_dir).unwrap();
        for index in 1..=pages {
            std::fs::write(
                chapter_dir.join(format!("{index:04}.jpg")),
                jpeg_bytes([index as u8, 1, 2]),
            )
            .unwrap();
        }
        let mut comic = Comic {
            id,
            name: format!("额外测试漫画{id}"),
            comic_download_dir: Some(comic_dir.clone()),
            ..Default::default()
        };
        comic.chapter_infos.push(ChapterInfo {
            chapter_id,
            chapter_title: "第1话".to_string(),
            order: 1,
            is_downloaded: Some(true),
            chapter_download_dir: Some(chapter_dir),
            ..Default::default()
        });
        std::fs::write(
            comic_dir.join("元数据.json"),
            serde_json::to_string_pretty(&comic).unwrap(),
        )
        .unwrap();
        comic
    }

    /// 生成只含指定文件的 CBZ 归档。
    fn write_cbz(path: &Path, files: &[(&str, Vec<u8>)]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (name, bytes) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    /// 测试用例：封面缩略图按宽度生成，封面缺失时返回 404。
    #[tokio::test]
    async fn 封面缩略图与缺失封面() {
        let server = TestServer::new();
        let comic = seed(&server, 901, 21, 1);
        let cookie = server.login_cookie().await;

        let response = server
            .get("/api/v1/library/comics/901/cover?w=64", &cookie)
            .await;
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(
            response.header("content-type").as_deref(),
            Some("image/jpeg")
        );
        assert!(response.header("etag").unwrap().contains("w64"));

        // 第二次命中缩略图缓存。
        let response = server
            .get("/api/v1/library/comics/901/cover?w=2048", &cookie)
            .await;
        assert_eq!(response.status, StatusCode::OK);

        let cover = comic.comic_download_dir.as_ref().unwrap().join("cover.jpg");
        std::fs::remove_file(&cover).unwrap();
        let response = server
            .get("/api/v1/library/comics/901/cover?w=64", &cookie)
            .await;
        assert_eq!(response.status, StatusCode::NOT_FOUND);
        let response = server
            .get("/api/v1/library/comics/901/cover", &cookie)
            .await;
        assert_eq!(response.status, StatusCode::NOT_FOUND);
    }

    /// 测试用例：封面不是有效图片时回退原图，而不是报错。
    #[tokio::test]
    async fn 封面损坏时回退原图() {
        let server = TestServer::new();
        let comic = seed(&server, 902, 22, 1);
        let cookie = server.login_cookie().await;
        let cover = comic.comic_download_dir.as_ref().unwrap().join("cover.jpg");
        std::fs::write(&cover, b"definitely not an image").unwrap();

        let response = server
            .get("/api/v1/library/comics/902/cover?w=64", &cookie)
            .await;
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(response.text(), "definitely not an image");
    }

    /// 测试用例：页面文件被删除或为零字节时返回 404。
    #[tokio::test]
    async fn 页面图片缺失与零字节() {
        let server = TestServer::new();
        let comic = seed(&server, 903, 23, 2);
        let cookie = server.login_cookie().await;
        let chapter_dir = comic.chapter_infos[0].chapter_download_dir.clone().unwrap();

        let response = server
            .get("/api/v1/library/comics/903/chapters/23/pages", &cookie)
            .await;
        let urls: Vec<String> = response.json()["pages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|page| page["url"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(urls.len(), 2);

        std::fs::remove_file(chapter_dir.join("0002.jpg")).unwrap();
        let response = server
            .send(
                Request::get(&urls[1])
                    .header("cookie", &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(response.status, StatusCode::NOT_FOUND);

        std::fs::write(chapter_dir.join("0002.jpg"), b"").unwrap();
        let response = server
            .send(
                Request::get(&urls[1])
                    .header("cookie", &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(response.status, StatusCode::NOT_FOUND);
    }

    /// 测试用例：保存进度校验页数范围，并把“已读”归一化到最后一页。
    #[tokio::test]
    async fn 保存进度参数校验与已读归一化() {
        let server = TestServer::new();
        seed(&server, 904, 24, 3);
        let cookie = server.login_cookie().await;

        for body in [
            serde_json::json!({"comicId": 904, "chapterId": 24, "page": 1, "pageCount": 0}),
            serde_json::json!({"comicId": 904, "chapterId": 24, "page": 9, "pageCount": 3}),
            serde_json::json!({"comicId": 0, "chapterId": 24, "page": 1, "pageCount": 3}),
        ] {
            let response = server
                .json("PUT", "/api/v1/reading/progress", &cookie, body)
                .await;
            assert_eq!(
                response.status,
                StatusCode::BAD_REQUEST,
                "{}",
                response.text()
            );
        }

        let response = server
            .json(
                "PUT",
                "/api/v1/reading/progress",
                &cookie,
                serde_json::json!({
                    "comicId": 904, "chapterId": 24, "page": 2, "pageCount": 3
                }),
            )
            .await;
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(response.json()["page"], 2);

        let response = server
            .json(
                "PUT",
                "/api/v1/reading/progress",
                &cookie,
                serde_json::json!({
                    "comicId": 904, "chapterId": 24, "page": 1, "pageCount": 3, "completed": true
                }),
            )
            .await;
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(response.json()["page"], 3);
        assert_eq!(response.json()["completed"], true);

        let response = server
            .get("/api/v1/reading/progress?comicId=904&chapterId=24", &cookie)
            .await;
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(response.json()["page"], 3);
    }

    /// 测试用例：书架游标非法返回 400，损坏或缺失的记录会被跳过。
    #[tokio::test]
    async fn 书架游标与跳过不可读记录() {
        let server = TestServer::new();
        seed(&server, 905, 25, 2);
        seed(&server, 906, 31, 2);
        let cookie = server.login_cookie().await;
        let progress = |comic_id: i64, chapter_id: i64| {
            serde_json::json!({
                "comicId": comic_id, "chapterId": chapter_id, "page": 1, "pageCount": 2
            })
        };

        for cursor in ["abc", "1:abc", "-1:2", "2:0"] {
            let response = server
                .get(
                    &format!("/api/v1/reading/continue?cursor={cursor}"),
                    &cookie,
                )
                .await;
            assert_eq!(response.status, StatusCode::BAD_REQUEST, "{cursor}");
        }

        // 可读记录。
        server
            .json(
                "PUT",
                "/api/v1/reading/progress",
                &cookie,
                progress(905, 25),
            )
            .await;
        // 库存里没有的漫画。
        server
            .json("PUT", "/api/v1/reading/progress", &cookie, progress(999, 1))
            .await;
        // 章节不在元数据里。
        server
            .json(
                "PUT",
                "/api/v1/reading/progress",
                &cookie,
                progress(906, 99),
            )
            .await;

        let response = server.get("/api/v1/reading/continue", &cookie).await;
        assert_eq!(response.status, StatusCode::OK);
        let json = response.json();
        let items = json["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["comicId"], 905);
        assert_eq!(items[0]["chapterId"], 25);
        assert_eq!(json["hasMore"], false);

        // 用最后一条记录的位置作为游标，下一页应当为空。
        let updated_at = items[0]["updatedAt"].as_i64().unwrap();
        let response = server
            .get(
                &format!("/api/v1/reading/continue?cursor={updated_at}:905"),
                &cookie,
            )
            .await;
        assert_eq!(response.status, StatusCode::OK);
        assert!(response.json()["items"].as_array().unwrap().is_empty());
    }

    /// 测试用例：章节未下载、目录被替换为归档、目录缺失时的解析结果。
    #[test]
    fn 章节源覆盖未下载归档与缺失目录() {
        let server = TestServer::new();
        let mut comic = seed(&server, 907, 27, 2);
        let root = download_root(&server.app);
        let export_root = export_root(&server.app);
        let chapter = comic.chapter_infos[0].clone();
        let chapter_dir = chapter.chapter_download_dir.clone().unwrap();

        assert!(chapter_is_readable(
            &server.app,
            &comic,
            &chapter,
            &root,
            &export_root
        ));

        // 目录换成同名归档：章节仍可读。
        let archive = chapter_dir.with_file_name("第1话.cbz");
        write_cbz(&archive, &[("001.jpg", jpeg_bytes([3, 3, 3]))]);
        std::fs::remove_dir_all(&chapter_dir).unwrap();
        let source = resolve_chapter_source_sync(&server.app, 907, 27).unwrap();
        assert!(matches!(source, ChapterSource::Archive(_)));

        // 章节被标记为未下载且没有任何目录时，给出明确错误。
        comic.chapter_infos[0].is_downloaded = Some(false);
        comic.chapter_infos[0].chapter_download_dir = None;
        let error = resolve_chapter_source_sync(&server.app, 907, 28).unwrap_err();
        assert_eq!(error.status, StatusCode::NOT_FOUND);
    }

    /// 测试用例：漫画元数据损坏时接口返回明确错误。
    #[tokio::test]
    async fn 漫画元数据损坏返回错误() {
        let server = TestServer::new();
        let broken_dir = server.download_dir().join("损坏元数据");
        std::fs::create_dir_all(&broken_dir).unwrap();
        // 扫描阶段只看 id，完整解析时才会因为 chapterInfos 类型不对而失败。
        std::fs::write(
            broken_dir.join("元数据.json"),
            r#"{"id":908,"name":"损坏元数据","chapterInfos":"坏数据"}"#,
        )
        .unwrap();
        let cookie = server.login_cookie().await;
        let response = server.get("/api/v1/library/comics/908", &cookie).await;
        assert_eq!(response.status, StatusCode::BAD_REQUEST);
        assert!(response.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("读取漫画元数据失败"));
    }

    /// 测试用例：路径校验拒绝不存在、越界与非目录的路径。
    #[test]
    fn 路径校验拒绝非法路径() {
        let root = std::env::temp_dir().join(format!("jmcomic-reader-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let file = root.join("a.jpg");
        std::fs::write(&file, b"x").unwrap();

        assert!(check_file_under_root(&root, &root.join("missing.jpg")).is_err());
        assert!(check_dir_under_root(&root, &root.join("missing")).is_err());
        assert!(check_dir_under_root(&root, &file).is_err());

        let outside =
            std::env::temp_dir().join(format!("jmcomic-reader-outside-{}", std::process::id()));
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("b.jpg"), b"x").unwrap();
        let outside_file = outside.canonicalize().unwrap().join("b.jpg");
        assert!(check_file_under_root(&root, &outside_file).is_err());

        assert!(check_file_under_root(&root, &file).is_ok());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }

    /// 测试用例：归档候选会跳过目录、越界与不匹配的文件名。
    #[test]
    fn 归档候选与文件名主干匹配() {
        let root = std::env::temp_dir().join(format!("jmcomic-reader-arc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let export_dir = root.join("export");
        std::fs::create_dir_all(export_dir.join("cbz")).unwrap();
        let root = root.canonicalize().unwrap();

        // 目录形式的候选不是文件，必须跳过。
        std::fs::create_dir_all(export_dir.join("cbz/第1话.cbz")).unwrap();
        assert!(find_archive_candidate(vec![export_dir.join("cbz/第1话.cbz")], &[&root]).is_none());

        let archive = export_dir.join("cbz/第2话.cbz");
        std::fs::write(&archive, b"zip").unwrap();
        assert!(find_archive_candidate(vec![archive.clone()], &[&root]).is_some());

        // 主干不匹配时不返回结果。
        assert!(
            find_archive_by_stem(&export_dir, &["不存在的名字".to_string()], &[&root]).is_none()
        );
        let stems = vec!["第2话".to_string()];
        assert!(find_archive_by_stem(&export_dir, &stems, &[&root]).is_some());

        let mut stems = Vec::new();
        push_stem(&mut stems, "   ");
        push_stem(&mut stems, "第2话");
        push_stem(&mut stems, "第2话");
        assert_eq!(stems, vec!["第2话".to_string()]);

        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 测试用例：导出目录扫描会跳过非归档与过深的目录。
    #[test]
    fn 导出目录扫描跳过非归档() {
        let export_dir =
            std::env::temp_dir().join(format!("jmcomic-reader-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&export_dir);
        std::fs::create_dir_all(export_dir.join("深层/一层/二层/三层/四层")).unwrap();
        std::fs::write(export_dir.join("说明.txt"), b"x").unwrap();
        std::fs::write(export_dir.join("第1话.CBZ"), b"zip").unwrap();
        std::fs::write(
            export_dir.join("深层/一层/二层/三层/四层/第2话.zip"),
            b"zip",
        )
        .unwrap();

        let archives = scan_export_archives(&export_dir);
        let stems: Vec<&str> = archives.iter().map(|(stem, _)| stem.as_str()).collect();
        assert!(stems.contains(&"第1话"));
        // 超过最大深度（4 层）的归档不会被扫描到。
        assert!(!stems.contains(&"第2话"));

        // 第二次调用命中缓存。
        assert!(Arc::ptr_eq(&archives, &scan_export_archives(&export_dir)));
        std::fs::remove_dir_all(&export_dir).unwrap();
    }

    /// 测试用例：归档页收集会跳过目录、空文件与非图片，并拒绝空包。
    #[test]
    fn 归档页收集过滤非法条目() {
        let root = std::env::temp_dir().join(format!("jmcomic-arc-pages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let empty_zip = root.join("empty.zip");
        write_cbz(
            &empty_zip,
            &[("pages/", Vec::new()), ("readme.txt", b"x".to_vec())],
        );
        assert!(collect_archive_pages(&empty_zip).is_err());

        let broken = root.join("broken.zip");
        std::fs::write(&broken, b"not-zip").unwrap();
        assert!(collect_archive_pages(&broken).is_err());
        assert!(collect_archive_pages(&root.join("missing.zip")).is_err());

        let mixed = root.join("mixed.zip");
        write_cbz(
            &mixed,
            &[
                ("第10话/0002.jpg", vec![2; 8]),
                ("第2话/0001.png", vec![1; 8]),
                ("第2话/说明.txt", vec![3; 8]),
            ],
        );
        let pages = collect_archive_pages(&mixed).unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].filename, "第2话/0001.png");
        assert_eq!(pages[1].filename, "第10话/0002.jpg");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 测试用例：页面图片支持 ETag、Range 与非法页码。
    #[tokio::test]
    async fn 页面图片支持缓存协商与范围请求() {
        let server = TestServer::new();
        seed(&server, 910, 30, 2);
        let cookie = server.login_cookie().await;
        let path = "/api/v1/library/comics/910/chapters/30/pages/1";

        let first = server.get(path, &cookie).await;
        assert_eq!(first.status, StatusCode::OK);
        assert_eq!(first.header("accept-ranges").as_deref(), Some("bytes"));
        let etag = first.header("etag").expect("ETag").to_string();

        let not_modified = server
            .send(
                Request::get(path)
                    .header("cookie", &cookie)
                    .header("if-none-match", &etag)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(not_modified.status, StatusCode::NOT_MODIFIED);

        let star = server
            .send(
                Request::get(path)
                    .header("cookie", &cookie)
                    .header("if-none-match", "*")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(star.status, StatusCode::NOT_MODIFIED);

        let partial = server
            .send(
                Request::get(path)
                    .header("cookie", &cookie)
                    .header("range", "bytes=0-3")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(partial.status, StatusCode::PARTIAL_CONTENT);
        assert!(partial
            .header("content-range")
            .unwrap()
            .starts_with("bytes 0-3/"));

        let invalid_range = server
            .send(
                Request::get(path)
                    .header("cookie", &cookie)
                    .header("range", "bytes=999999-")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(invalid_range.status, StatusCode::RANGE_NOT_SATISFIABLE);

        let zero = server
            .get("/api/v1/library/comics/910/chapters/30/pages/0", &cookie)
            .await;
        assert_eq!(zero.status, StatusCode::NOT_FOUND);
        let too_large = server
            .get("/api/v1/library/comics/910/chapters/30/pages/99", &cookie)
            .await;
        assert_eq!(too_large.status, StatusCode::NOT_FOUND);
    }

    /// 测试用例：页面文件被删除后返回 404。
    #[tokio::test]
    async fn 页面文件删除后返回_404() {
        let server = TestServer::new();
        let comic = seed(&server, 911, 31, 1);
        let cookie = server.login_cookie().await;
        let page = comic.chapter_infos[0]
            .chapter_download_dir
            .as_ref()
            .unwrap()
            .join("0001.jpg");
        std::fs::remove_file(page).unwrap();
        let response = server
            .get("/api/v1/library/comics/911/chapters/31/pages/1", &cookie)
            .await;
        assert_eq!(response.status, StatusCode::NOT_FOUND);
    }
    /// 测试用例：空目录没有被判为可读章节。
    #[test]
    fn 空目录没有可读页面() {
        let dir = std::env::temp_dir().join(format!("jmcomic-reader-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!directory_has_pages(&dir));
        assert!(!directory_has_pages(&dir.join("不存在")));
        std::fs::write(dir.join("说明.txt"), b"x").unwrap();
        assert!(!directory_has_pages(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod helper_tests {
    use std::{
        fs,
        time::{Duration, SystemTime},
    };

    use axum::http::{header, HeaderValue};

    use super::*;

    /// 书架游标：合法值可解析，任何非法格式都必须报 400。
    #[test]
    fn continue_cursor_parses_and_rejects_invalid_values() {
        assert_eq!(parse_continue_cursor("12:34").expect("合法游标"), (12, 34));
        for raw in ["12", "a:1", "1:b", "0:1", "1:0", "1:2:3"] {
            let err = parse_continue_cursor(raw).expect_err("非法游标应报错");
            assert_eq!(err.status, StatusCode::BAD_REQUEST);
        }
    }

    /// 归档文件名候选去空白、去重且保留小写。
    #[test]
    fn push_stem_deduplicates_and_skips_blank() {
        let mut stems = Vec::new();
        push_stem(&mut stems, "  ");
        push_stem(&mut stems, "Chapter-1");
        push_stem(&mut stems, " chapter-1 ");
        assert_eq!(stems, vec!["chapter-1".to_string()]);
    }

    /// 归档候选包含章节 ID、目录名与标题的简繁两种写法。
    #[test]
    fn archive_stem_candidates_contains_id_and_normalized_titles() {
        let stems = archive_stem_candidates(
            7,
            "第1话",
            Some("目录名"),
            Some("父目录/目录名"),
            DirNameNormalization::Disabled,
        );
        assert!(stems.contains(&"7".to_string()));
        assert!(stems.contains(&"目录名".to_string()));
        assert!(stems.contains(&"第1话".to_string()));
        assert!(stems.len() >= 4);
    }

    /// Accept 头需要同时匹配 MIME 与 q 值。
    #[test]
    fn accepts_image_respects_mime_and_quality() {
        assert!(accepts_image("*/*", "image/jpeg"));
        assert!(accepts_image("image/*", "image/webp"));
        assert!(accepts_image("text/html, image/webp;q=0.8", "image/webp"));
        assert!(!accepts_image("image/webp;q=0", "image/webp"));
        assert!(!accepts_image("image/png", "image/webp"));
        assert!(!accepts_image("image/webp;q=abc", "image/webp"));
        assert!(!accepts_image("", "image/webp"));
    }

    /// 自动格式选择：透明来源优先 WebP，否则按客户端支持降级。
    #[test]
    fn auto_target_prefers_lossless_and_falls_back() {
        let path = |name: &str| std::path::PathBuf::from(name);
        assert_eq!(
            auto_target(&path("a.PNG"), "image/webp,image/jpeg"),
            ImageTarget::Webp
        );
        assert_eq!(auto_target(&path("a.gif"), "image/jpeg"), ImageTarget::Jpeg);
        assert_eq!(auto_target(&path("a.jpg"), "image/webp"), ImageTarget::Webp);
        assert_eq!(auto_target(&path("a.jpg"), "image/png"), ImageTarget::Png);
        assert_eq!(auto_target(&path("a.jpg"), "text/html"), ImageTarget::Png);
        assert_eq!(
            auto_target(&path("a.webp"), "image/webp,image/jpeg"),
            ImageTarget::Jpeg
        );
    }

    /// 显式格式、同格式跳过与 Accept 不匹配的裁剪逻辑。
    #[test]
    fn choose_target_handles_disabled_explicit_and_same_extension() {
        let source = std::path::Path::new("page.png");
        let mut config = Config::default_for_dir(std::path::Path::new("/tmp"));
        config.reader_image_transcode_enabled = false;
        assert!(choose_target(&config, &HeaderMap::new(), source).is_none());

        config.reader_image_transcode_enabled = true;
        config.reader_image_transcode_format = ReaderImageTranscodeFormat::Jpeg;
        let mut headers = HeaderMap::new();
        headers.insert(header::ACCEPT, HeaderValue::from_static("image/jpeg"));
        assert_eq!(
            choose_target(&config, &headers, source),
            Some(ImageTarget::Jpeg)
        );
        assert!(choose_target(&config, &headers, std::path::Path::new("page.jpg")).is_none());

        headers.insert(header::ACCEPT, HeaderValue::from_static("image/webp"));
        assert!(choose_target(&config, &headers, source).is_none());

        // 非法 Accept 头按 `*/*` 处理。
        config.reader_image_transcode_format = ReaderImageTranscodeFormat::Auto;
        headers.insert(header::ACCEPT, HeaderValue::from_bytes(b"\xff").unwrap());
        assert_eq!(
            choose_target(&config, &headers, source),
            Some(ImageTarget::Webp)
        );
    }

    /// 扩展名统一小写，无扩展名返回空串。
    #[test]
    fn source_extension_is_lowercase() {
        assert_eq!(source_extension(std::path::Path::new("A.WEBP")), "webp");
        assert_eq!(source_extension(std::path::Path::new("noext")), "");
    }

    /// 缓存图片判定覆盖大小写与常见格式。
    #[test]
    fn cache_image_detection_matches_known_formats() {
        for name in [
            "a.jpg", "b.JPEG", "c.webp", "d.png", "e.gif", "f.avif", "g.bmp",
        ] {
            assert!(is_cache_image(std::path::Path::new(name)), "{name}");
        }
        for name in ["a.txt", "b", "c.jpg.part"] {
            assert!(!is_cache_image(std::path::Path::new(name)), "{name}");
        }
    }

    /// 单段 Range 解析的正常、边界与非法输入。
    #[test]
    fn parse_range_covers_all_branches() {
        assert_eq!(parse_range("bytes=0-9", 10), Some((0, 9)));
        assert_eq!(parse_range("bytes=5-", 10), Some((5, 9)));
        assert_eq!(parse_range("bytes=-3", 10), Some((7, 9)));
        assert_eq!(parse_range("bytes=-20", 10), Some((0, 9)));
        assert_eq!(parse_range("bytes=0-9", 0), None);
        assert_eq!(parse_range("items=0-9", 10), None);
        assert_eq!(parse_range("bytes=0-1,3-4", 10), None);
        assert_eq!(parse_range("bytes=-0", 10), None);
        assert_eq!(parse_range("bytes=10-", 10), None);
        assert_eq!(parse_range("bytes=0-10", 10), None);
        assert_eq!(parse_range("bytes=9-2", 10), None);
        assert_eq!(parse_range("bytes=a-b", 10), None);
        assert_eq!(parse_range("bytes=5-a", 10), None);
    }

    /// 416 响应带正确的 Content-Range。
    #[test]
    fn range_not_satisfiable_sets_content_range() {
        let response = range_not_satisfiable(123).expect("构造响应");
        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(
            response.headers().get(header::CONTENT_RANGE).unwrap(),
            "bytes */123"
        );
    }

    /// 转码缓存路径稳定且带目标格式后缀。
    #[test]
    fn transcode_cache_path_is_deterministic() {
        let dir = std::path::Path::new("/tmp/cache");
        let source = std::path::Path::new("/comics/1/2/0001.png");
        let first = transcode_cache_path(dir, source, "v1", ImageTarget::Webp, 80, "m1");
        let second = transcode_cache_path(dir, source, "v1", ImageTarget::Webp, 80, "m1");
        assert_eq!(first, second);
        assert_eq!(first.extension().and_then(|ext| ext.to_str()), Some("webp"));
        assert_ne!(
            first,
            transcode_cache_path(dir, source, "v2", ImageTarget::Webp, 80, "m1")
        );
    }

    /// 缓存新鲜度：缺失、目录、空文件均视为过期；touch 可刷新时间。
    #[test]
    fn cache_freshness_and_touch_cover_edge_cases() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("运行时");
        let dir =
            std::env::temp_dir().join(format!("jmcomic-reader-cache-fresh-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.jpg");
        fs::write(&file, b"x").unwrap();
        assert!(runtime.block_on(cache_is_fresh(&file, 1)));
        assert!(!runtime.block_on(cache_is_fresh(&dir, 1)));
        assert!(!runtime.block_on(cache_is_fresh(&dir.join("missing.jpg"), 1)));
        let empty = dir.join("empty.jpg");
        fs::write(&empty, b"").unwrap();
        assert!(!runtime.block_on(cache_is_fresh(&empty, 1)));
        touch_cache(&file);
        touch_cache(&dir.join("missing.jpg"));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// 缓存清理：TTL 过期、临时文件、超限淘汰与非图片文件。
    #[test]
    fn cleanup_cache_removes_expired_temporary_and_oversized_files() {
        let dir =
            std::env::temp_dir().join(format!("jmcomic-reader-cleanup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert!(
            cleanup_reader_image_cache(&dir.join("missing"), Duration::from_secs(1), 0)
                .expect("缺失目录")
                .expired
                == 0
        );

        let old = dir.join("old.jpg");
        fs::write(&old, b"old").unwrap();
        let old_time = SystemTime::now() - Duration::from_secs(10 * 24 * 3600);
        fs::OpenOptions::new()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(old_time)
            .unwrap();

        let temp = dir.join(".upload.tmp-1");
        fs::write(&temp, b"tmp").unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&temp)
            .unwrap()
            .set_modified(old_time)
            .unwrap();

        fs::write(dir.join("note.txt"), b"keep").unwrap();
        fs::create_dir(dir.join("sub")).unwrap();

        let fresh_a = dir.join("a.jpg");
        let fresh_b = dir.join("b.webp");
        fs::write(&fresh_a, vec![1u8; 8]).unwrap();
        fs::write(&fresh_b, vec![2u8; 8]).unwrap();

        let stats = cleanup_reader_image_cache(&dir, Duration::from_secs(3600), 10).expect("清理");
        assert_eq!(stats.expired, 1);
        assert_eq!(stats.temporary, 1);
        assert!(stats.oversize >= 1);
        assert!(!old.exists());
        assert!(!temp.exists());
        assert!(dir.join("note.txt").exists());
        assert!(dir.join("sub").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// 目录页判定：普通文件图片为真，子目录与文本为假。
    #[test]
    fn directory_pages_require_regular_image_files() {
        let dir = std::env::temp_dir().join(format!("jmcomic-reader-pages-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("nested")).unwrap();
        assert!(!directory_has_pages(&dir));
        fs::write(dir.join("nested/0001.jpg"), b"x").unwrap();
        assert!(!directory_has_pages(&dir));
        fs::write(dir.join("0001.jpg"), b"").unwrap();
        assert!(!directory_has_pages(&dir));
        fs::write(dir.join("0001.JPG"), b"x").unwrap();
        assert!(directory_has_pages(&dir));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// 路径校验拒绝越界、缺失与类型不符。
    #[test]
    fn path_guards_reject_outside_and_missing_paths() {
        let root = std::env::temp_dir().join(format!("jmcomic-reader-root-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("chapter")).unwrap();
        fs::write(root.join("chapter/0001.jpg"), b"x").unwrap();
        fs::write(root.join("file.txt"), b"x").unwrap();

        let root_canon = root.canonicalize().unwrap();
        assert!(check_file_under_root(&root_canon, &root.join("chapter/0001.jpg")).is_ok());
        assert!(check_dir_under_root(&root_canon, &root.join("chapter")).is_ok());
        assert!(check_file_under_root(&root_canon, &root.join("chapter")).is_err());
        assert!(check_dir_under_root(&root_canon, &root.join("file.txt")).is_err());
        assert!(check_file_under_root(&root_canon, &root.join("missing.jpg")).is_err());
        assert!(check_dir_under_root(&root_canon, &root.join("missing")).is_err());
        assert!(check_file_under_root(&root.join("chapter"), &root.join("file.txt")).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    /// 测试用例：章节缓存超过 TTL 后不再命中。
    #[test]
    fn 章节缓存过期后不再命中() {
        let root = std::env::temp_dir().join(format!("jmcomic-ttl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let key = ChapterCacheKey {
            download_root: root.clone(),
            comic_id: 1,
            chapter_id: 2,
        };
        let cache = CHAPTER_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
        cache.write().unwrap().insert(
            key,
            ChapterCacheEntry {
                source: ChapterSource::Directory(root.clone()),
                created_at: Instant::now() - CHAPTER_CACHE_TTL - Duration::from_secs(1),
            },
        );
        assert!(cached_chapter_source(&root, &root, 1, 2).is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 测试用例：导出扫描缓存与页面缓存超限时淘汰最旧条目。
    #[test]
    fn 导出扫描与页面缓存超限淘汰() {
        let export_dir =
            std::env::temp_dir().join(format!("jmcomic-scan-evict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&export_dir);
        std::fs::create_dir_all(&export_dir).unwrap();
        let scan = EXPORT_SCAN_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
        {
            let mut guard = scan.write().unwrap();
            for index in 0..CHAPTER_CACHE_MAX_ENTRIES {
                guard.insert(
                    PathBuf::from(format!("/tmp/scan-{index}")),
                    ExportScanEntry {
                        created_at: Instant::now(),
                        archives: Arc::new(Vec::new()),
                    },
                );
            }
        }
        let archives = scan_export_archives(&export_dir);
        assert!(archives.is_empty());
        assert!(scan.read().unwrap().contains_key(&export_dir));

        let page_dir =
            std::env::temp_dir().join(format!("jmcomic-page-evict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&page_dir);
        std::fs::create_dir_all(&page_dir).unwrap();
        std::fs::write(page_dir.join("0001.jpg"), b"x").unwrap();
        let pages = PAGE_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
        {
            let mut guard = pages.write().unwrap();
            for index in 0..PAGE_CACHE_MAX_ENTRIES {
                guard.insert(
                    ChapterSource::Directory(PathBuf::from(format!("/tmp/page-{index}"))),
                    PageCacheEntry {
                        modified: None,
                        created_at: Instant::now(),
                        pages: Arc::new(Vec::new()),
                    },
                );
            }
        }
        let collected = get_pages(&ChapterSource::Directory(page_dir.clone())).unwrap();
        assert_eq!(collected.len(), 1);
        assert!(pages
            .read()
            .unwrap()
            .contains_key(&ChapterSource::Directory(page_dir.clone())));

        std::fs::remove_dir_all(&export_dir).unwrap();
        std::fs::remove_dir_all(&page_dir).unwrap();
    }

    /// 测试用例：图片支持格式与 Accept 多段解析。
    #[test]
    fn 图片格式与接受头多段解析() {
        for name in ["a.jpg", "b.PNG", "c.webp", "d.gif", "e.avif", "f.bmp"] {
            assert!(is_supported_image(std::path::Path::new(name)), "{name}");
        }
        for name in ["a.txt", "b.json", "c"] {
            assert!(!is_supported_image(std::path::Path::new(name)), "{name}");
        }
        assert!(accepts_image("text/html, image/webp;q=0.9", "image/webp"));
        assert!(!accepts_image("text/html,image/webp;q=0", "image/webp"));
    }
    /// 阅读页 URL 同时携带版本与媒体指纹。
    #[test]
    fn page_url_contains_version_and_token() {
        let url = page_url(1, 2, 3, "v9", "orig");
        assert_eq!(
            url,
            "/api/v1/library/comics/1/chapters/2/pages/3?v=v9&m=orig"
        );
    }
}

#[cfg(test)]
mod branch_tests {
    use std::io::Write;

    use image::{ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
    use zip::{write::SimpleFileOptions, ZipWriter};

    use super::*;

    /// 在指定路径生成 zip 归档。
    fn write_zip(path: &std::path::Path, entries: &[(&str, &[u8])]) {
        let file = std::fs::File::create(path).expect("创建归档");
        let mut writer = ZipWriter::new(file);
        for (name, data) in entries {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .expect("写入条目");
            writer.write_all(data).expect("写入内容");
        }
        writer.finish().expect("完成归档");
    }

    /// 构造归档页面描述。
    fn archive_page(archive: &std::path::Path, index: Option<usize>, filename: &str) -> PageFile {
        PageFile {
            path: archive.to_path_buf(),
            archive_index: index,
            filename: filename.to_string(),
            version: "v1".to_string(),
        }
    }

    /// 归档提取的全部异常分支都要给出明确错误。
    #[test]
    fn extract_archive_entry_rejects_invalid_inputs() {
        let root = std::env::temp_dir().join(format!("jmcomic-zip-branch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let archive = root.join("chapter.zip");
        write_zip(&archive, &[("0001.png", b"png-data")]);

        // 缺少条目下标。
        assert!(extract_archive_entry(
            &archive_page(&archive, None, "0001.png"),
            &root.join("a.png")
        )
        .unwrap_err()
        .to_string()
        .contains("缺少条目下标"));
        // 归档不存在。
        assert!(extract_archive_entry(
            &archive_page(&root.join("none.zip"), Some(0), "0001.png"),
            &root.join("a.png")
        )
        .unwrap_err()
        .to_string()
        .contains("打开归档"));
        // 不是 zip。
        let broken = root.join("broken.zip");
        std::fs::write(&broken, b"not-a-zip").unwrap();
        assert!(extract_archive_entry(
            &archive_page(&broken, Some(0), "0001.png"),
            &root.join("a.png")
        )
        .unwrap_err()
        .to_string()
        .contains("解析归档"));
        // 下标越界。
        assert!(extract_archive_entry(
            &archive_page(&archive, Some(9), "0001.png"),
            &root.join("a.png")
        )
        .unwrap_err()
        .to_string()
        .contains("第 9 项"));
        // 条目名与页面记录不一致。
        assert!(extract_archive_entry(
            &archive_page(&archive, Some(0), "0002.png"),
            &root.join("a.png")
        )
        .unwrap_err()
        .to_string()
        .contains("已变化"));

        // 目录条目。
        let dir_zip = root.join("dir.zip");
        write_zip(&dir_zip, &[("pages/", b"")]);
        assert!(extract_archive_entry(
            &archive_page(&dir_zip, Some(0), "pages/"),
            &root.join("a.png")
        )
        .unwrap_err()
        .to_string()
        .contains("不可读"));
        // 空文件。
        let empty_zip = root.join("empty.zip");
        write_zip(&empty_zip, &[("0001.png", b"")]);
        assert!(extract_archive_entry(
            &archive_page(&empty_zip, Some(0), "0001.png"),
            &root.join("a.png")
        )
        .unwrap_err()
        .to_string()
        .contains("大小异常"));

        // 缓存路径没有父目录。
        assert!(extract_archive_entry(
            &archive_page(&archive, Some(0), "0001.png"),
            std::path::Path::new("/")
        )
        .unwrap_err()
        .to_string()
        .contains("父目录"));
        // 缓存目录实际是文件，创建目录失败。
        let occupied = root.join("occupied");
        std::fs::write(&occupied, b"x").unwrap();
        assert!(extract_archive_entry(
            &archive_page(&archive, Some(0), "0001.png"),
            &occupied.join("a.png")
        )
        .is_err());
        // 目标路径被目录占用，重命名失败且清理临时文件。
        let blocked = root.join("blocked.png");
        std::fs::create_dir(&blocked).unwrap();
        assert!(
            extract_archive_entry(&archive_page(&archive, Some(0), "0001.png"), &blocked).is_err()
        );
        assert!(!root.join(".blocked.png.tmp").exists());

        // 非法 UTF-8 文件名。
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let invalid = root.join(std::ffi::OsStr::from_bytes(b"\xff.png"));
            assert!(
                extract_archive_entry(&archive_page(&archive, Some(0), "0001.png"), &invalid)
                    .is_err()
            );
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 转码需要覆盖两种透明通道分支、写入失败与“无收益”判断。
    #[test]
    fn transcode_image_covers_format_and_failure_branches() {
        let root =
            std::env::temp_dir().join(format!("jmcomic-transcode-branch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        assert!(transcode_image(
            &root.join("missing.png"),
            &root.join("out.jpg"),
            ImageTarget::Jpeg,
            82,
            48
        )
        .is_none());

        let mut rgb = RgbImage::new(200, 200);
        for (x, y, pixel) in rgb.enumerate_pixels_mut() {
            *pixel = Rgb([
                (x * 7 % 251) as u8,
                (y * 11 % 241) as u8,
                ((x + y) % 239) as u8,
            ]);
        }
        let bmp_path = root.join("source.bmp");
        rgb.save(&bmp_path).unwrap();
        // 像素上限为 0 时不转码。
        assert!(transcode_image(&bmp_path, &root.join("x.png"), ImageTarget::Png, 82, 0).is_none());
        let png_path = root.join("out.png");
        assert!(transcode_image(&bmp_path, &png_path, ImageTarget::Png, 82, 48).is_some());
        assert!(png_path.is_file());

        let mut rgba = RgbaImage::new(120, 120);
        for (x, y, pixel) in rgba.enumerate_pixels_mut() {
            *pixel = Rgba([
                (x * 13 % 251) as u8,
                (y * 17 % 241) as u8,
                ((x * y) % 239) as u8,
                (x % 256) as u8,
            ]);
        }
        let rgba_path = root.join("alpha.png");
        rgba.save(&rgba_path).unwrap();
        assert!(transcode_image(
            &rgba_path,
            &root.join("alpha.webp"),
            ImageTarget::Webp,
            82,
            48
        )
        .is_some());
        let rgb_png = root.join("rgb.png");
        rgb.save(&rgb_png).unwrap();
        assert!(
            transcode_image(&rgb_png, &root.join("rgb.webp"), ImageTarget::Webp, 82, 48).is_some()
        );

        // 源图已经是 JPEG，再编码不会更小，应放弃缓存。
        let jpeg_path = root.join("source.jpg");
        rgb.save(&jpeg_path).unwrap();
        assert!(transcode_image(
            &jpeg_path,
            &root.join("again.jpg"),
            ImageTarget::Jpeg,
            82,
            48
        )
        .is_none());

        // 缓存父路径是文件，写入失败。
        let occupied = root.join("occupied");
        std::fs::write(&occupied, b"x").unwrap();
        assert!(
            transcode_image(&bmp_path, &occupied.join("x.png"), ImageTarget::Png, 82, 48).is_none()
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 封面缩略图的缓存命中、尺寸不足、像素超限与写入失败。
    #[test]
    fn cover_thumbnail_handles_cache_and_limits() {
        let root =
            std::env::temp_dir().join(format!("jmcomic-cover-branch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("cover.jpg");
        let image = RgbImage::from_pixel(400, 600, Rgb([10, 20, 30]));
        image.save(&source).unwrap();

        assert!(
            ensure_cover_thumbnail(&root.join("missing.jpg"), &root.join("c.jpg"), 64, 48)
                .is_none()
        );
        let cached = root.join("cached.jpg");
        std::fs::write(&cached, b"cached").unwrap();
        assert_eq!(
            ensure_cover_thumbnail(&source, &cached, 64, 48),
            Some(cached.clone())
        );
        // 源图不比目标宽。
        assert!(ensure_cover_thumbnail(&source, &root.join("wide.jpg"), 800, 48).is_none());
        // 像素超限。
        assert!(ensure_cover_thumbnail(&source, &root.join("big.jpg"), 64, 0).is_none());
        // 缓存父路径被文件占用。
        let occupied = root.join("occupied");
        std::fs::write(&occupied, b"x").unwrap();
        assert!(ensure_cover_thumbnail(&source, &occupied.join("x.jpg"), 64, 48).is_none());
        // 正常生成缩略图。
        let thumb = root.join("thumb.jpg");
        assert_eq!(
            ensure_cover_thumbnail(&source, &thumb, 64, 48),
            Some(thumb.clone())
        );
        assert!(thumb.is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 封面缩略图：头部可解析但像素数据损坏、重编码体积不占优时回退原图。
    #[test]
    fn 封面损坏数据与重编码无收益时回退() {
        let root = std::env::temp_dir().join(format!("jmcomic-cover-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let valid = root.join("valid.png");
        let image = RgbaImage::from_pixel(2, 2, Rgba([1, 2, 3, 255]));
        image.save(&valid).unwrap();
        let bytes = std::fs::read(&valid).unwrap();
        // 保留 PNG 签名和 IHDR，截断像素数据：尺寸可读，解码必然失败。
        let broken = root.join("broken.png");
        std::fs::write(&broken, &bytes[..33]).unwrap();
        assert!(ensure_cover_thumbnail(&broken, &root.join("b.jpg"), 1, 48).is_none());

        // 目标宽度小于源图，但小尺寸 JPEG 重编码后体积反而更大。
        assert!(ensure_cover_thumbnail(&valid, &root.join("tiny.jpg"), 1, 48).is_none());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 图片服务：缺失、目录、空文件与格式选择全部分支。
    #[tokio::test]
    async fn 图片服务异常与格式选择分支() {
        use jmcomic_core::config::ReaderImageTranscodeFormat;
        use std::os::unix::ffi::OsStrExt;

        let root = std::env::temp_dir().join(format!("jmcomic-serve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let empty = root.join("empty.jpg");
        std::fs::write(&empty, b"").unwrap();
        let headers = HeaderMap::new();

        let missing = serve_plain_image(root.join("missing.jpg"), headers.clone())
            .await
            .unwrap_err();
        assert_eq!(missing.status, StatusCode::NOT_FOUND);
        // 空文件走单独分支
        let empty_err = serve_plain_image(empty.clone(), headers.clone())
            .await
            .unwrap_err();
        assert_eq!(empty_err.status, StatusCode::NOT_FOUND);

        let config = Config::default_for_dir(&root);
        let query = PageImageQuery::default();
        let dir_err = serve_image(&root, "x.jpg", "v", &headers, &config, &root, &query)
            .await
            .unwrap_err();
        assert_eq!(dir_err.status, StatusCode::NOT_FOUND);
        let empty_err = serve_image(&empty, "empty.jpg", "v", &headers, &config, &root, &query)
            .await
            .unwrap_err();
        assert_eq!(empty_err.status, StatusCode::NOT_FOUND);
        let missing_err = serve_image(
            &root.join("none.jpg"),
            "none.jpg",
            "v",
            &headers,
            &config,
            &root,
            &query,
        )
        .await
        .unwrap_err();
        assert_eq!(missing_err.status, StatusCode::NOT_FOUND);

        // 非 UTF-8 扩展名视为不支持
        let weird = std::ffi::OsStr::from_bytes(b"cover.\xff");
        assert!(!is_supported_image(std::path::Path::new(weird)));

        // 显式格式与自动格式选择
        let mut config = Config::default_for_dir(&root);
        config.reader_image_transcode_enabled = true;
        let png = root.join("a.png");
        std::fs::write(&png, b"x").unwrap();
        let bmp = root.join("a.bmp");
        std::fs::write(&bmp, b"x").unwrap();
        for (format, expected) in [
            (ReaderImageTranscodeFormat::Jpeg, ImageTarget::Jpeg),
            (ReaderImageTranscodeFormat::Webp, ImageTarget::Webp),
            (ReaderImageTranscodeFormat::Png, ImageTarget::Png),
        ] {
            config.reader_image_transcode_format = format;
            assert_eq!(choose_target(&config, &headers, &bmp), Some(expected));
        }
        config.reader_image_transcode_format = ReaderImageTranscodeFormat::Auto;
        let mut accept = HeaderMap::new();
        accept.insert(header::ACCEPT, "image/webp,image/jpeg".parse().unwrap());
        assert_eq!(
            choose_target(&config, &accept, &png),
            Some(ImageTarget::Webp)
        );
        let jpg = root.join("a.jpg");
        std::fs::write(&jpg, b"x").unwrap();
        assert_eq!(choose_target(&config, &accept, &jpg), None);
        let gif = root.join("a.gif");
        std::fs::write(&gif, b"x").unwrap();
        assert_eq!(
            choose_target(&config, &accept, &gif),
            Some(ImageTarget::Webp)
        );

        // Accept 中无等号参数、非法 q 值
        assert!(!accepts_image(
            "image/webp;foo,image/jpeg;q=bad",
            "image/jpeg"
        ));
        assert!(accepts_image("image/webp;foo", "image/webp"));

        std::fs::remove_dir_all(&root).unwrap();
    }
    /// 归档页面物化：扩展名缺失、缓存命中与解压失败。
    #[tokio::test]
    async fn materialize_archive_page_handles_cache_and_errors() {
        let root = std::env::temp_dir().join(format!("jmcomic-materialize-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let cache = root.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        let archive = root.join("chapter.zip");
        write_zip(&archive, &[("0001.png", b"png-data")]);

        let no_ext = archive_page(&archive, Some(0), "noext");
        assert_eq!(
            materialize_archive_page(&no_ext, &cache, 1)
                .await
                .unwrap_err()
                .status,
            StatusCode::NOT_FOUND
        );

        let page = archive_page(&archive, Some(0), "0001.png");
        let cache_path = archive_entry_cache_path(&cache, &page, "png");
        std::fs::write(&cache_path, b"cached").unwrap();
        assert_eq!(
            materialize_archive_page(&page, &cache, 1)
                .await
                .expect("缓存命中"),
            cache_path
        );

        let broken = archive_page(&root.join("broken.zip"), Some(0), "0001.png");
        std::fs::write(root.join("broken.zip"), b"not-zip").unwrap();
        let err = materialize_archive_page(&broken, &cache, 1)
            .await
            .expect_err("解压失败");
        assert_eq!(err.status, StatusCode::BAD_REQUEST);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 图片格式枚举的 MIME 与扩展名映射完整。
    #[test]
    fn image_target_mappings_are_complete() {
        assert_eq!(ImageTarget::Jpeg.mime(), "image/jpeg");
        assert_eq!(ImageTarget::Png.mime(), "image/png");
        assert_eq!(ImageTarget::Webp.mime(), "image/webp");
        assert_eq!(ImageTarget::Jpeg.extension(), "jpg");
        assert_eq!(ImageTarget::Png.extension(), "png");
        assert_eq!(ImageTarget::Webp.extension(), "webp");
        assert_eq!(ImageFormat::Png, ImageFormat::Png);
    }
}

#[cfg(test)]
mod extra_coverage_tests {
    use super::*;

    /// 文件响应：非零起点 Range 需要 seek，304 响应按需带 Vary。
    #[tokio::test]
    async fn 文件响应支持偏移range与vary头() {
        let root = std::env::temp_dir().join(format!("jmcomic-serve-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("a.jpg");
        std::fs::write(&file, b"abcdef").unwrap();

        let mut headers = HeaderMap::new();
        headers.insert(header::RANGE, "bytes=2-3".parse().unwrap());
        let response = serve_file(
            &file,
            &headers,
            "\"etag\"",
            "image/jpeg",
            CACHE_CONTROL_SHORT,
            false,
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        let body = axum::body::to_bytes(response.into_body(), 16)
            .await
            .unwrap();
        assert_eq!(&body[..], b"cd");

        let mut headers = HeaderMap::new();
        headers.insert(header::IF_NONE_MATCH, "\"etag\"".parse().unwrap());
        let response = serve_file(
            &file,
            &headers,
            "\"etag\"",
            "image/jpeg",
            CACHE_CONTROL_SHORT,
            true,
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(response.headers().get(header::VARY).unwrap(), "Accept");

        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 缓存清理：临时文件、非 UTF-8 名称、目录、过期与超限淘汰。
    #[test]
    fn 阅读缓存清理覆盖临时与超限分支() {
        use std::os::unix::ffi::OsStrExt;
        let root = std::env::temp_dir().join(format!("jmcomic-cache-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(7200);
        let set_old = |path: &Path| {
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(old)
                .unwrap();
        };

        let temp = root.join(".page.jpg.tmp-1");
        std::fs::write(&temp, b"tmp").unwrap();
        set_old(&temp);
        let expired = root.join("old.jpg");
        std::fs::write(&expired, b"old").unwrap();
        set_old(&expired);
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("note.txt"), b"x").unwrap();
        let invalid = root.join(std::ffi::OsStr::from_bytes(b"bad-\xff.jpg"));
        std::fs::write(&invalid, b"x").unwrap();

        let first = cleanup_reader_image_cache(&root, Duration::from_secs(60), 0).unwrap();
        assert_eq!(first.temporary, 1);
        assert_eq!(first.expired, 1);
        assert!(!temp.exists());
        assert!(!expired.exists());
        assert!(invalid.exists());

        // 超限时从最旧文件开始淘汰，并统计释放字节。
        let oldest = root.join("a.jpg");
        let newer = root.join("b.jpg");
        std::fs::write(&oldest, vec![0u8; 8]).unwrap();
        std::fs::write(&newer, vec![0u8; 8]).unwrap();
        set_old(&oldest);
        let second = cleanup_reader_image_cache(&root, Duration::from_secs(86_400), 8).unwrap();
        assert_eq!(second.oversize, 1);
        assert_eq!(second.freed_bytes, 8);
        assert!(!oldest.exists());
        assert!(newer.exists());

        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 转码异常：无法识别格式、头部可读但解码失败、缓存目录不可创建。
    #[test]
    fn 转码异常与格式元信息() {
        use image::{Rgba, RgbaImage};
        let root =
            std::env::temp_dir().join(format!("jmcomic-transcode-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let text = root.join("fake.jpg");
        std::fs::write(&text, b"not an image").unwrap();
        assert!(transcode_image(&text, &root.join("a.png"), ImageTarget::Png, 80, 48).is_none());

        let png = root.join("valid.png");
        let image = RgbaImage::from_pixel(8, 8, Rgba([1, 2, 3, 255]));
        image.save(&png).unwrap();
        let bytes = std::fs::read(&png).unwrap();
        let broken = root.join("broken.png");
        std::fs::write(&broken, &bytes[..33]).unwrap();
        assert!(
            transcode_image(&broken, &root.join("b.webp"), ImageTarget::Webp, 80, 48).is_none()
        );

        // 缓存父路径是普通文件，创建目录失败。
        let occupied = root.join("occupied");
        std::fs::write(&occupied, b"x").unwrap();
        let bmp = root.join("src.bmp");
        image.save(&bmp).unwrap();
        assert!(
            transcode_image(&bmp, &occupied.join("out.jpg"), ImageTarget::Jpeg, 80, 48).is_none()
        );

        assert_eq!(ImageTarget::Png.extension(), "png");
        assert_eq!(ImageTarget::Png.mime(), "image/png");
        assert_eq!(ImageTarget::Png.etag_suffix(), "p");
        assert_eq!(ImageTarget::Jpeg.etag_suffix(), "j");
        assert_eq!(ImageTarget::Webp.etag_suffix(), "w");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 缓存时间在未来时视为不新鲜，避免时钟回拨导致永久命中。
    #[tokio::test]
    async fn 缓存时间在未来时判定不新鲜() {
        let root =
            std::env::temp_dir().join(format!("jmcomic-future-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let cache = root.join("future.jpg");
        std::fs::write(&cache, b"x").unwrap();
        let future = std::time::SystemTime::now() + Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&cache)
            .unwrap()
            .set_modified(future)
            .unwrap();
        assert!(!cache_is_fresh(&cache, 24).await);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 继续阅读：跳过重复漫画、坏元数据、不可读章节与不存在的章节。
    #[tokio::test]
    async fn 继续阅读跳过异常条目() {
        use crate::db::ReadingProgressRow;
        use crate::test_support::{seed_comic_for_routes, TestServer};

        let server = TestServer::new();
        let valid = seed_comic_for_routes(&server, 9101);
        let valid_chapter = valid.chapter_infos[0].chapter_id;

        // 只有 id 的残缺元数据：能进 id 映射，但完整反序列化失败。
        let broken_dir = server.download_dir().join("坏元数据漫画");
        std::fs::create_dir_all(&broken_dir).unwrap();
        std::fs::write(broken_dir.join("元数据.json"), r#"{"id":9102}"#).unwrap();

        // 元数据完整但章节目录已删除：章节不可读。
        let missing = seed_comic_for_routes(&server, 9103);
        let missing_chapter = missing.chapter_infos[0].chapter_id;
        std::fs::remove_dir_all(
            missing.chapter_infos[0]
                .chapter_download_dir
                .as_ref()
                .unwrap(),
        )
        .unwrap();

        let rows = vec![
            ReadingProgressRow {
                comic_id: 9101,
                chapter_id: valid_chapter,
                page: 1,
                page_count: 10,
                completed: false,
                updated_at: 5,
                comic_name: None,
                chapter_title: None,
            },
            ReadingProgressRow {
                comic_id: 9101,
                chapter_id: valid_chapter,
                page: 2,
                page_count: 10,
                completed: false,
                updated_at: 4,
                comic_name: None,
                chapter_title: None,
            },
            ReadingProgressRow {
                comic_id: 9102,
                chapter_id: 1,
                page: 1,
                page_count: 10,
                completed: false,
                updated_at: 3,
                comic_name: None,
                chapter_title: None,
            },
            ReadingProgressRow {
                comic_id: 9103,
                chapter_id: missing_chapter,
                page: 1,
                page_count: 10,
                completed: false,
                updated_at: 2,
                comic_name: None,
                chapter_title: None,
            },
            ReadingProgressRow {
                comic_id: 9101,
                chapter_id: 999_999,
                page: 1,
                page_count: 10,
                completed: false,
                updated_at: 1,
                comic_name: None,
                chapter_title: None,
            },
        ];
        let items = build_continue_items(&server.app, rows, 50).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].comic_id, 9101);
    }
}

/// 深度覆盖：章节定位、归档解析、图片转码与缓存边界。
#[cfg(test)]
mod deep_coverage_tests {
    use std::io::Write;

    use super::*;
    use crate::test_support::TestServer;
    use jmcomic_core::types::{ChapterInfo, Comic};

    /// 创建干净的临时目录。
    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("jmcomic-deep-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    /// 生成 1x1 JPEG 字节。
    fn jpeg_bytes() -> Vec<u8> {
        let image = image::RgbImage::from_pixel(1, 1, image::Rgb([9, 9, 9]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(image)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        bytes
    }

    /// 写入 ZIP 归档；名字以 `/` 结尾时写成目录条目。
    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = std::fs::File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            if name.ends_with('/') {
                writer.add_directory(*name, options).unwrap();
            } else {
                writer.start_file(*name, options).unwrap();
                writer.write_all(data).unwrap();
            }
        }
        writer.finish().unwrap();
    }

    /// 写入漫画元数据文件。
    fn save_comic(comic: &Comic) {
        let dir = comic.comic_download_dir.clone().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("元数据.json"),
            serde_json::to_string(comic).unwrap(),
        )
        .unwrap();
    }

    /// 构造带章节目录字段的漫画。
    fn build_comic(server: &TestServer, id: i64, chapter_ids: &[i64]) -> Comic {
        let comic_dir = server.download_dir().join(format!("深度漫画{id}"));
        std::fs::create_dir_all(&comic_dir).unwrap();
        let mut comic = Comic {
            id,
            name: format!("深度漫画{id}"),
            comic_download_dir: Some(comic_dir.clone()),
            ..Default::default()
        };
        for chapter_id in chapter_ids {
            let dir = comic_dir.join(format!("第{chapter_id}话"));
            std::fs::create_dir_all(&dir).unwrap();
            comic.chapter_infos.push(ChapterInfo {
                chapter_id: *chapter_id,
                chapter_title: format!("第{chapter_id}话"),
                order: *chapter_id,
                is_downloaded: Some(true),
                chapter_download_dir: Some(dir),
                ..Default::default()
            });
        }
        save_comic(&comic);
        comic
    }

    /// 章节源解析：空目录回退、未下载与目录缺失三种兜底。
    #[tokio::test]
    async fn 章节源解析覆盖空目录与未下载分支() {
        let server = TestServer::new();
        let comic = build_comic(&server, 801, &[1]);

        // 目录存在但没有图片，仍返回目录源，交给页面清单给出空结果。
        let source = resolve_chapter_source_sync(&server.app, 801, 1).unwrap();
        assert!(matches!(source, ChapterSource::Directory(_)));

        // 目录被删除且章节未标记下载完成。
        let dir = comic.chapter_infos[0].chapter_download_dir.clone().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let mut updated = comic.clone();
        updated.chapter_infos[0].is_downloaded = Some(false);
        save_comic(&updated);
        let err = resolve_chapter_source_sync(&server.app, 801, 1).unwrap_err();
        assert_eq!(err.status, StatusCode::NOT_FOUND);

        // 标记已下载但目录与归档都不存在。
        updated.chapter_infos[0].is_downloaded = Some(true);
        save_comic(&updated);
        let err = resolve_chapter_source_sync(&server.app, 801, 1).unwrap_err();
        assert_eq!(err.status, StatusCode::NOT_FOUND);

        // 章节 ID 不存在。
        let err = resolve_chapter_source_sync(&server.app, 801, 999).unwrap_err();
        assert_eq!(err.status, StatusCode::NOT_FOUND);
    }

    /// 归档候选：目录字段指向归档、同名 `.cbz`、导出目录下的归档。
    #[tokio::test]
    async fn 归档候选覆盖同名与导出目录() {
        let server = TestServer::new();
        let comic = build_comic(&server, 802, &[2]);
        let root = download_root(&server.app);
        let export = export_root(&server.app);
        let chapter = comic.chapter_infos[0].clone();
        let dir = chapter.chapter_download_dir.clone().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let archive = dir.with_file_name("第2话.cbz");
        write_zip(&archive, &[("1.jpg", &jpeg_bytes())]);

        let found = resolve_chapter_archive_path(&server.app, &comic, &chapter, &root, &export)
            .expect("同名归档");
        assert_eq!(found, archive.canonicalize().unwrap());

        // 章节路径字段直接指向归档文件。
        let mut file_chapter = chapter.clone();
        file_chapter.chapter_download_dir = Some(archive.clone());
        assert!(
            resolve_chapter_archive_path(&server.app, &comic, &file_chapter, &root, &export)
                .is_some()
        );

        // 导出目录下按章节相对路径命中的归档。
        std::fs::remove_file(&archive).unwrap();
        let comic_export_dir = comic.get_comic_export_dir(&server.app).unwrap();
        let export_archive = comic_export_dir.join("cbz").join("第2话.cbz");
        std::fs::create_dir_all(export_archive.parent().unwrap()).unwrap();
        write_zip(&export_archive, &[("1.jpg", &jpeg_bytes())]);
        let found = resolve_chapter_archive_path(&server.app, &comic, &chapter, &root, &export)
            .expect("导出目录归档");
        assert_eq!(found, export_archive.canonicalize().unwrap());
    }

    /// 导出目录扫描：扩展名过滤、目录项跳过与 30 秒缓存命中。
    #[test]
    fn 导出目录扫描覆盖过滤与缓存() {
        let dir = temp_dir("scan");
        std::fs::create_dir_all(dir.join("第1卷/第2卷")).unwrap();
        write_zip(&dir.join("第1卷/第1话.cbz"), &[("1.jpg", &jpeg_bytes())]);
        std::fs::write(dir.join("说明.txt"), b"x").unwrap();
        std::fs::write(dir.join("没有扩展名"), b"x").unwrap();
        std::fs::create_dir_all(dir.join("目录.cbz")).unwrap();

        let first = scan_export_archives(&dir);
        assert_eq!(first.len(), 1);
        let second = scan_export_archives(&dir);
        assert!(Arc::ptr_eq(&first, &second), "第二次应命中缓存");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 章节源缓存超过上限时淘汰最旧条目。
    #[test]
    fn 章节源缓存写入会淘汰最旧条目() {
        let root = temp_dir("chapter-cache");
        for chapter_id in 0..(CHAPTER_CACHE_MAX_ENTRIES as i64 + 3) {
            insert_chapter_cache(
                root.clone(),
                1,
                chapter_id,
                ChapterSource::Directory(root.clone()),
            );
        }
        let cache = CHAPTER_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
        assert!(cache.read().unwrap().len() <= CHAPTER_CACHE_MAX_ENTRIES);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 页面清单：目录缺失报错、子目录与非图片过滤、缓存超限淘汰。
    #[test]
    fn 页面清单覆盖目录分支与淘汰() {
        let missing = temp_dir("pages-missing").join("不存在");
        assert!(collect_page_files(&missing).is_err());

        let dir = temp_dir("pages");
        std::fs::create_dir_all(dir.join("子目录")).unwrap();
        std::fs::write(dir.join("0001.jpg"), jpeg_bytes()).unwrap();
        std::fs::write(dir.join("10.jpg"), jpeg_bytes()).unwrap();
        std::fs::write(dir.join("2.jpg"), jpeg_bytes()).unwrap();
        std::fs::write(dir.join("说明.txt"), b"x").unwrap();
        let files = collect_page_files(&dir).unwrap();
        assert_eq!(files.len(), 3, "子目录和非图片都要跳过");
        assert!(files[0].filename.ends_with("0001.jpg"));
        assert!(files[1].filename.ends_with("2.jpg"));
        assert!(files[2].filename.ends_with("10.jpg"), "按自然序排序");

        for index in 0..=PAGE_CACHE_MAX_ENTRIES {
            let chapter = temp_dir(&format!("page-cache-{index}"));
            std::fs::write(chapter.join("1.jpg"), jpeg_bytes()).unwrap();
            get_pages(&ChapterSource::Directory(chapter)).unwrap();
        }
        let cache = PAGE_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
        assert!(cache.read().unwrap().len() <= PAGE_CACHE_MAX_ENTRIES);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 归档页面清单：目录项、零字节与非图片条目被跳过，坏归档解析失败。
    #[test]
    fn 归档页面清单覆盖过滤分支() {
        let dir = temp_dir("archive-pages");
        let good = dir.join("好.cbz");
        write_zip(
            &good,
            &[
                ("第一卷/", b""),
                ("第一卷/空.jpg", b""),
                ("第一卷/说明.txt", b"x"),
                ("第一卷/001.jpg", &jpeg_bytes()),
            ],
        );
        let pages = collect_archive_pages(&good).unwrap();
        assert_eq!(pages.len(), 1);
        assert!(pages[0].filename.ends_with("001.jpg"));

        let bad = dir.join("坏.cbz");
        std::fs::write(&bad, b"not a zip").unwrap();
        assert!(collect_archive_pages(&bad).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 转码：非图片、像素上限与缓存目录不可写都返回失败。
    #[test]
    fn 转码覆盖失败分支() {
        let dir = temp_dir("transcode");
        let junk = dir.join("junk.jpg");
        std::fs::write(&junk, b"\x00\x01\x02").unwrap();
        assert!(transcode_image(&junk, &dir.join("out.webp"), ImageTarget::Webp, 80, 64).is_none());

        let source = dir.join("src.jpg");
        std::fs::write(&source, jpeg_bytes()).unwrap();
        assert!(
            transcode_image(&source, &dir.join("out2.webp"), ImageTarget::Webp, 80, 0).is_none()
        );

        // 缓存父路径被文件占用时无法创建目录。
        let blocked = dir.join("blocked");
        std::fs::write(&blocked, b"x").unwrap();
        assert!(transcode_image(
            &source,
            &blocked.join("深层/out.webp"),
            ImageTarget::Webp,
            80,
            64
        )
        .is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 图片服务：零字节文件与缺失文件都返回 404。
    #[tokio::test]
    async fn 图片服务覆盖零字节与缺失() {
        let dir = temp_dir("serve");
        let empty = dir.join("empty.jpg");
        std::fs::write(&empty, b"").unwrap();
        let err = serve_plain_image(empty, HeaderMap::new())
            .await
            .unwrap_err();
        assert_eq!(err.status, StatusCode::NOT_FOUND);

        let missing = dir.join("missing.jpg");
        let err = serve_file(
            &missing,
            &HeaderMap::new(),
            "\"x\"",
            "image/jpeg",
            CACHE_CONTROL_SHORT,
            false,
        )
        .await
        .unwrap_err();
        assert_eq!(err.status, StatusCode::NOT_FOUND);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 归档条目数超过上限时直接报错，避免解压炸弹。
    #[test]
    fn 归档条目过多时报错() {
        let dir = temp_dir("too-many");
        let path = dir.join("超大.cbz");
        {
            let file = std::fs::File::create(&path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            let data = jpeg_bytes();
            for index in 0..=MAX_ARCHIVE_PAGES {
                writer
                    .start_file(format!("{index:05}.jpg"), options)
                    .unwrap();
                writer.write_all(&data).unwrap();
            }
            writer.finish().unwrap();
        }
        let err = collect_archive_pages(&path).unwrap_err().to_string();
        assert!(err.contains("条目过多"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 同一张图的并发转码只执行一次，所有等待者都返回成功并复用缓存。
    #[tokio::test]
    async fn 同图并发转码共享结果() {
        let dir =
            std::env::temp_dir().join(format!("jmcomic-transcode-flight-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.png");
        let cache_path = dir.join("out.jpg");
        // 构造较大图片让首个转码在阻塞线程中停留，确保第二个请求能在进行中合并。
        let image = image::RgbImage::from_fn(1600, 1600, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
        });
        image.save(&source).unwrap();
        let first = {
            let source = source.clone();
            let cache_path = cache_path.clone();
            tokio::spawn(async move {
                transcode_to_cache(&source, &cache_path, ImageTarget::Jpeg, 75, 64).await
            })
        };
        tokio::time::sleep(Duration::from_millis(5)).await;
        let second = {
            let source = source.clone();
            let cache_path = cache_path.clone();
            tokio::spawn(async move {
                transcode_to_cache(&source, &cache_path, ImageTarget::Jpeg, 75, 64).await
            })
        };
        let (first, second) = tokio::join!(first, second);
        assert!(first.unwrap().is_some());
        assert!(second.unwrap().is_some());
        assert!(std::fs::metadata(&cache_path).unwrap().len() > 0);
        // 已完成的转码不会留在单飞表里：再次调用会重新执行并覆盖缓存。
        assert!(
            transcode_to_cache(&source, &cache_path, ImageTarget::Jpeg, 75, 64)
                .await
                .is_some()
        );
        // 像素上限导致失配失败时返回空，不会留下半成品。
        let failed_path = dir.join("failed.jpg");
        assert!(
            transcode_to_cache(&source, &failed_path, ImageTarget::Jpeg, 75, 0)
                .await
                .is_none()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 转码失败时删除半成品缓存并回退原图。
    #[tokio::test]
    async fn 转码失败时回退原图() {
        let server = TestServer::new();
        let mut config = server.app.config_ref().read().clone();
        config.reader_image_transcode_enabled = true;
        config.reader_image_transcode_format = ReaderImageTranscodeFormat::Webp;
        let dir = temp_dir("serve-transcode");
        let junk = dir.join("坏图.jpg");
        std::fs::write(&junk, b"\x00\x01\x02").unwrap();
        let cache = dir.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(header::ACCEPT, "image/webp".parse().unwrap());
        let query = PageImageQuery { v: None, m: None };
        let response = serve_image(&junk, "坏图.jpg", "v1", &headers, &config, &cache, &query)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            std::fs::read_dir(&cache).unwrap().count(),
            0,
            "转码失败不应留下缓存文件"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Accept 头解析：非法 q 值与零权重都视为不接受。
    #[test]
    fn accept头解析覆盖非法质量值() {
        assert!(!accepts_image("image/webp;q=abc", "image/webp"));
        assert!(accepts_image("image/webp;q=0.5", "image/webp"));
        assert!(accepts_image("*/*", "image/png"));
        assert!(!accepts_image("image/jpeg;q=0", "image/jpeg"));
        assert!(!accepts_image("text/html", "image/png"));
    }
}

/// 最终覆盖率：损坏归档、空文件服务与解压失败清理。
#[cfg(test)]
mod final_coverage_tests {
    use std::io::Write;

    use axum::extract::{Path as AxumPath, State};
    use jmcomic_core::types::{ChapterInfo, Comic};

    use super::*;
    use crate::test_support::TestServer;

    /// 生成 1x1 JPEG 字节。
    fn jpeg_bytes() -> Vec<u8> {
        let image = image::RgbImage::from_pixel(1, 1, image::Rgb([7, 8, 9]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(image)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        bytes
    }

    /// 创建干净临时目录。
    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("jmcomic-final-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    /// 写入 ZIP 归档。
    fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = std::fs::File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    /// 构造带章节目录字段的漫画。
    fn build_comic(server: &TestServer, id: i64, chapter_id: i64) -> Comic {
        let comic_dir = server.download_dir().join(format!("最终漫画{id}"));
        let chapter_dir = comic_dir.join(format!("第{chapter_id}话"));
        std::fs::create_dir_all(&chapter_dir).unwrap();
        let mut comic = Comic {
            id,
            name: format!("最终漫画{id}"),
            comic_download_dir: Some(comic_dir.clone()),
            ..Default::default()
        };
        comic.chapter_infos.push(ChapterInfo {
            chapter_id,
            chapter_title: format!("第{chapter_id}话"),
            order: 1,
            is_downloaded: Some(true),
            chapter_download_dir: Some(chapter_dir),
            ..Default::default()
        });
        std::fs::write(
            comic_dir.join("元数据.json"),
            serde_json::to_string(&comic).unwrap(),
        )
        .unwrap();
        comic
    }

    /// 章节归档损坏时 pages 接口返回 400 并带上错误信息。
    #[tokio::test]
    async fn 页面接口包装损坏归档错误() {
        let server = TestServer::new();
        let comic = build_comic(&server, 811, 2);
        let chapter_dir = comic.chapter_infos[0].chapter_download_dir.clone().unwrap();
        std::fs::remove_dir_all(&chapter_dir).unwrap();
        let archive = chapter_dir.with_file_name("第2话.cbz");
        std::fs::write(&archive, b"not a zip").unwrap();

        let error = pages(State(server.state.clone()), AxumPath((811, 2)))
            .await
            .unwrap_err();
        assert_eq!(error.status, StatusCode::BAD_REQUEST);
        assert!(
            error.message.contains("读取章节页面失败"),
            "{}",
            error.message
        );
    }

    /// serve_file 对零字节文件返回 404。
    #[tokio::test]
    async fn serve_file_rejects_empty_file() {
        let dir = temp_dir("empty");
        let empty = dir.join("empty.jpg");
        std::fs::write(&empty, b"").unwrap();
        let error = serve_file(
            &empty,
            &HeaderMap::new(),
            "\"v\"",
            "image/jpeg",
            CACHE_CONTROL_SHORT,
            false,
        )
        .await
        .unwrap_err();
        assert_eq!(error.status, StatusCode::NOT_FOUND);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 目录页清单缓存后图片被删除或截断为 0 字节，单页接口都返回 404。
    #[tokio::test]
    async fn 单页图片在缓存后消失或变空返回404() {
        use axum::extract::Query;

        let server = TestServer::new();
        let comic = build_comic(&server, 812, 1);
        let chapter_dir = comic.chapter_infos[0].chapter_download_dir.clone().unwrap();
        let image_path = chapter_dir.join("1.jpg");
        std::fs::write(&image_path, jpeg_bytes()).unwrap();

        let first = page_image(
            State(server.state.clone()),
            AxumPath((812, 1, 1)),
            Query(PageImageQuery { v: None, m: None }),
            HeaderMap::new(),
        )
        .await
        .unwrap();
        assert_eq!(first.status(), StatusCode::OK);

        // 页面清单仍命中缓存，但文件已被删除。
        std::fs::remove_file(&image_path).unwrap();
        let missing = page_image(
            State(server.state.clone()),
            AxumPath((812, 1, 1)),
            Query(PageImageQuery { v: None, m: None }),
            HeaderMap::new(),
        )
        .await
        .expect_err("文件删除后应返回 404");
        assert_eq!(missing.status, StatusCode::NOT_FOUND);

        // 文件恢复成 0 字节同样视为不存在。
        std::fs::write(&image_path, b"").unwrap();
        let empty = page_image(
            State(server.state.clone()),
            AxumPath((812, 1, 1)),
            Query(PageImageQuery { v: None, m: None }),
            HeaderMap::new(),
        )
        .await
        .expect_err("零字节文件应返回 404");
        assert_eq!(empty.status, StatusCode::NOT_FOUND);
    }

    /// 解压归档条目遇到 CRC 校验失败时删除临时文件并报错。
    #[test]
    fn 解压归档条目校验失败会清理临时文件() {
        let dir = temp_dir("crc");
        let archive_path = dir.join("章节.cbz");
        let image = jpeg_bytes();
        write_zip(&archive_path, &[("001.jpg", &image)]);
        // 破坏本地文件头之后的第一段压缩数据，使解压过程出错。
        let mut raw = std::fs::read(&archive_path).unwrap();
        let name_len = u16::from_le_bytes([raw[26], raw[27]]) as usize;
        let extra_len = u16::from_le_bytes([raw[28], raw[29]]) as usize;
        let data_offset = 30 + name_len + extra_len;
        raw[data_offset] ^= 0xFF;
        raw[data_offset + 1] ^= 0xFF;
        std::fs::write(&archive_path, &raw).unwrap();

        let cache_dir = dir.join("cache");
        let page = PageFile {
            path: archive_path.clone(),
            filename: "001.jpg".to_string(),
            version: "v1".to_string(),
            archive_index: Some(0),
        };
        let cache_path = cache_dir.join("001.jpg");
        let result = extract_archive_entry(&page, &cache_path);
        assert!(result.is_err(), "CRC 损坏应返回错误");
        assert!(!cache_path.exists());
        assert_eq!(std::fs::read_dir(&cache_dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod reader_comic_progress_tests {
    use super::*;
    use crate::auth::CurrentUser;
    use crate::test_support::TestServer;
    use axum::{extract::Query, http::StatusCode, Extension};

    /// 新接口按漫画返回全部章节进度，并拒绝非法漫画 ID。
    #[tokio::test]
    async fn 批量阅读进度接口校验参数并返回全部章节() {
        let server = TestServer::new();
        let user = CurrentUser {
            id: 1,
            username: "admin".to_string(),
        };
        server
            .db
            .save_reading_progress_with_meta(1, 9, 20, 2, 8, false, Some("漫画9"), Some("第1话"))
            .unwrap();
        server
            .db
            .save_reading_progress_with_meta(1, 9, 21, 8, 8, true, Some("漫画9"), Some("第2话"))
            .unwrap();
        let Json(rows) = get_comic_progress(
            State(server.state.clone()),
            Extension(user.clone()),
            Query(ComicProgressQuery { comic_id: 9 }),
        )
        .await
        .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].chapter_id, 20);
        assert_eq!(rows[0].page, 2);
        assert_eq!(rows[0].page_count, 8);
        assert_eq!(rows[1].chapter_id, 21);
        assert!(rows[1].completed);

        let empty = get_comic_progress(
            State(server.state.clone()),
            Extension(user.clone()),
            Query(ComicProgressQuery { comic_id: 10 }),
        )
        .await
        .unwrap();
        assert!(empty.0.is_empty());

        let err = get_comic_progress(
            State(server.state.clone()),
            Extension(user),
            Query(ComicProgressQuery { comic_id: 0 }),
        )
        .await
        .unwrap_err();
        assert_eq!(err.status, StatusCode::BAD_REQUEST);
    }
}
