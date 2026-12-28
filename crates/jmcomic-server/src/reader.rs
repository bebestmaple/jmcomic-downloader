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

mod archive;
mod image_service;
mod progress;
use archive::*;
pub(crate) use archive::{
    download_root, export_root, inspect_archive_pages, resolve_chapter_archive_path,
};
use image_service::*;
pub use image_service::{cleanup_reader_image_cache, ReaderCacheCleanupStats};
#[cfg(test)]
use progress::*;
pub use progress::{
    continue_reading, get_comic_progress, get_progress, save_progress, ComicProgressQuery,
    ContinueQuery, ContinueReadingItem, ContinueReadingPage, ProgressQuery,
    ReadingProgressResponse, SaveProgressRequest,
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

/// 读取章节内的图片时，章节元数据只用来定位目录；具体页码由目录内文件名顺序决定。
#[cfg(test)]
mod tests;

#[cfg(test)]
mod handler_tests;

#[cfg(test)]
mod extra_tests;

#[cfg(test)]
mod helper_tests;

#[cfg(test)]
mod branch_tests;

#[cfg(test)]
mod extra_coverage_tests;

/// 深度覆盖：章节定位、归档解析、图片转码与缓存边界。
#[cfg(test)]
mod deep_coverage_tests;

/// 最终覆盖率：损坏归档、空文件服务与解压失败清理。
#[cfg(test)]
mod final_coverage_tests;

#[cfg(test)]
mod reader_comic_progress_tests;
