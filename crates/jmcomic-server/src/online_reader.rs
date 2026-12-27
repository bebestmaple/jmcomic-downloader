//! 在线阅读：从上游拉取章节图片清单并在同源接口还原分块图片，不写入下载目录。

use std::{
    collections::HashMap,
    io::Cursor,
    sync::{Arc, OnceLock, RwLock},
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
use jmcomic_core::chapter_media::{fetch_chapter_image_specs, restore_image_rgb, ChapterImageSpec};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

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
/// 未下载漫画在书架续读时使用的兜底封面地址（与前端章节页兜底封面一致）。
const ONLINE_COVER_BASE: &str = "https://cdn-msp2.jmapiproxy2.cc/media/albums";

/// 在线章节的图片清单。
#[derive(Debug)]
pub struct OnlineChapter {
    /// 按显示顺序排列的图片规格。
    specs: Vec<ChapterImageSpec>,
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

/// 在线图片拉取并发限制器。
static ONLINE_IMAGE_LIMITER: OnceLock<Semaphore> = OnceLock::new();

/// 返回在线图片拉取信号量。
fn online_image_limiter() -> &'static Semaphore {
    ONLINE_IMAGE_LIMITER.get_or_init(|| Semaphore::new(ONLINE_IMAGE_MAX_CONCURRENCY))
}

/// 加载指定章节的在线清单，失败时统一返回业务错误。
async fn load_online_chapter(
    state: &ServerState,
    chapter_id: i64,
) -> ApiResult<Arc<OnlineChapter>> {
    let client = state.app.jm_client_ref().clone();
    state
        .online_reader_cache
        .get_or_load(chapter_id, || async move {
            let specs = fetch_chapter_image_specs(&client, chapter_id).await?;
            Ok(OnlineChapter { specs })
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

/// 在线章节页面清单。
pub async fn pages(
    State(state): State<ServerState>,
    AxumPath((comic_id, chapter_id)): AxumPath<(i64, i64)>,
) -> ApiResult<axum::Json<PageList>> {
    validate_online_ids(comic_id, chapter_id)?;
    let chapter = load_online_chapter(&state, chapter_id).await?;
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

/// 在线单页图片：服务端代取上游图片、按需还原打散分块并返回同源响应。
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
    let chapter = load_online_chapter(&state, chapter_id).await?;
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

    let _permit = online_image_limiter()
        .acquire()
        .await
        .map_err(|_| AppError::internal("在线图片并发控制已关闭"))?; // coverage-exclude: 全局信号量不会关闭
    let (data, format) = state
        .app
        .jm_client_ref()
        .get_img_data_and_format(&spec.url)
        .await
        .map_err(|err| AppError::from_eyre("获取在线图片失败", err))?;
    let bytes = if format == ImageFormat::Gif || spec.block_num == 0 {
        data.to_vec()
    } else {
        let transcode_permit = crate::reader::transcode_limiter()
            .acquire()
            .await
            .map_err(|_| AppError::internal("图片转码并发控制已关闭"))?; // coverage-exclude: 全局信号量不会关闭
        let block_num = spec.block_num;
        tokio::task::spawn_blocking(move || {
            let _permit = transcode_permit;
            restore_and_encode_online_image(data, format, block_num)
        })
        .await
        .map_err(AppError::internal)?
        .map_err(|err| AppError::from_eyre("还原在线图片失败", err))?
    };

    let bytes_len = bytes.len() as u64;
    let mut response = Response::new(Body::from(bytes));
    let response_headers = response.headers_mut();
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(format.to_mime_type()).map_err(AppError::internal)?,
    );
    response_headers.insert(header::CONTENT_LENGTH, HeaderValue::from(bytes_len));
    response_headers.insert(
        header::ETAG,
        HeaderValue::from_str(&etag).map_err(AppError::internal)?,
    );
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    response_headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("inline"),
    );
    Ok(response)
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
}
