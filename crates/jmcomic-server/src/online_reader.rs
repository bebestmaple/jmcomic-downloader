//! 在线阅读：从上游拉取章节图片清单并在同源接口还原分块图片，边看边保存到下载目录。

use std::{
    io::Cursor,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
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
use tokio::sync::Semaphore;
use tokio_util::io::ReaderStream;

use crate::{
    error::{ApiResult, AppError},
    reader::{
        PageImageQuery, PageInfo, PageList, PageSourceKind, CACHE_CONTROL_IMMUTABLE,
        CACHE_CONTROL_SHORT,
    },
    state::ServerState,
};

mod cache;

pub use cache::{OnlineChapterCache, OnlineComicCache};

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

/// 已还原的在线图片及其响应格式。
#[derive(Debug)]
struct OnlineImage {
    bytes: Bytes,
    format: ImageFormat,
}

/// 同一张在线图片的并发请求单飞表。
///
/// 只保存正在进行的请求，不缓存已完成的图片；完成的页面会写入下载目录，
/// 后续相同页面的请求直接从磁盘读取。
pub struct OnlineImageFlights {
    inner: crate::flight::SingleFlight<OnlineImage>,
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
            inner: crate::flight::SingleFlight::new("在线图片加载已取消"),
        }
    }

    /// 同一版本的图片请求只有一个回源，其余请求等待并复用本次加载结果。
    async fn get_or_load<F, Fut>(&self, key: &str, loader: F) -> eyre::Result<Arc<OnlineImage>>
    where
        F: FnOnce() -> Fut + Send,
        Fut: std::future::Future<Output = eyre::Result<OnlineImage>> + Send,
    {
        self.inner.get_or_load(key, loader).await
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
    comic: &Comic,
    chapter_id: i64,
    specs: &[ChapterImageSpec],
) -> Option<OnlineChapterTarget> {
    let mut comic = comic.clone();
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

/// 获取并缓存漫画详情；失败时返回 `None`，只跳过在线阅读落盘。
async fn load_online_comic(state: &ServerState, comic_id: i64) -> Option<Arc<Comic>> {
    let client = state.app.jm_client_ref().clone();
    let app = state.app.clone();
    let result = state
        .online_comic_cache
        .get_or_load(comic_id, || async move {
            let resp = client
                .get_comic(comic_id)
                .await
                .wrap_err("获取在线漫画详情失败")?;
            Comic::from_comic_resp_data(&app, resp).wrap_err("解析在线漫画详情失败")
        })
        .await;
    match result {
        Ok(comic) => Some(comic),
        Err(err) => {
            tracing::warn!(error = ?err, comic_id, "获取在线漫画详情失败，跳过保存");
            None
        }
    }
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
    state
        .online_reader_cache
        .get_or_load(chapter_id, || async move {
            let (specs_result, comic_result) = tokio::join!(
                fetch_chapter_image_specs(&client, chapter_id),
                load_online_comic(state, comic_id)
            );
            let specs = specs_result?;
            let target = comic_result.and_then(|comic| {
                build_online_chapter_target(&state.app, &comic, chapter_id, &specs).map(Arc::new)
            });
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
mod tests;
