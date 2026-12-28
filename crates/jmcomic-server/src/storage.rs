//! NAS 存储占用统计。
//!
//! 递归统计下载、导出、临时文件、日志、阅读缓存、数据库目录与密钥目录的字节数和文件数，
//! 供设置页展示存储概览。目录不存在或个别文件读取失败时按 0 或跳过处理，不影响其余统计。
//! 统计结果默认缓存 60 秒，过期后先返回旧快照再在后台单飞刷新，避免大库存或 HDD/NFS 上
//! 每次打开设置页都同步阻塞扫描全部目录。

use std::{
    path::Path,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use jmcomic_core::paths::AppPaths;
use serde::Serialize;
use walkdir::WalkDir;

use crate::{online_reader::ONLINE_READING_STAGING_PREFIX, reader::READER_CACHE_DIR};

/// 存储概览缓存有效期。
const STORAGE_CACHE_TTL_SECS: u64 = 60;
/// 低空间预警的绝对阈值：可用空间低于 5 GiB 时提示。
const LOW_SPACE_BYTES: u64 = 5 * 1024 * 1024 * 1024;
/// 低空间预警的比例阈值：可用空间低于总容量 10% 时提示。
const LOW_SPACE_PERCENT: u8 = 10;

/// 单个存储分区的占用统计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageBucket {
    /// 占用字节数。
    pub bytes: u64,
    /// 文件数量。
    pub files: u64,
}

/// 下载目录所在文件系统的容量信息。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskUsage {
    /// 文件系统总容量（字节）。
    pub total_bytes: u64,
    /// 当前可用容量（字节）。
    pub available_bytes: u64,
    /// 已使用容量（字节）。
    pub used_bytes: u64,
    /// 可用容量百分比（向下取整，0-100）。
    pub available_percent: u8,
    /// 是否触发低空间预警（可用低于 10% 或低于 5 GiB）。
    pub low_space: bool,
}

/// 存储占用总览。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageOverview {
    /// 已下载漫画目录（不含未读完的在线阅读暂存）。
    pub downloads: StorageBucket,
    /// 在线阅读暂存目录（未读完章节的 `.在线阅读中-*`）。
    pub online_staging: StorageBucket,
    /// 导出文件目录。
    pub exports: StorageBucket,
    /// 临时文件目录。
    pub temp: StorageBucket,
    /// 日志目录。
    pub logs: StorageBucket,
    /// 阅读器图片缓存目录。
    pub reader_cache: StorageBucket,
    /// 数据库所在目录（包含 WAL、SHM 与自动升级备份）。
    pub database: StorageBucket,
    /// 密钥目录。
    pub secrets: StorageBucket,
    /// 上述分区合计字节数。
    pub total_bytes: u64,
    /// 上述分区合计文件数。
    pub total_files: u64,
    /// 下载目录所在文件系统容量；无法读取时为空。
    pub disk: Option<DiskUsage>,
}

/// 递归统计目录内普通文件的数量与总字节数。
pub fn dir_stats(root: &Path) -> StorageBucket {
    if !root.exists() {
        return StorageBucket::default();
    }
    let mut bucket = StorageBucket::default();
    for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue; // coverage-exclude: 遍历期间文件元数据读取失败的防御分支
        };
        bucket.files += 1;
        bucket.bytes = bucket.bytes.saturating_add(metadata.len());
    }
    bucket
}

/// 统计下载目录中的正式内容与在线阅读暂存目录，二者分开展示且不重复计数。
fn download_and_staging_stats(root: &Path) -> (StorageBucket, StorageBucket) {
    if !root.exists() {
        return (StorageBucket::default(), StorageBucket::default());
    }
    let mut downloads = StorageBucket::default();
    let mut online_staging = StorageBucket::default();
    for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue; // coverage-exclude: 遍历期间文件元数据读取失败的防御分支
        };
        let is_staging = entry
            .path()
            .strip_prefix(root)
            .ok()
            .is_some_and(|relative| {
                relative.components().any(|component| {
                    component
                        .as_os_str()
                        .to_string_lossy()
                        .starts_with(ONLINE_READING_STAGING_PREFIX)
                })
            });
        let bucket = if is_staging {
            &mut online_staging
        } else {
            &mut downloads
        };
        bucket.files += 1;
        bucket.bytes = bucket.bytes.saturating_add(metadata.len());
    }
    (downloads, online_staging)
}

/// 找到路径本身或最近的已存在上级目录，供磁盘容量探测使用。
fn existing_probe_path(path: &Path) -> Option<&Path> {
    let mut current = Some(path);
    while let Some(candidate) = current {
        if candidate.exists() {
            return Some(candidate);
        }
        current = candidate.parent();
    }
    None
}

/// 读取指定路径所在文件系统的容量与可用空间。
///
/// 目录尚未创建时沿父目录向上探测；容量为 0 或系统调用失败时返回 `None`，
/// 不影响页面其余存储统计。
pub fn disk_usage(path: &Path) -> Option<DiskUsage> {
    let probe = existing_probe_path(path)?;
    let total_bytes = fs2::total_space(probe).ok()?;
    if total_bytes == 0 {
        return None;
    }
    let available_bytes = fs2::available_space(probe).ok()?.min(total_bytes);
    let available_percent = ((u128::from(available_bytes) * 100) / u128::from(total_bytes)) as u8;
    Some(DiskUsage {
        total_bytes,
        available_bytes,
        used_bytes: total_bytes - available_bytes,
        available_percent,
        low_space: available_bytes < LOW_SPACE_BYTES || available_percent < LOW_SPACE_PERCENT,
    })
}

/// 汇总各数据目录的存储占用。
pub fn collect_overview(paths: &AppPaths) -> StorageOverview {
    let database_dir = paths.db_path.parent().unwrap_or(&paths.data_dir);
    let reader_cache = paths.data_dir.join(READER_CACHE_DIR);
    let (downloads, online_staging) = download_and_staging_stats(&paths.download_dir);
    let overview = StorageOverview {
        downloads,
        online_staging,
        exports: dir_stats(&paths.export_dir),
        temp: dir_stats(&paths.temp_dir),
        logs: dir_stats(&paths.logs_dir),
        reader_cache: dir_stats(&reader_cache),
        database: dir_stats(database_dir),
        secrets: dir_stats(&paths.secrets_dir),
        disk: disk_usage(&paths.download_dir),
        ..Default::default()
    };
    let buckets = [
        overview.downloads,
        overview.online_staging,
        overview.exports,
        overview.temp,
        overview.logs,
        overview.reader_cache,
        overview.database,
        overview.secrets,
    ];
    StorageOverview {
        total_bytes: buckets.iter().map(|item| item.bytes).sum(),
        total_files: buckets.iter().map(|item| item.files).sum(),
        ..overview
    }
}

/// 存储概览缓存状态。
struct StorageCacheState {
    /// 最近一次统计快照。
    snapshot: Option<CachedOverview>,
    /// 是否有后台刷新正在进行。
    refreshing: bool,
    /// 失效代数：清空缓存时递增，用于丢弃失效前启动的刷新结果。
    generation: u64,
}

/// 带时间戳的统计快照。
struct CachedOverview {
    /// 快照生成时间。
    computed_at: Instant,
    /// 统计结果。
    overview: StorageOverview,
}

/// 缓存内部共享状态。
struct StorageCacheInner {
    /// 互斥保护的缓存状态。
    state: Mutex<StorageCacheState>,
    /// 首次加载或后台刷新完成时唤醒等待者。
    ready: Condvar,
}

/// 带 TTL 和后台单飞刷新的存储概览缓存。
#[derive(Clone)]
pub struct StorageCache {
    /// 共享缓存状态。
    inner: Arc<StorageCacheInner>,
    /// 缓存有效期；为 0 时每次直接实时统计。
    ttl: Duration,
}

impl StorageCache {
    /// 创建指定 TTL 的存储概览缓存。
    pub fn new(ttl: Duration) -> Self {
        Self {
            inner: Arc::new(StorageCacheInner {
                state: Mutex::new(StorageCacheState {
                    snapshot: None,
                    refreshing: false,
                    generation: 0,
                }),
                ready: Condvar::new(),
            }),
            ttl,
        }
    }

    /// 使用默认 60 秒 TTL 创建缓存。
    pub fn from_default_ttl() -> Self {
        Self::new(Duration::from_secs(STORAGE_CACHE_TTL_SECS))
    }

    /// 清空缓存快照，使下一次读取重新统计。
    ///
    /// 清理缓存或删除漫画后调用，确保界面立即看到最新占用。
    pub fn invalidate(&self) {
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.generation = state.generation.wrapping_add(1);
        state.snapshot = None;
        self.inner.ready.notify_all();
    }

    /// 读取存储概览：命中缓存立即返回，过期时先返回旧快照并在后台单飞刷新。
    ///
    /// 首次没有快照时同步统计一次，并发请求会等待同一个统计结果，不会同时扫描多份目录。
    pub fn overview(&self, paths: &AppPaths) -> StorageOverview {
        if self.ttl.is_zero() {
            return collect_overview(paths);
        }
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            if let Some(cached) = &state.snapshot {
                let stale = cached.computed_at.elapsed() >= self.ttl;
                let result = cached.overview.clone();
                if stale && !state.refreshing {
                    state.refreshing = true;
                    let generation = state.generation;
                    let inner = Arc::clone(&self.inner);
                    let paths = paths.clone();
                    std::thread::spawn(move || {
                        let overview = collect_overview(&paths);
                        let mut guard = inner
                            .state
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        if guard.generation == generation {
                            guard.snapshot = Some(CachedOverview {
                                computed_at: Instant::now(),
                                overview,
                            });
                        }
                        guard.refreshing = false;
                        inner.ready.notify_all();
                    });
                }
                return result;
            }

            if state.refreshing {
                state = self
                    .inner
                    .ready
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                continue;
            }

            state.refreshing = true;
            let generation = state.generation;
            drop(state);
            let overview = collect_overview(paths);
            let mut guard = self
                .inner
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let unchanged = guard.generation == generation;
            if unchanged {
                guard.snapshot = Some(CachedOverview {
                    computed_at: Instant::now(),
                    overview: overview.clone(),
                });
            }
            guard.refreshing = false;
            self.inner.ready.notify_all();
            if unchanged {
                return overview;
            }
            // 统计期间缓存被失效（例如刚完成清理或删除），丢弃旧结果并重新统计。
            state = guard;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestServer;

    /// 测试用例：目录统计包含嵌套文件且忽略不存在的目录。
    #[test]
    fn 目录统计递归计算文件数与字节数() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("sub/deep")).unwrap();
        std::fs::write(root.path().join("a.txt"), b"12345").unwrap();
        std::fs::write(root.path().join("sub/deep/b.bin"), b"abc").unwrap();
        let stats = dir_stats(root.path());
        assert_eq!(stats.files, 2);
        assert_eq!(stats.bytes, 8);
        assert_eq!(
            dir_stats(&root.path().join("missing")),
            StorageBucket::default()
        );
    }

    /// 测试用例：总览汇总各分区且各分区统计与目录内容一致。
    #[test]
    fn 存储总览汇总所有分区() {
        let server = TestServer::new();
        std::fs::write(server.download_dir().join("漫画.bin"), b"1234").unwrap();
        let staging_dir = server
            .download_dir()
            .join("测试漫画")
            .join(format!("{ONLINE_READING_STAGING_PREFIX}第1话-abc"));
        std::fs::create_dir_all(&staging_dir).unwrap();
        std::fs::write(staging_dir.join("0001.jpg"), b"123").unwrap();
        std::fs::write(server.export_dir().join("导出.pdf"), b"123").unwrap();
        std::fs::write(server.paths.temp_dir.join("临时.zip"), b"12").unwrap();
        std::fs::write(server.paths.logs_dir.join("app.log"), b"1").unwrap();
        let cache_dir = server.paths.data_dir.join(READER_CACHE_DIR);
        std::fs::create_dir_all(&cache_dir).unwrap();
        std::fs::write(cache_dir.join("cover.jpg"), b"12345").unwrap();

        let overview = collect_overview(&server.paths);
        assert_eq!(overview.downloads, StorageBucket { bytes: 4, files: 1 });
        assert_eq!(
            overview.online_staging,
            StorageBucket { bytes: 3, files: 1 }
        );
        assert_eq!(overview.exports, StorageBucket { bytes: 3, files: 1 });
        assert_eq!(overview.temp, StorageBucket { bytes: 2, files: 1 });
        assert_eq!(overview.logs, StorageBucket { bytes: 1, files: 1 });
        assert_eq!(overview.reader_cache, StorageBucket { bytes: 5, files: 1 });
        assert!(overview.database.bytes > 0);
        assert!(overview.secrets.files >= 1);
        assert_eq!(
            overview.total_bytes,
            overview.downloads.bytes
                + overview.online_staging.bytes
                + overview.exports.bytes
                + overview.temp.bytes
                + overview.logs.bytes
                + overview.reader_cache.bytes
                + overview.database.bytes
                + overview.secrets.bytes
        );
        assert_eq!(
            overview.total_files,
            overview.downloads.files
                + overview.online_staging.files
                + overview.exports.files
                + overview.temp.files
                + overview.logs.files
                + overview.reader_cache.files
                + overview.database.files
                + overview.secrets.files
        );
        let disk = overview.disk.expect("测试环境应能读取磁盘容量");
        assert!(disk.total_bytes >= disk.available_bytes);
        assert_eq!(disk.used_bytes, disk.total_bytes - disk.available_bytes);
        assert!(disk.available_percent <= 100);
        let json = serde_json::to_value(&overview).unwrap();
        assert_eq!(json["readerCache"]["bytes"], 5);
        assert_eq!(json["onlineStaging"]["bytes"], 3);
        assert!(json["totalBytes"].as_u64().unwrap() > 0);
        assert!(json["disk"]["totalBytes"].as_u64().unwrap() > 0);
    }

    /// 测试用例：磁盘探测支持不存在的路径并沿父目录回退。
    #[test]
    fn 磁盘容量探测支持不存在的目录() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("尚未创建/更深层");
        let usage = disk_usage(&nested).expect("应沿父目录探测到磁盘容量");
        assert!(usage.total_bytes >= usage.available_bytes);
        assert_eq!(
            existing_probe_path(Path::new("")),
            None,
            "空路径没有可探测的上级目录"
        );
    }

    /// 测试用例：60 秒缓存命中期间返回旧快照，失效后重新统计。
    #[test]
    fn 存储总览缓存命中与失效() {
        let server = TestServer::new();
        let cache = StorageCache::from_default_ttl();
        let first = cache.overview(&server.paths);
        std::fs::write(server.download_dir().join("新增.bin"), b"12345").unwrap();
        let cached = cache.overview(&server.paths);
        assert_eq!(cached.total_files, first.total_files);
        assert_eq!(cached.total_bytes, first.total_bytes);

        cache.invalidate();
        let refreshed = cache.overview(&server.paths);
        assert_eq!(refreshed.total_files, first.total_files + 1);
        assert_eq!(refreshed.total_bytes, first.total_bytes + 5);
    }

    /// 测试用例：TTL 为 0 时禁用缓存，每次实时统计。
    #[test]
    fn 存储总览禁用缓存时实时统计() {
        let server = TestServer::new();
        let cache = StorageCache::new(Duration::ZERO);
        let first = cache.overview(&server.paths);
        std::fs::write(server.download_dir().join("实时.bin"), b"12").unwrap();
        let second = cache.overview(&server.paths);
        assert_eq!(second.total_files, first.total_files + 1);
        assert_eq!(second.total_bytes, first.total_bytes + 2);
    }

    /// 测试用例：TTL 过期后先返回旧快照，后台单飞刷新完成后可见新结果。
    #[test]
    fn 存储总览过期后台刷新() {
        let server = TestServer::new();
        let cache = StorageCache::new(Duration::from_millis(20));
        let first = cache.overview(&server.paths);
        std::fs::write(server.download_dir().join("后台刷新.bin"), b"123456").unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let stale = cache.overview(&server.paths);
        assert_eq!(
            stale.total_files, first.total_files,
            "过期时应立即返回旧快照而不是阻塞扫描"
        );

        let mut refreshed = None;
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(10));
            let current = cache.overview(&server.paths);
            if current.total_files == first.total_files + 1 {
                refreshed = Some(current);
                break;
            }
        }
        let refreshed = refreshed.expect("后台刷新应在超时前完成");
        assert_eq!(refreshed.total_bytes, first.total_bytes + 6);
    }
}
