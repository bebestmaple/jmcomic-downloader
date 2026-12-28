//! 业务核心组合根与共享运行时句柄。

use std::sync::{Arc, OnceLock};

use parking_lot::RwLock;

use crate::{
    config::Config,
    downloader::{download_manager::DownloadManager, download_task_state::DownloadTaskState},
    events::EventBus,
    export::ComicExportLock,
    jm_client::JmClient,
    paths::AppPaths,
    task::{TaskRecord, TaskStore},
};

/// 所有业务模块共享的运行时句柄。
///
/// 该类型替代了桌面版的 Tauri `AppHandle`，只暴露配置、HTTP 客户端、
/// 下载管理器、事件总线和持久化钩子，不包含任何窗口/WebView 语义。
#[derive(Clone)]
pub struct AppHandle(Arc<AppInner>);

/// 应用运行时内部状态，集中保存配置、JM 客户端、下载管理器等共享组件。
struct AppInner {
    paths: AppPaths,
    config: RwLock<Config>,
    events: EventBus,
    jm_client: OnceLock<JmClient>,
    download_manager: OnceLock<DownloadManager>,
    export_lock: ComicExportLock,
    task_store: OnceLock<Arc<dyn TaskStore>>,
}

impl AppHandle {
    /// 创建共享运行时句柄，并初始化 JM 客户端与下载管理器。
    pub fn new(paths: AppPaths, mut config: Config) -> Self {
        config.apply_paths(&paths);
        let handle = Self(Arc::new(AppInner {
            paths,
            config: RwLock::new(config),
            events: EventBus::default(),
            jm_client: OnceLock::new(),
            download_manager: OnceLock::new(),
            export_lock: ComicExportLock::new(),
            task_store: OnceLock::new(),
        }));

        let jm_client = JmClient::new(handle.clone());
        let _ = handle.0.jm_client.set(jm_client);

        let download_manager = DownloadManager::new(&handle);
        let _ = handle.0.download_manager.set(download_manager);

        handle
    }

    /// 返回数据目录与各子目录的路径集合。
    pub fn paths(&self) -> &AppPaths {
        &self.0.paths
    }

    /// 返回配置读写锁；调用方需要自行加读/写锁。
    pub fn config_ref(&self) -> &RwLock<Config> {
        &self.0.config
    }

    /// 返回 JM 上游客户端。
    pub fn jm_client_ref(&self) -> &JmClient {
        self.0
            .jm_client
            .get()
            .expect("JmClient 在 AppHandle 创建时初始化")
    }

    /// 返回下载任务管理器。
    pub fn download_manager_ref(&self) -> &DownloadManager {
        self.0
            .download_manager
            .get()
            .expect("DownloadManager 在 AppHandle 创建时初始化")
    }

    /// 返回同一漫画导出的互斥锁。
    pub fn export_lock_ref(&self) -> &ComicExportLock {
        &self.0.export_lock
    }

    /// 返回进程内事件总线。
    pub fn events(&self) -> &EventBus {
        &self.0.events
    }

    /// 注入任务持久化实现；只能在启动阶段设置一次。
    pub fn set_task_store(&self, store: Arc<dyn TaskStore>) {
        let _ = self.0.task_store.set(store);
    }

    /// 返回已注入的任务持久化实现。
    pub fn task_store(&self) -> Option<&Arc<dyn TaskStore>> {
        self.0.task_store.get()
    }

    /// 替换内存配置，并重新应用部署环境决定的目录。
    pub fn replace_config(&self, config: Config) {
        let mut current = self.0.config.write();
        let mut config = config;
        config.apply_paths(&self.0.paths);
        *current = config;
    }

    /// 持久化下载任务快照；未注入存储时静默跳过。
    pub fn persist_task(&self, record: &TaskRecord) -> eyre::Result<()> {
        match self.task_store() {
            Some(store) => store.upsert_task(record),
            None => Ok(()),
        }
    }

    /// 更新持久化任务的进度与状态。
    pub fn update_task_progress(
        &self,
        chapter_id: i64,
        state: DownloadTaskState,
        downloaded_img_count: u32,
        total_img_count: u32,
        error: Option<&str>,
    ) -> eyre::Result<()> {
        match self.task_store() {
            Some(store) => store.update_task_progress(
                chapter_id,
                state,
                downloaded_img_count,
                total_img_count,
                error,
            ),
            None => Ok(()),
        }
    }

    /// 删除指定章节的持久化任务快照。
    pub fn delete_persisted_task(&self, chapter_id: i64) -> eyre::Result<()> {
        match self.task_store() {
            Some(store) => store.delete_task(chapter_id),
            None => Ok(()),
        }
    }
}
