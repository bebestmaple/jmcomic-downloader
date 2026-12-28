//! 在线阅读：从上游拉取章节图片清单并在同源接口还原分块图片，边看边保存到下载目录。

use std::{
    collections::HashMap,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, RwLock},
    time::{Duration, Instant},
};

use axum::{
    body::Body,
    extract::{Path as AxumPath, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use bytes::Bytes;
use eyre::{eyre, WrapErr};
use image::{ImageFormat, RgbImage};
use jmcomic_core::{
    chapter_media::{fetch_chapter_image_specs, restore_image_rgb, ChapterImageSpec},
    chapter_storage::{ensure_comic_cover, finalize_chapter_directory, ChapterFinalizePolicy},
    events::{Event as CoreEvent, OnlineChapterFinalizedEvent},
    types::{ChapterInfo, Comic},
};
use sha2::{Digest, Sha256};
use tokio::sync::{watch, Semaphore};
use tokio_util::io::ReaderStream;

use crate::{
    error::{ApiResult, AppError},
    reader::{
        PageImageQuery, PageInfo, PageList, PageSourceKind, CACHE_CONTROL_IMMUTABLE,
        CACHE_CONTROL_SHORT,
    },
    state::ServerState,
};

/// 在线阅读章节清单缓存时间。章节图片地址和打散参数变化很少，适当延长可减少站点请求。
const ONLINE_CHAPTER_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
/// 在线阅读章节清单最多缓存的章节数，避免长时间运行后占用过多内存。
const ONLINE_CHAPTER_CACHE_MAX_ENTRIES: usize = 64;
/// 同时向上游拉取在线图片的最大请求数，防止预取瞬间打满低配设备或拖垮站点。
const ONLINE_IMAGE_MAX_CONCURRENCY: usize = 4;
/// 在线图片版本前缀；修改图片还原或响应策略时提升。
const ONLINE_PAGE_VERSION_PREFIX: &str = "on1";
/// 在线阅读磁盘命中时的流式响应缓冲；避免整页图片先读入内存再发送。
const ONLINE_IMAGE_STREAM_BUFFER: usize = 64 * 1024;
/// 在线阅读暂存目录前缀；读完整章后原子替换为正式章节目录，未读完时不会被库存识别为已下载。
pub(crate) const ONLINE_READING_STAGING_PREFIX: &str = ".在线阅读中-";
/// 未下载漫画在书架续读时使用的兜底封面地址（与前端章节页兜底封面一致）。
const ONLINE_COVER_BASE: &str = "https://cdn-msp2.jmapiproxy2.cc/media/albums";

/// 在线章节的图片清单，以及边看边保存到下载目录所需的本地路径。
#[derive(Debug)]
pub struct OnlineChapter {
    /// 按显示顺序排列的图片规格。
    specs: Vec<ChapterImageSpec>,
    /// 目标下载目录信息；上游漫画详情获取失败时为空，此时仍可在线阅读但不落盘。
    target: Option<Arc<OnlineChapterTarget>>,
}

/// 在线章节保存到下载目录所需的信息。
#[derive(Debug)]
struct OnlineChapterTarget {
    /// 带下载目录字段的漫画元数据，用于章节读完后写入 `元数据.json`。
    comic: Arc<Comic>,
    /// 当前章节元数据，用于章节读完后写入 `章节元数据.json`。
    chapter_info: ChapterInfo,
    /// 正式章节目录；整章页面齐全后从暂存目录原子移入。
    chapter_download_dir: PathBuf,
    /// 边看边保存的隐藏暂存目录，未读完整章时不会被库存扫描识别。
    staging_dir: PathBuf,
    /// 本章总页数，用于判断是否已全部保存。
    page_count: usize,
}

struct OnlineChapterCacheEntry {
    chapter: Arc<OnlineChapter>,
    created_at: Instant,
}

/// 在线阅读章节清单缓存，带 TTL、容量上限和全局单飞加载。
///
/// 同一章节的并发预取只会触发一次上游章节信息和打散模板请求。
pub struct OnlineChapterCache {
    ttl: Duration,
    max_entries: usize,
    entries: RwLock<HashMap<i64, OnlineChapterCacheEntry>>,
    load_lock: tokio::sync::Mutex<()>,
}

impl Default for OnlineChapterCache {
    /// 使用默认 TTL 与容量创建缓存。
    fn default() -> Self {
        Self::new(ONLINE_CHAPTER_CACHE_TTL, ONLINE_CHAPTER_CACHE_MAX_ENTRIES)
    }
}

impl OnlineChapterCache {
    /// 创建指定 TTL 与容量的缓存；TTL 为 0 时每次都会重新拉取。
    pub fn new(ttl: Duration, max_entries: usize) -> Self {
        Self {
            ttl,
            max_entries: max_entries.max(1),
            entries: RwLock::new(HashMap::new()),
            load_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// 清空全部缓存条目。
    pub fn clear(&self) {
        self.entries
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    /// 读取仍在有效期内的章节；过期条目按未命中处理。
    fn get(&self, chapter_id: i64) -> Option<Arc<OnlineChapter>> {
        let entries = self
            .entries
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = entries.get(&chapter_id)?;
        if entry.created_at.elapsed() < self.ttl {
            Some(Arc::clone(&entry.chapter))
        } else {
            None
        }
    }

    /// 写入章节缓存，超过容量上限时淘汰最早加载的条目。
    fn insert(&self, chapter_id: i64, chapter: Arc<OnlineChapter>) {
        let mut entries = self
            .entries
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if entries.len() >= self.max_entries && !entries.contains_key(&chapter_id) {
            if let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, entry)| entry.created_at)
                .map(|(key, _)| *key)
            {
                entries.remove(&oldest);
            }
        }
        entries.insert(
            chapter_id,
            OnlineChapterCacheEntry {
                chapter,
                created_at: Instant::now(),
            },
        );
    }

    /// 命中缓存时直接返回，否则在单飞锁内加载并写入缓存。
    pub async fn get_or_load<F, Fut>(
        &self,
        chapter_id: i64,
        loader: F,
    ) -> eyre::Result<Arc<OnlineChapter>>
    where
        F: FnOnce() -> Fut + Send,
        Fut: std::future::Future<Output = eyre::Result<OnlineChapter>> + Send,
    {
        if let Some(cached) = self.get(chapter_id) {
            return Ok(cached);
        }
        // 在线章节清单很小，但预取会并发请求同一章节；全局单飞同时保护站点不被重复请求。
        let _guard = self.load_lock.lock().await;
        if let Some(cached) = self.get(chapter_id) {
            return Ok(cached);
        }
        let chapter = Arc::new(loader().await?);
        self.insert(chapter_id, Arc::clone(&chapter));
        Ok(chapter)
    }
}

/// 已还原的在线图片及其响应格式。
#[derive(Debug)]
struct OnlineImage {
    bytes: Bytes,
    format: ImageFormat,
}

type OnlineImageResult = Result<Arc<OnlineImage>, String>;

/// 同一张在线图片的并发请求单飞表。
///
/// 只保存正在进行的请求，不缓存已完成的图片；完成的页面会写入下载目录，
/// 后续相同页面的请求直接从磁盘读取。
pub struct OnlineImageFlights {
    flights: Mutex<HashMap<String, watch::Receiver<Option<OnlineImageResult>>>>,
}

impl Default for OnlineImageFlights {
    /// 创建空的单飞表。
    fn default() -> Self {
        Self::new()
    }
}

impl OnlineImageFlights {
    /// 创建空的单飞表。
    pub fn new() -> Self {
        Self {
            flights: Mutex::new(HashMap::new()),
        }
    }

    /// 移除指定单飞条目。
    fn remove_flight(&self, key: &str) {
        self.flights
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(key);
    }

    /// 同一版本的图片请求只有一个回源，其余请求等待并复用本次加载结果。
    async fn get_or_load<F, Fut>(&self, key: &str, loader: F) -> eyre::Result<Arc<OnlineImage>>
    where
        F: FnOnce() -> Fut + Send,
        Fut: std::future::Future<Output = eyre::Result<OnlineImage>> + Send,
    {
        enum Role {
            Leader(watch::Sender<Option<OnlineImageResult>>),
            Follower(watch::Receiver<Option<OnlineImageResult>>),
        }
        let role = {
            let mut flights = self
                .flights
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(receiver) = flights.get(key) {
                Role::Follower(receiver.clone())
            } else {
                let (sender, receiver) = watch::channel(None);
                flights.insert(key.to_string(), receiver);
                Role::Leader(sender)
            }
        };
        match role {
            Role::Leader(sender) => self.lead_flight(key, sender, loader).await,
            Role::Follower(mut receiver) => loop {
                if let Some(result) = receiver.borrow().clone() {
                    return result.map_err(|message| eyre!(message));
                }
                if receiver.changed().await.is_err() {
                    return Err(eyre!("在线图片加载已取消"));
                }
            },
        }
    }

    /// 执行单飞领队请求，完成或取消时通知等待者并清理单飞条目。
    async fn lead_flight<F, Fut>(
        &self,
        key: &str,
        sender: watch::Sender<Option<OnlineImageResult>>,
        loader: F,
    ) -> eyre::Result<Arc<OnlineImage>>
    where
        F: FnOnce() -> Fut + Send,
        Fut: std::future::Future<Output = eyre::Result<OnlineImage>> + Send,
    {
        struct FlightGuard<'a> {
            flights: &'a OnlineImageFlights,
            key: String,
            sender: watch::Sender<Option<OnlineImageResult>>,
            completed: bool,
        }
        impl Drop for FlightGuard<'_> {
            fn drop(&mut self) {
                if !self.completed {
                    let _ = self
                        .sender
                        .send(Some(Err("在线图片加载已取消".to_string())));
                    self.flights.remove_flight(&self.key);
                }
            }
        }
        let mut guard = FlightGuard {
            flights: self,
            key: key.to_string(),
            sender,
            completed: false,
        };
        let outcome: OnlineImageResult = match loader().await {
            Ok(image) => Ok(Arc::new(image)),
            Err(err) => Err(err.to_string()),
        };
        guard.completed = true;
        let _ = guard.sender.send(Some(outcome.clone()));
        self.remove_flight(key);
        outcome.map_err(|message| eyre!(message))
    }
}

/// 在线图片拉取并发限制器。
static ONLINE_IMAGE_LIMITER: OnceLock<Semaphore> = OnceLock::new();

/// 返回在线图片拉取信号量。
fn online_image_limiter() -> &'static Semaphore {
    ONLINE_IMAGE_LIMITER.get_or_init(|| Semaphore::new(ONLINE_IMAGE_MAX_CONCURRENCY))
}

/// 计算整章暂存目录使用的短指纹，章节图片清单变化时不会误复用旧暂存目录。
fn online_chapter_fingerprint(chapter_id: i64, specs: &[ChapterImageSpec]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(ONLINE_PAGE_VERSION_PREFIX.as_bytes());
    hasher.update([0]);
    hasher.update(chapter_id.to_le_bytes());
    for spec in specs {
        hasher.update([0]);
        hasher.update(spec.url.as_bytes());
        hasher.update([0]);
        hasher.update(spec.filename.as_bytes());
        hasher.update([0]);
        hasher.update(spec.block_num.to_le_bytes());
    }
    let digest = hasher.finalize();
    URL_SAFE_NO_PAD.encode(&digest[..6])
}

/// 根据已拉取的漫画详情构造当前章节的下载目标路径。
fn build_online_chapter_target(
    app: &jmcomic_core::AppHandle,
    mut comic: Comic,
    chapter_id: i64,
    specs: &[ChapterImageSpec],
) -> Option<OnlineChapterTarget> {
    comic.update_download_dir_fields_by_fmt(app).ok()?;
    let chapter_info = comic
        .chapter_infos
        .iter()
        .find(|chapter| chapter.chapter_id == chapter_id)
        .cloned()?;
    let chapter_download_dir = chapter_info.chapter_download_dir.clone()?;
    let chapter_dir_name = chapter_download_dir
        .file_name()?
        .to_string_lossy()
        .to_string();
    let parent = chapter_download_dir.parent()?;
    let fingerprint = online_chapter_fingerprint(chapter_id, specs);
    let staging_dir = parent.join(format!(
        "{ONLINE_READING_STAGING_PREFIX}{chapter_dir_name}-{fingerprint}"
    ));
    Some(OnlineChapterTarget {
        comic: Arc::new(comic),
        chapter_info,
        chapter_download_dir,
        staging_dir,
        page_count: specs.len(),
    })
}

/// 加载指定章节的在线清单，失败时统一返回业务错误。
///
/// 同时获取漫画详情以计算下载目录；漫画详情失败只跳过落盘，不影响在线阅读。
async fn load_online_chapter(
    state: &ServerState,
    comic_id: i64,
    chapter_id: i64,
) -> ApiResult<Arc<OnlineChapter>> {
    let client = state.app.jm_client_ref().clone();
    let app = state.app.clone();
    state
        .online_reader_cache
        .get_or_load(chapter_id, || async move {
            let (specs_result, comic_result) = tokio::join!(
                fetch_chapter_image_specs(&client, chapter_id),
                client.get_comic(comic_id)
            );
            let specs = specs_result?;
            let target = match comic_result {
                Ok(resp) => match Comic::from_comic_resp_data(&app, resp) {
                    Ok(comic) => build_online_chapter_target(&app, comic, chapter_id, &specs)
                        .map(Arc::new),
                    Err(err) => {
                        tracing::warn!(error = ?err, chapter_id, "解析在线漫画详情失败，跳过保存");
                        None
                    }
                },
                Err(err) => {
                    tracing::warn!(error = ?err, comic_id, chapter_id, "获取在线漫画详情失败，跳过保存");
                    None
                }
            };
            Ok(OnlineChapter { specs, target })
        })
        .await
        .map_err(|err| AppError::from_eyre("获取在线章节失败", err))
}

/// 校验在线阅读接口的漫画与章节 ID。
fn validate_online_ids(comic_id: i64, chapter_id: i64) -> ApiResult<()> {
    if comic_id <= 0 || chapter_id <= 0 {
        return Err(AppError::bad_request("漫画或章节 ID 无效"));
    }
    Ok(())
}

/// 返回在线图片格式对应的保存扩展名；仅支持浏览器可显示且在线阅读会产出的格式。
fn online_image_extension(format: ImageFormat) -> Option<&'static str> {
    match format {
        ImageFormat::Jpeg => Some("jpg"),
        ImageFormat::Png => Some("png"),
        ImageFormat::WebP => Some("webp"),
        ImageFormat::Gif => Some("gif"),
        _ => None,
    }
}

/// 按扩展名还原在线图片格式。
fn online_image_format_from_extension(extension: &str) -> Option<ImageFormat> {
    match extension.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "png" => Some(ImageFormat::Png),
        "webp" => Some(ImageFormat::WebP),
        "gif" => Some(ImageFormat::Gif),
        _ => None,
    }
}

/// 在章节目录或暂存目录中查找已保存的指定页图片，忽略空文件。
fn find_online_page_file(dir: &Path, page: i64) -> Option<(PathBuf, ImageFormat)> {
    if page <= 0 {
        return None;
    }
    let stem = format!("{page:04}");
    for extension in ["jpg", "png", "webp", "gif"] {
        let path = dir.join(format!("{stem}.{extension}"));
        if std::fs::metadata(&path).is_ok_and(|metadata| metadata.len() > 0) {
            return Some((path, online_image_format_from_extension(extension)?));
        }
    }
    None
}

/// 原子写入单页在线图片到暂存目录，先写 `.part` 再重命名，避免中断留下残图。
async fn write_online_page_file(
    dir: &Path,
    page: i64,
    format: ImageFormat,
    bytes: &[u8],
) -> eyre::Result<()> {
    let extension = online_image_extension(format).ok_or_else(|| eyre!("不支持的在线图片格式"))?;
    tokio::fs::create_dir_all(dir)
        .await
        .wrap_err(format!("创建在线阅读暂存目录`{}`失败", dir.display()))?;
    let file_name = format!("{page:04}.{extension}");
    let path = dir.join(&file_name);
    let temp_path = dir.join(format!("{file_name}.part"));
    tokio::fs::write(&temp_path, bytes)
        .await
        .wrap_err(format!("写入在线图片`{}`失败", temp_path.display()))?;
    if let Err(err) = tokio::fs::rename(&temp_path, &path).await {
        let _ = tokio::fs::remove_file(&temp_path).await;
        return Err(err).wrap_err(format!(
            "将在线图片`{}`重命名为`{}`失败",
            temp_path.display(),
            path.display()
        ));
    }
    Ok(())
}

/// 判断章节目录中是否已保存全部页面（每页都有非空图片）。
fn online_chapter_pages_complete(dir: &Path, page_count: usize) -> bool {
    page_count > 0
        && (1..=page_count).all(|page| {
            i64::try_from(page)
                .ok()
                .and_then(|page| find_online_page_file(dir, page))
                .is_some()
        })
}

/// 判断暂存目录与正式章节目录合计是否已凑齐全部页面，用于兼容正式目录仅有残缺页的情况。
fn online_chapter_pages_available(
    staging_dir: &Path,
    chapter_dir: &Path,
    page_count: usize,
) -> bool {
    page_count > 0
        && (1..=page_count).all(|page| {
            let Ok(page) = i64::try_from(page) else {
                return false; // coverage-exclude: 页码来自 vec 长度，平台 usize 转 i64 不会失败
            };
            find_online_page_file(staging_dir, page).is_some()
                || find_online_page_file(chapter_dir, page).is_some()
        })
}

/// 把已保存完整页面的暂存目录原子替换为正式章节目录，并补齐封面与刷新缓存。
async fn finalize_online_chapter(
    state: &ServerState,
    target: &OnlineChapterTarget,
) -> eyre::Result<()> {
    let finalized = finalize_chapter_directory(
        &state.app,
        &target.comic,
        &target.chapter_info,
        &target.staging_dir,
        ChapterFinalizePolicy::PreserveExistingPages(target.page_count),
    )
    .await?;
    if !finalized {
        return Ok(());
    }
    if let Err(err) = ensure_comic_cover(&state.app, &target.comic).await {
        tracing::warn!(error = ?err, comic_id = target.comic.id, "保存在线阅读漫画封面失败");
    }
    state.inventory_cache.invalidate();
    state.storage_cache.invalidate();
    // 前端收到事件后同步当前漫画详情、列表下载状态与库存/书架；无订阅者时发送失败可忽略。
    let _ = OnlineChapterFinalizedEvent::Finalized {
        comic_id: target.comic.id,
        chapter_id: target.chapter_info.chapter_id,
    }
    .emit(&state.app);
    Ok(())
}

/// 保存在线页面到暂存目录，整章齐全后自动转为正式已下载章节。
async fn persist_online_page(
    state: &ServerState,
    target: &OnlineChapterTarget,
    page: i64,
    image: &OnlineImage,
) -> eyre::Result<()> {
    write_online_page_file(&target.staging_dir, page, image.format, &image.bytes).await?;
    let staging_complete = online_chapter_pages_complete(&target.staging_dir, target.page_count);
    if staging_complete
        || online_chapter_pages_available(
            &target.staging_dir,
            &target.chapter_download_dir,
            target.page_count,
        )
    {
        finalize_online_chapter(state, target).await?;
    }
    Ok(())
}

/// 写入在线图片响应头，复用内存响应与磁盘流式响应。
fn insert_online_image_headers(
    response: &mut Response,
    content_length: u64,
    format: ImageFormat,
    etag: &str,
    cache_control: &'static str,
) -> ApiResult<()> {
    let response_headers = response.headers_mut();
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(format.to_mime_type()).map_err(AppError::internal)?,
    );
    response_headers.insert(header::CONTENT_LENGTH, HeaderValue::from(content_length));
    response_headers.insert(
        header::ETAG,
        HeaderValue::from_str(etag).map_err(AppError::internal)?,
    );
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    response_headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("inline"),
    );
    Ok(())
}

/// 构造在线图片响应，复用磁盘命中与上游加载两条路径的响应头。
fn online_image_response(
    bytes: Bytes,
    format: ImageFormat,
    etag: &str,
    cache_control: &'static str,
) -> ApiResult<Response> {
    let bytes_len = bytes.len() as u64;
    let mut response = Response::new(Body::from(bytes));
    insert_online_image_headers(&mut response, bytes_len, format, etag, cache_control)?;
    Ok(response)
}

/// 磁盘命中时按固定缓冲流式返回图片；文件缺失、为空或打开失败时返回 `None` 交给上游路径。
async fn online_disk_image_response(
    path: &Path,
    format: ImageFormat,
    etag: &str,
    cache_control: &'static str,
) -> ApiResult<Option<Response>> {
    let Ok(metadata) = tokio::fs::metadata(path).await else {
        return Ok(None);
    };
    if !metadata.is_file() || metadata.len() == 0 {
        return Ok(None);
    }
    let Ok(file) = tokio::fs::File::open(path).await else {
        return Ok(None); // coverage-exclude: 文件元数据获取后打开失败的 IO 竞态分支
    };
    let stream = ReaderStream::with_capacity(file, ONLINE_IMAGE_STREAM_BUFFER);
    let mut response = Response::new(Body::from_stream(stream));
    insert_online_image_headers(&mut response, metadata.len(), format, etag, cache_control)?;
    Ok(Some(response))
}

/// 在线章节页面清单。
pub async fn pages(
    State(state): State<ServerState>,
    AxumPath((comic_id, chapter_id)): AxumPath<(i64, i64)>,
) -> ApiResult<axum::Json<PageList>> {
    validate_online_ids(comic_id, chapter_id)?;
    let chapter = load_online_chapter(&state, comic_id, chapter_id).await?;
    let pages = chapter
        .specs
        .iter()
        .enumerate()
        .map(|(index, spec)| {
            let page = index as i64 + 1;
            PageInfo {
                page,
                url: online_page_url(
                    comic_id,
                    chapter_id,
                    page,
                    &online_page_version(chapter_id, page, spec),
                ),
            }
        })
        .collect::<Vec<_>>();
    Ok(axum::Json(PageList {
        page_count: pages.len() as i64,
        pages,
        source: PageSourceKind::Online,
    }))
}

/// 在线单页图片：优先读取已保存到下载目录的页面，否则代取上游图片、还原并边读边保存。
pub async fn page_image(
    State(state): State<ServerState>,
    AxumPath((comic_id, chapter_id, page)): AxumPath<(i64, i64, i64)>,
    Query(query): Query<PageImageQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    validate_online_ids(comic_id, chapter_id)?;
    if page <= 0 {
        return Err(AppError::not_found("页码不存在"));
    }
    let chapter = load_online_chapter(&state, comic_id, chapter_id).await?;
    let index = usize::try_from(page - 1).map_err(|_| AppError::not_found("页码不存在"))?;
    let spec = chapter
        .specs
        .get(index)
        .cloned()
        .ok_or_else(|| AppError::not_found("页码不存在"))?;
    let version = online_page_version(chapter_id, page, &spec);
    let etag = format!("\"{version}-o\"");
    let cache_control = if query.v.as_deref() == Some(version.as_str()) {
        CACHE_CONTROL_IMMUTABLE
    } else {
        CACHE_CONTROL_SHORT
    };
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
            HeaderValue::from_static(cache_control),
        );
        return Ok(response);
    }

    let disk_file = chapter.target.as_ref().and_then(|target| {
        find_online_page_file(&target.chapter_download_dir, page)
            .or_else(|| find_online_page_file(&target.staging_dir, page))
    });
    if let Some((path, format)) = disk_file {
        if let Some(response) =
            online_disk_image_response(&path, format, &etag, cache_control).await?
        {
            return Ok(response);
        }
    }

    let client = state.app.jm_client_ref().clone();
    let target = chapter.target.clone();
    let save_state = state.clone();
    let image = state
        .online_image_flights
        .get_or_load(&version, || async move {
            let _permit = online_image_limiter()
                .acquire()
                .await
                .map_err(|_| eyre!("在线图片并发控制已关闭"))?; // coverage-exclude: 全局信号量不会关闭
            let (data, format) = client
                .get_img_data_and_format(&spec.url)
                .await
                .map_err(|err| eyre!("{err:#}"))?;
            let image = if format == ImageFormat::Gif || spec.block_num == 0 {
                OnlineImage {
                    bytes: Bytes::from(data.to_vec()),
                    format,
                }
            } else {
                let transcode_permit = crate::reader::transcode_limiter()
                    .acquire()
                    .await
                    .map_err(|_| eyre!("图片转码并发控制已关闭"))?; // coverage-exclude: 全局信号量不会关闭
                let block_num = spec.block_num;
                let bytes = tokio::task::spawn_blocking(move || {
                    let _permit = transcode_permit;
                    restore_and_encode_online_image(data, format, block_num)
                })
                .await
                .map_err(|err| eyre!("还原在线图片任务失败: {err}"))?
                .map_err(|err| eyre!("还原在线图片失败: {err}"))?;
                OnlineImage {
                    bytes: Bytes::from(bytes),
                    format,
                }
            };
            if let Some(target) = target.as_ref() {
                if let Err(err) = persist_online_page(&save_state, target, page, &image).await {
                    tracing::warn!(error = ?err, chapter_id, page, "保存在线阅读页面失败");
                }
            }
            Ok(image)
        })
        .await
        .map_err(|err| AppError::from_eyre("获取在线图片失败", err))?;

    online_image_response(image.bytes.clone(), image.format, &etag, cache_control)
}

/// 生成在线页面 URL。
fn online_page_url(comic_id: i64, chapter_id: i64, page: i64, version: &str) -> String {
    format!("/api/v1/online/comics/{comic_id}/chapters/{chapter_id}/pages/{page}?v={version}")
}

/// 计算在线页面版本号，包含章节、页码、文件名与分块数，内容变化时浏览器缓存会失效。
fn online_page_version(chapter_id: i64, page: i64, spec: &ChapterImageSpec) -> String {
    let mut hasher = Sha256::new();
    hasher.update(ONLINE_PAGE_VERSION_PREFIX.as_bytes());
    hasher.update([0]);
    hasher.update(chapter_id.to_le_bytes());
    hasher.update([0]);
    hasher.update(page.to_le_bytes());
    hasher.update([0]);
    hasher.update(spec.url.as_bytes());
    hasher.update([0]);
    hasher.update(spec.filename.as_bytes());
    hasher.update([0]);
    hasher.update(spec.block_num.to_le_bytes());
    let digest = hasher.finalize();
    format!(
        "{ONLINE_PAGE_VERSION_PREFIX}-{}",
        URL_SAFE_NO_PAD.encode(&digest[..9])
    )
}

/// 解码、还原并按源格式重新编码在线图片。
fn restore_and_encode_online_image(
    data: Bytes,
    format: ImageFormat,
    block_num: u32,
) -> eyre::Result<Vec<u8>> {
    let image = restore_image_rgb(&data, format, block_num)?;
    encode_restored_image(image, format)
}

/// 把还原后的 RGB 图像编码回源格式。
fn encode_restored_image(image: RgbImage, format: ImageFormat) -> eyre::Result<Vec<u8>> {
    let mut output = Vec::new();
    match format {
        ImageFormat::Jpeg => image
            .write_to(&mut Cursor::new(&mut output), ImageFormat::Jpeg)
            .wrap_err("编码在线 JPEG 图片失败")?,
        ImageFormat::WebP => image
            .write_to(&mut Cursor::new(&mut output), ImageFormat::WebP)
            .wrap_err("编码在线 WebP 图片失败")?,
        ImageFormat::Png => image
            .write_to(&mut Cursor::new(&mut output), ImageFormat::Png)
            .wrap_err("编码在线 PNG 图片失败")?,
        other => return Err(eyre!("暂不支持还原该图片格式: {other:?}")),
    };
    Ok(output)
}

/// 返回未下载漫画的续读封面地址。
pub fn online_cover_url(comic_id: i64) -> String {
    format!("{ONLINE_COVER_BASE}/{comic_id}_3x4.jpg")
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    use image::{Rgb, RgbImage};
    use tokio::sync::Notify;

    use super::*;

    /// 构造一份不含真实上游依赖的章节清单。
    fn chapter(tag: &str) -> OnlineChapter {
        OnlineChapter {
            specs: vec![ChapterImageSpec {
                url: format!("https://img.test/{tag}.webp"),
                filename: format!("{tag}.webp"),
                block_num: 0,
            }],
            target: None,
        }
    }

    /// 缓存命中、过期、容量淘汰与清空行为。
    #[tokio::test]
    async fn cache_handles_ttl_eviction_and_clear() {
        let cache = OnlineChapterCache::new(Duration::from_secs(60), 1);
        let loaded = cache
            .get_or_load(1, || async { Ok(chapter("1")) })
            .await
            .expect("首次加载");
        assert_eq!(loaded.specs[0].filename, "1.webp");
        let cached = cache
            .get_or_load(1, || async { panic!("命中缓存时不应重新加载") })
            .await
            .expect("命中缓存");
        assert!(Arc::ptr_eq(&loaded, &cached));

        // 容量为 1 时加载第二章会淘汰第一章。
        cache
            .get_or_load(2, || async { Ok(chapter("2")) })
            .await
            .expect("加载第二章");
        assert!(cache.get(1).is_none());
        assert!(cache.get(2).is_some());

        cache.clear();
        assert!(cache.get(2).is_none());

        let zero_ttl = OnlineChapterCache::new(Duration::ZERO, 4);
        zero_ttl
            .get_or_load(3, || async { Ok(chapter("3")) })
            .await
            .expect("TTL 为零也能加载");
        assert!(zero_ttl.get(3).is_none());
    }

    /// 同一章节并发加载只触发一次上游请求，失败结果不会写入缓存。
    #[tokio::test]
    async fn cache_single_flights_concurrent_loads() {
        let cache = Arc::new(OnlineChapterCache::new(Duration::from_secs(60), 4));
        let count = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Notify::new());
        let started = Arc::new(Notify::new());

        let first = {
            let cache = Arc::clone(&cache);
            let count = Arc::clone(&count);
            let gate = Arc::clone(&gate);
            let started = Arc::clone(&started);
            tokio::spawn(async move {
                cache
                    .get_or_load(7, || async move {
                        count.fetch_add(1, Ordering::SeqCst);
                        started.notify_one();
                        gate.notified().await;
                        Ok(chapter("7"))
                    })
                    .await
            })
        };
        started.notified().await;
        let second = {
            let cache = Arc::clone(&cache);
            let count = Arc::clone(&count);
            tokio::spawn(async move {
                cache
                    .get_or_load(7, || async move {
                        count.fetch_add(1, Ordering::SeqCst);
                        Ok(chapter("7"))
                    })
                    .await
            })
        };
        gate.notify_one();
        let first = first.await.expect("等待首个任务").expect("首个任务成功");
        let second = second
            .await
            .expect("等待第二个任务")
            .expect("第二个任务成功");
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(Arc::ptr_eq(&first, &second));

        let failure = cache
            .get_or_load(9, || async { Err(eyre!("上游失败")) })
            .await
            .expect_err("加载失败应透传");
        assert!(failure.to_string().contains("上游失败"));
        assert!(cache.get(9).is_none());
    }

    /// 缓存锁中毒后仍能继续读写，不让单次 panic 永久拖垮在线阅读。
    #[test]
    fn cache_recovers_from_poisoned_lock() {
        let cache = OnlineChapterCache::new(Duration::from_secs(60), 4);
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = cache.entries.write().expect("获取写锁");
            panic!("模拟持有缓存锁时 panic");
        }));
        assert!(poisoned.is_err());
        assert!(cache.get(1).is_none());
        cache.insert(1, Arc::new(chapter("1")));
        assert!(cache.get(1).is_some());
        cache.clear();
        assert!(cache.get(1).is_none());
    }

    /// 版本号对章节、页码、文件名和分块数敏感。
    #[test]
    fn page_version_changes_with_inputs() {
        let spec = ChapterImageSpec {
            url: "https://img.test/1.webp".to_string(),
            filename: "1.webp".to_string(),
            block_num: 0,
        };
        let base = online_page_version(1, 1, &spec);
        assert!(base.starts_with(ONLINE_PAGE_VERSION_PREFIX));
        assert_eq!(base, online_page_version(1, 1, &spec));
        assert_ne!(base, online_page_version(1, 2, &spec));
        let mut moved = spec.clone();
        moved.block_num = 2;
        assert_ne!(base, online_page_version(1, 1, &moved));
        assert_eq!(
            online_page_url(9, 8, 3, "on1-x"),
            "/api/v1/online/comics/9/chapters/8/pages/3?v=on1-x"
        );
        assert_eq!(
            online_cover_url(5),
            format!("{ONLINE_COVER_BASE}/5_3x4.jpg")
        );
        // 整章暂存指纹对章节 ID 和图片清单敏感，相同清单保持稳定。
        let specs = vec![spec.clone()];
        let fingerprint = online_chapter_fingerprint(1, &specs);
        assert_eq!(fingerprint, online_chapter_fingerprint(1, &specs));
        assert_ne!(fingerprint, online_chapter_fingerprint(2, &specs));
        let changed = vec![ChapterImageSpec {
            block_num: 2,
            ..spec
        }];
        assert_ne!(fingerprint, online_chapter_fingerprint(1, &changed));
    }

    /// 还原编码覆盖 PNG/JPEG/WebP 及不支持的格式。
    #[test]
    fn encode_restored_image_handles_supported_formats() {
        let mut source = RgbImage::new(2, 4);
        for (x, y, pixel) in source.enumerate_pixels_mut() {
            *pixel = Rgb([x as u8, y as u8, 9]);
        }
        let mut png = Vec::new();
        source
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .expect("编码源图");
        let restored_png = restore_and_encode_online_image(Bytes::from(png), ImageFormat::Png, 2)
            .expect("还原 PNG");
        assert_eq!(
            image::guess_format(&restored_png).unwrap(),
            ImageFormat::Png
        );

        let mut jpeg = Vec::new();
        source
            .write_to(&mut Cursor::new(&mut jpeg), ImageFormat::Jpeg)
            .expect("编码 JPEG");
        let restored_jpeg =
            restore_and_encode_online_image(Bytes::from(jpeg), ImageFormat::Jpeg, 0)
                .expect("还原 JPEG");
        assert_eq!(
            image::guess_format(&restored_jpeg).unwrap(),
            ImageFormat::Jpeg
        );

        let webp = encode_restored_image(source.clone(), ImageFormat::WebP).expect("编码 WebP");
        assert_eq!(image::guess_format(&webp).unwrap(), ImageFormat::WebP);
        assert!(encode_restored_image(source, ImageFormat::Bmp).is_err());
    }

    /// 构造指定字节内容的在线图片测试对象。
    fn cached_image(bytes: &'static [u8]) -> OnlineImage {
        OnlineImage {
            bytes: Bytes::from_static(bytes),
            format: ImageFormat::Png,
        }
    }

    /// 同一图片并发请求只回源一次，完成后不常驻内存，失败与取消后会清理单飞状态。
    #[tokio::test]
    async fn image_flights_single_flight_without_retaining_finished_images() {
        let flights = Arc::new(OnlineImageFlights::new());
        let count = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Notify::new());
        let started = Arc::new(Notify::new());

        let first = {
            let flights = Arc::clone(&flights);
            let count = Arc::clone(&count);
            let gate = Arc::clone(&gate);
            let started = Arc::clone(&started);
            tokio::spawn(async move {
                flights
                    .get_or_load("same", || async move {
                        count.fetch_add(1, Ordering::SeqCst);
                        started.notify_one();
                        gate.notified().await;
                        Ok(cached_image(b"abcd"))
                    })
                    .await
            })
        };
        started.notified().await;
        let second = {
            let flights = Arc::clone(&flights);
            let count = Arc::clone(&count);
            tokio::spawn(async move {
                flights
                    .get_or_load("same", || async move {
                        count.fetch_add(1, Ordering::SeqCst);
                        Err(eyre!("不应重复回源"))
                    })
                    .await
            })
        };
        tokio::task::yield_now().await;
        gate.notify_one();
        let first = first.await.expect("等待首个请求").expect("首个请求成功");
        let second = second
            .await
            .expect("等待第二个请求")
            .expect("第二个请求复用结果");
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(count.load(Ordering::SeqCst), 1);

        // 已完成的图片不会留在内存中，下一次请求会重新执行加载器（由磁盘缓存负责命中）。
        let again = flights
            .get_or_load("same", || {
                let count = Arc::clone(&count);
                async move {
                    count.fetch_add(1, Ordering::SeqCst);
                    Ok(cached_image(b"next"))
                }
            })
            .await
            .expect("再次加载");
        assert_eq!(again.bytes.as_ref(), b"next");
        assert_eq!(count.load(Ordering::SeqCst), 2);

        let failure = flights
            .get_or_load("bad", || async { Err(eyre!("上游失败")) })
            .await
            .expect_err("加载失败应透传");
        assert!(failure.to_string().contains("上游失败"));
        let recovered = flights
            .get_or_load("bad", || async { Ok(cached_image(b"ok")) })
            .await
            .expect("失败后仍可重试");
        assert_eq!(recovered.bytes.as_ref(), b"ok");

        // 领队请求被取消时应唤醒等待者并移除单飞条目，后续仍可重新发起。
        let cancelled = tokio::time::timeout(
            Duration::from_millis(10),
            flights.get_or_load("slow", || async {
                std::future::pending::<()>().await;
                Ok(cached_image(b"slow"))
            }),
        )
        .await;
        assert!(cancelled.is_err());
        let retried = flights
            .get_or_load("slow", || async { Ok(cached_image(b"slow")) })
            .await
            .expect("取消后可重试");
        assert_eq!(retried.bytes.as_ref(), b"slow");
    }

    /// 单页图片原子保存、查找、格式识别、完整页判断及失败清理。
    #[tokio::test]
    async fn online_page_files_save_find_and_validate_completion() {
        let dir = std::env::temp_dir().join(format!(
            "jmcomic-online-pages-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        assert!(find_online_page_file(&dir, 1).is_none());
        assert!(!online_chapter_pages_complete(&dir, 0));
        assert!(!online_chapter_pages_complete(&dir, 1));
        assert!(!online_chapter_pages_available(&dir, &dir, 0));
        assert!(!online_chapter_pages_available(&dir, &dir, 1));

        write_online_page_file(&dir, 1, ImageFormat::Png, b"page-one")
            .await
            .expect("保存第一页");
        let (path, format) = find_online_page_file(&dir, 1).expect("应找到第一页");
        assert_eq!(format, ImageFormat::Png);
        assert_eq!(std::fs::read(&path).unwrap(), b"page-one");
        assert!(find_online_page_file(&dir, 0).is_none());
        assert!(!online_chapter_pages_complete(&dir, 2));
        assert!(online_chapter_pages_complete(&dir, 1));
        assert!(online_chapter_pages_available(&dir, &dir, 1));
        assert!(!online_chapter_pages_available(&dir, &dir, 2));

        // 空文件不算已保存，避免中断留下的残图被当作完整页面。
        std::fs::write(dir.join("0002.jpg"), b"").unwrap();
        assert!(find_online_page_file(&dir, 2).is_none());
        write_online_page_file(&dir, 2, ImageFormat::Jpeg, b"page-two")
            .await
            .expect("保存第二页");
        assert!(online_chapter_pages_complete(&dir, 2));
        assert!(!online_chapter_pages_complete(&dir, 3));
        let partial = std::env::temp_dir().join(format!(
            "jmcomic-online-partial-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&partial).unwrap();
        std::fs::write(partial.join("0001.png"), b"partial-one").unwrap();
        std::fs::write(partial.join("0003.gif"), b"partial-three").unwrap();
        assert!(online_chapter_pages_available(&dir, &partial, 3));
        assert!(!online_chapter_pages_available(&dir, &partial, 4));
        let _ = std::fs::remove_dir_all(&partial);

        // 磁盘命中响应按流式 Body 返回完整页面内容与缓存头。
        let stream_response =
            online_disk_image_response(&path, ImageFormat::Png, "\"etag-1\"", CACHE_CONTROL_SHORT)
                .await
                .expect("构造磁盘响应")
                .expect("非空页面应命中");
        assert_eq!(
            stream_response
                .headers()
                .get(header::CONTENT_LENGTH)
                .and_then(|value| value.to_str().ok()),
            Some("8")
        );
        assert_eq!(
            stream_response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("image/png")
        );
        let body = axum::body::to_bytes(stream_response.into_body(), usize::MAX)
            .await
            .expect("读取流式响应");
        assert_eq!(body.as_ref(), b"page-one");

        let empty_path = dir.join("9999.png");
        std::fs::write(&empty_path, b"").unwrap();
        assert!(online_disk_image_response(
            &empty_path,
            ImageFormat::Png,
            "\"empty\"",
            CACHE_CONTROL_SHORT
        )
        .await
        .expect("空文件不应报错")
        .is_none());
        assert!(online_disk_image_response(
            &dir.join("missing.png"),
            ImageFormat::Png,
            "\"missing\"",
            CACHE_CONTROL_SHORT
        )
        .await
        .expect("缺失文件不应报错")
        .is_none());

        // 其余在线阅读可产出的格式及扩展名识别。
        for (extension, format) in [
            ("jpg", ImageFormat::Jpeg),
            ("jpeg", ImageFormat::Jpeg),
            ("png", ImageFormat::Png),
            ("webp", ImageFormat::WebP),
            ("gif", ImageFormat::Gif),
        ] {
            assert_eq!(online_image_format_from_extension(extension), Some(format));
        }
        assert!(online_image_format_from_extension("bmp").is_none());
        assert_eq!(online_image_extension(ImageFormat::WebP), Some("webp"));
        assert_eq!(online_image_extension(ImageFormat::Gif), Some("gif"));
        assert!(online_image_extension(ImageFormat::Bmp).is_none());

        // 不支持保存的图片格式直接报错。
        let unsupported = write_online_page_file(&dir, 3, ImageFormat::Bmp, b"bad").await;
        assert!(unsupported.is_err());

        // 目标路径被同名目录占用时重命名失败，应清理 `.part` 临时文件并返回错误。
        let blocked = std::env::temp_dir().join(format!(
            "jmcomic-online-blocked-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(blocked.join("0001.png")).unwrap();
        let failed = write_online_page_file(&blocked, 1, ImageFormat::Png, b"blocked").await;
        assert!(failed.is_err());
        assert!(!blocked.join("0001.png.part").exists());

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&blocked);
    }
}
