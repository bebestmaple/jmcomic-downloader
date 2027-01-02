//! 在线阅读 TTL 缓存与按章节/漫画单飞加载。

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, RwLock,
    },
    time::{Duration, Instant},
};

use eyre::eyre;
use jmcomic_core::types::Comic;

use super::OnlineChapter;
use crate::flight::SingleFlight;

/// 在线阅读章节清单缓存时间。章节图片地址和打散参数变化很少，适当延长可减少站点请求。
const ONLINE_CHAPTER_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
/// 在线阅读章节清单最多缓存的章节数，避免长时间运行后占用过多内存。
const ONLINE_CHAPTER_CACHE_MAX_ENTRIES: usize = 64;
/// 在线阅读漫画详情缓存时间；与章节清单一致，登录态或配置变化时主动清空。
const ONLINE_COMIC_CACHE_TTL: Duration = Duration::from_secs(10 * 60);
/// 在线阅读漫画详情最多缓存的漫画数。
const ONLINE_COMIC_CACHE_MAX_ENTRIES: usize = 32;

/// 缓存条目：保存值及写入时间，用于 TTL 与容量淘汰判断。
pub(crate) struct CacheEntry<T> {
    value: Arc<T>,
    created_at: Instant,
}

/// 带 TTL、容量上限和按 key 单飞的异步缓存。
///
/// 单次加载期间只合并同一 key 的并发请求，不同 key 可以并行回源；
/// `clear` 递增代数，清空时仍在进行的旧加载完成也不会重新写回缓存。
pub(crate) struct TtlFlightCache<T> {
    ttl: Duration,
    max_entries: usize,
    pub(crate) entries: RwLock<HashMap<String, CacheEntry<T>>>,
    flights: SingleFlight<T>,
    generation: AtomicU64,
}

impl<T: Send + Sync + 'static> TtlFlightCache<T> {
    /// 创建指定 TTL、容量和取消提示文案的缓存。
    pub(crate) fn new(ttl: Duration, max_entries: usize, cancel_message: &'static str) -> Self {
        Self {
            ttl,
            max_entries: max_entries.max(1),
            entries: RwLock::new(HashMap::new()),
            flights: SingleFlight::new(cancel_message),
            generation: AtomicU64::new(0),
        }
    }

    /// 清空缓存并递增代数，使清空前已开始的加载完成后不再写回。
    pub(crate) fn clear(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.entries
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    /// 读取仍在有效期内的条目；过期条目按未命中处理。
    fn get(&self, key: &str) -> Option<Arc<T>> {
        let entries = self
            .entries
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = entries.get(key)?;
        if entry.created_at.elapsed() < self.ttl {
            Some(Arc::clone(&entry.value))
        } else {
            None
        }
    }

    /// 写入条目，超过容量上限时淘汰最早加载的条目。
    fn insert(&self, key: String, value: Arc<T>) {
        let mut entries = self
            .entries
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // coverage-exclude-start: 容量淘汰分支的 LLVM 块尾行
        if entries.len() >= self.max_entries && !entries.contains_key(&key) {
            if let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, entry)| entry.created_at)
                .map(|(key, _)| key.clone())
            {
                entries.remove(&oldest);
            }
        }
        // coverage-exclude-end
        entries.insert(
            key,
            CacheEntry {
                value,
                created_at: Instant::now(),
            },
        );
    }

    /// 命中缓存时直接返回，否则按 key 单飞加载并写入缓存。
    pub(crate) async fn get_or_load<F, Fut>(&self, key: &str, loader: F) -> eyre::Result<Arc<T>>
    where
        F: FnOnce() -> Fut + Send,
        Fut: std::future::Future<Output = eyre::Result<T>> + Send,
    {
        if let Some(cached) = self.get(key) {
            return Ok(cached);
        }
        let generation = self.generation.load(Ordering::Acquire);
        let value = self.flights.get_or_load(key, loader).await?;
        if self.generation.load(Ordering::Acquire) == generation {
            if let Some(cached) = self.get(key) {
                return Ok(cached);
            }
            self.insert(key.to_string(), Arc::clone(&value));
        }
        Ok(value)
    }
}

/// 生成包含漫画与章节 ID 的章节缓存键。
fn chapter_cache_key(comic_id: i64, chapter_id: i64) -> String {
    format!("{comic_id}:{chapter_id}")
}

/// 在线阅读章节清单缓存，带 TTL、容量上限和按章节单飞加载。
///
/// 同一章节的并发预取只会触发一次上游章节信息和打散模板请求，不同章节可以并行加载。
pub struct OnlineChapterCache {
    pub(super) inner: TtlFlightCache<OnlineChapter>,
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
            inner: TtlFlightCache::new(ttl, max_entries, "在线章节加载已取消"),
        }
    }

    /// 清空全部缓存条目。
    pub fn clear(&self) {
        self.inner.clear();
    }

    /// 读取仍在有效期内的章节；过期条目按未命中处理。
    #[cfg(test)]
    pub(super) fn get(&self, comic_id: i64, chapter_id: i64) -> Option<Arc<OnlineChapter>> {
        self.inner.get(&chapter_cache_key(comic_id, chapter_id))
    }

    /// 写入章节缓存，超过容量上限时淘汰最早加载的条目。
    #[cfg(test)]
    pub(super) fn insert(&self, comic_id: i64, chapter_id: i64, chapter: Arc<OnlineChapter>) {
        self.inner
            .insert(chapter_cache_key(comic_id, chapter_id), chapter);
    }

    /// 命中缓存时直接返回，否则按章节单飞加载并写入缓存；缓存键包含漫画 ID，避免错误漫画复用同一章节。
    pub async fn get_or_load<F, Fut>(
        &self,
        comic_id: i64,
        chapter_id: i64,
        loader: F,
    ) -> eyre::Result<Arc<OnlineChapter>>
    where
        F: FnOnce() -> Fut + Send,
        Fut: std::future::Future<Output = eyre::Result<OnlineChapter>> + Send,
    {
        self.inner
            .get_or_load(&chapter_cache_key(comic_id, chapter_id), loader)
            .await
            .map_err(|err| eyre!("{err}"))
    }
}

/// 在线阅读漫画详情缓存，避免切换章节时重复获取同一漫画详情。
pub struct OnlineComicCache {
    inner: TtlFlightCache<Comic>,
}

impl Default for OnlineComicCache {
    /// 使用默认 TTL 与容量创建缓存。
    fn default() -> Self {
        Self::new(ONLINE_COMIC_CACHE_TTL, ONLINE_COMIC_CACHE_MAX_ENTRIES)
    }
}

impl OnlineComicCache {
    /// 创建指定 TTL 与容量的缓存。
    pub fn new(ttl: Duration, max_entries: usize) -> Self {
        Self {
            inner: TtlFlightCache::new(ttl, max_entries, "在线漫画详情加载已取消"),
        }
    }

    /// 清空全部漫画详情缓存。
    pub fn clear(&self) {
        self.inner.clear();
    }

    /// 命中缓存时直接返回，否则按漫画单飞加载并写入缓存。
    pub async fn get_or_load<F, Fut>(&self, comic_id: i64, loader: F) -> eyre::Result<Arc<Comic>>
    where
        F: FnOnce() -> Fut + Send,
        Fut: std::future::Future<Output = eyre::Result<Comic>> + Send,
    {
        self.inner
            .get_or_load(&comic_id.to_string(), loader)
            .await
            .map_err(|err| eyre!("{err}"))
    }
}
