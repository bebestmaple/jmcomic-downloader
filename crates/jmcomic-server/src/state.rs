//! 服务端共享状态与后台任务单飞控制。

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};

use jmcomic_core::{paths::AppPaths, AppHandle};

use crate::{
    auth::AuthService,
    cache::ResponseCache,
    config_service::ConfigService,
    db::Database,
    inventory::InventoryCache,
    online_reader::{OnlineChapterCache, OnlineComicCache, OnlineImageFlights},
    storage::StorageCache,
};

/// 服务端共享状态：数据库、核心句柄、认证、路径和后台任务。
#[derive(Clone)]
pub struct ServerState {
    /// 应用句柄。
    pub app: AppHandle,
    /// 数据库句柄。
    pub db: Database,
    /// 应用配置。
    pub config: Arc<ConfigService>,
    /// 认证服务。
    pub auth: Arc<AuthService>,
    /// 应用路径集合。
    pub paths: AppPaths,
    /// 启动时间。
    pub started_at: Instant,
    /// 后台任务管理器。
    pub background: Arc<BackgroundJobs>,
    /// PDF/CBZ 导出会各自创建 rayon 线程池并占用大量内存，同一时间只允许一个导出。
    pub export_lock: Arc<tokio::sync::Mutex<()>>,
    /// 自动备份单飞锁：定时检查和配置保存触发的检查不能并发生成多份备份。
    pub auto_backup_lock: Arc<tokio::sync::Mutex<()>>,
    /// 上游只读浏览接口的短 TTL 响应缓存。
    pub upstream_cache: Arc<ResponseCache>,
    /// 存储占用概览的 TTL 缓存，过期后后台单飞刷新。
    pub storage_cache: Arc<StorageCache>,
    /// 本地库存列表缓存，避免每次进入库存页都同步扫描整个下载目录。
    pub inventory_cache: InventoryCache,
    /// 在线阅读章节清单缓存，避免每个图片请求都重复访问上游。
    pub online_reader_cache: Arc<OnlineChapterCache>,
    /// 在线阅读漫画详情缓存，避免切换章节时重复获取漫画详情。
    pub online_comic_cache: Arc<OnlineComicCache>,
    /// 在线图片同页请求单飞表；只合并进行中的请求，不缓存已完成图片。
    pub online_image_flights: Arc<OnlineImageFlights>,
}

impl ServerState {
    /// 清空依赖 JM 登录态或网络配置的进程内缓存。
    pub fn clear_upstream_caches(&self) {
        self.upstream_cache.clear();
        self.online_reader_cache.clear();
        self.online_comic_cache.clear();
    }
}

/// 长耗时后台任务的单飞标记。
///
/// “一键下载收藏夹”和“更新库存”都会遍历大量漫画，Web 版改为返回 204 后在后台执行，
/// 避免反向代理按 60 秒超时切断请求。这里保证同一类任务不会因为用户重复点击而并行跑多份。
/// 后台单飞任务集合，防止同类任务并发重复执行。
#[derive(Default)]
pub struct BackgroundJobs {
    download_all_favorites: AtomicBool,
    update_downloaded_comics: AtomicBool,
    check_comic_updates: AtomicBool,
    // “更新库存”和“检查更新”都会逐本访问上游站点，用同一个开关互斥，避免同时打两轮请求。
    site_scan: AtomicBool,
}

/// 后台任务类型。
#[derive(Clone, Copy)]
pub enum JobKind {
    /// 一键下载收藏夹任务。
    DownloadAllFavorites,
    /// 更新库存任务。
    UpdateDownloadedComics,
    /// 检查已下载漫画更新任务。
    CheckComicUpdates,
    /// 逐本访问上游站点的库存类任务（更新库存、检查更新）共用。
    SiteScan,
}

impl BackgroundJobs {
    /// 获取指定后台任务的运行标志。
    fn flag(&self, kind: JobKind) -> &AtomicBool {
        match kind {
            JobKind::DownloadAllFavorites => &self.download_all_favorites,
            JobKind::UpdateDownloadedComics => &self.update_downloaded_comics,
            JobKind::CheckComicUpdates => &self.check_comic_updates,
            JobKind::SiteScan => &self.site_scan,
        }
    }

    /// 尝试占位；已有同类任务在跑时返回 `None`。
    pub fn try_acquire(self: &Arc<Self>, kind: JobKind) -> Option<JobGuard> {
        self.flag(kind)
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| JobGuard {
                jobs: Arc::clone(self),
                kind,
            })
    }
}

/// 任务结束后自动释放占位，任务 panic 时也不会把开关永久卡住。
pub struct JobGuard {
    jobs: Arc<BackgroundJobs>,
    kind: JobKind,
}

impl Drop for JobGuard {
    /// 服务关闭时通知后台任务停止。
    fn drop(&mut self) {
        self.jobs.flag(self.kind).store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试辅助：same job kind cannot run twice。
    #[test]
    fn same_job_kind_cannot_run_twice() {
        let jobs = Arc::new(BackgroundJobs::default());
        let first = jobs
            .try_acquire(JobKind::DownloadAllFavorites)
            .expect("首次占位应当成功");
        assert!(jobs.try_acquire(JobKind::DownloadAllFavorites).is_none());

        // 不同类任务互不影响。
        let other = jobs.try_acquire(JobKind::UpdateDownloadedComics);
        assert!(other.is_some());
        drop(other);

        // 前一个任务结束后可以再次占位。
        drop(first);
        assert!(jobs.try_acquire(JobKind::DownloadAllFavorites).is_some());
    }

    /// 测试辅助：站点扫描开关同样只能被一个任务占用。
    #[test]
    fn site_scan_cannot_run_twice() {
        let jobs = Arc::new(BackgroundJobs::default());
        let scan = jobs
            .try_acquire(JobKind::SiteScan)
            .expect("首次占位应当成功");
        assert!(jobs.try_acquire(JobKind::SiteScan).is_none());
        drop(scan);
        assert!(jobs.try_acquire(JobKind::SiteScan).is_some());
    }
}
