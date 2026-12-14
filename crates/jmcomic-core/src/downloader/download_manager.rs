//! 下载任务管理、并发控制与恢复。

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use crate::app::AppHandle;
use crate::events::Event;
use eyre::{eyre, WrapErr};
use parking_lot::RwLock;
use tokio::sync::{Mutex, Semaphore};
use tracing::instrument;

use crate::{
    downloader::{download_task::DownloadTask, download_task_state::DownloadTaskState},
    events::DownloadEvent,
    extensions::{AppHandleExt, EyreReportToMessage},
    task::TaskRecord,
    types::Comic,
};

/// 下载任务管理器：任务表、两级并发、速度统计和启动恢复。
pub struct DownloadManager {
    /// 应用句柄。
    pub app: AppHandle,
    /// 并发配置允许热更新：新任务使用新信号量，已经等待旧信号量的任务会在旧批次中完成。
    chapter_sem: RwLock<Arc<Semaphore>>,
    img_sem: RwLock<Arc<Semaphore>>,
    /// 当前生效的并发上限，用于在保存配置时只替换真正变化的信号量。
    chapter_limit: std::sync::atomic::AtomicUsize,
    img_limit: std::sync::atomic::AtomicUsize,
    /// 同一本漫画的多个章节可能同时开始下载，用按漫画ID区分的锁避免重复请求同一张封面；
    /// 不同漫画之间不互相阻塞，避免批量下载收藏夹时封面请求被全局串行化。
    pub cover_locks: parking_lot::Mutex<HashMap<i64, Arc<Mutex<()>>>>,
    /// 每秒字节数。
    pub byte_per_sec: Arc<AtomicU64>,
    /// 下载任务列表。
    pub download_tasks: RwLock<HashMap<i64, Arc<DownloadTask>>>,
}

impl DownloadManager {
    /// 创建下载管理器并启动速度统计循环。
    pub fn new(app: &AppHandle) -> Self {
        let (chapter_concurrency, img_concurrency) = {
            let config = app.get_config();
            let config = config.read();
            // 配置在保存时已经归一化，这里再取一次下限，避免旧数据库里的 0 值把信号量锁死。
            (
                config.chapter_concurrency.max(1),
                config.img_concurrency.max(1),
            )
        };

        let manager = DownloadManager {
            app: app.clone(),
            chapter_sem: RwLock::new(Arc::new(Semaphore::new(chapter_concurrency))),
            img_sem: RwLock::new(Arc::new(Semaphore::new(img_concurrency))),
            chapter_limit: std::sync::atomic::AtomicUsize::new(chapter_concurrency),
            img_limit: std::sync::atomic::AtomicUsize::new(img_concurrency),
            cover_locks: parking_lot::Mutex::new(HashMap::new()),
            byte_per_sec: Arc::new(AtomicU64::new(0)),
            download_tasks: RwLock::new(HashMap::new()),
        };

        tokio::spawn(Self::emit_download_speed_loop(
            manager.app.clone(),
            manager.byte_per_sec.clone(),
        ));

        manager
    }

    /// 返回章节下载信号量。
    pub fn chapter_sem(&self) -> Arc<Semaphore> {
        Arc::clone(&self.chapter_sem.read())
    }

    /// 返回图片下载信号量。
    pub fn img_sem(&self) -> Arc<Semaphore> {
        Arc::clone(&self.img_sem.read())
    }

    /// 应用新的并发配置。新任务立即按新上限排队，不需要重启服务；
    /// 已经在等待旧信号量的任务会随旧批次结束，不会被打断。
    pub fn update_concurrency(&self, chapter_concurrency: usize, img_concurrency: usize) {
        use std::sync::atomic::Ordering;

        let chapter_concurrency = chapter_concurrency.max(1);
        let img_concurrency = img_concurrency.max(1);
        if self
            .chapter_limit
            .swap(chapter_concurrency, Ordering::AcqRel)
            != chapter_concurrency
        {
            *self.chapter_sem.write() = Arc::new(Semaphore::new(chapter_concurrency));
            tracing::info!(chapter_concurrency, "章节下载并发已更新");
        }
        if self.img_limit.swap(img_concurrency, Ordering::AcqRel) != img_concurrency {
            *self.img_sem.write() = Arc::new(Semaphore::new(img_concurrency));
            tracing::info!(img_concurrency, "图片下载并发已更新");
        }
    }

    /// 获取指定漫画的封面锁。不同漫画使用不同锁，同一漫画的章节共享同一把锁。
    pub fn cover_lock(&self, comic_id: i64) -> Arc<Mutex<()>> {
        self.cover_locks
            .lock()
            .entry(comic_id)
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    /// 为指定章节批量创建下载任务。
    #[instrument(
        level = "error",
        skip_all,
        fields(comic_id = comic.id, comic_title = comic.name)
    )]
    /// 为指定章节批量创建下载任务并启动调度。
    pub fn create_download_tasks(&self, mut comic: Comic, chapter_ids: &[i64]) -> eyre::Result<()> {
        use DownloadTaskState::{Downloading, Paused, Pending};

        comic
            .ensure_download_dir_fields(&self.app)
            .wrap_err("更新下载目录字段失败")?;
        // 整本漫画的元数据只需在创建任务时保存一次。
        // 旧实现会在每个章节开始时重复克隆并序列化整本漫画，
        // 章节数较多时会产生大量重复的JSON序列化和磁盘写入。
        comic.save_comic_metadata().wrap_err("保存漫画元数据失败")?;
        // 所有章节任务共享同一份Comic，避免每个任务克隆整本漫画（含全部章节信息）。
        let comic = Arc::new(comic);

        let mut tasks = self.download_tasks.write();
        for chapter_id in chapter_ids {
            let span = tracing::error_span!("create_download_task", chapter_id = chapter_id);
            let _enter = span.enter();

            if let Some(task) = tasks.get(chapter_id) {
                let state = *task.state_sender.borrow();
                if matches!(state, Pending | Downloading | Paused) {
                    let err_title = "章节ID对应的下载任务创建失败";
                    let message = eyre!("章节ID对应的下载任务已存在").to_message();
                    tracing::error!(err_title, message);
                    continue;
                }
            }

            if let Some(task) = tasks.remove(chapter_id) {
                if let Err(err) = task
                    .delete_sender
                    .send(())
                    .wrap_err("章节ID对应的旧下载任务删除失败")
                {
                    let err_title = "章节ID对应的下载任务创建失败";
                    let message = err.to_message();
                    tracing::error!(err_title, message);
                    continue;
                }
            }

            let task = match DownloadTask::new(
                self.app.clone(),
                comic.clone(),
                *chapter_id,
                DownloadTaskState::Pending,
            ) {
                Ok(task) => task,
                Err(err) => {
                    let err_title = "章节ID对应的下载任务创建失败";
                    let message = err.to_message();
                    tracing::error!(err_title, message);
                    continue;
                }
            };

            if let Err(err) = task.persist_record() {
                let err_title = "下载任务持久化失败";
                let message = err.to_message();
                tracing::error!(err_title, message);
            }

            tasks.insert(*chapter_id, task);
        }

        Ok(())
    }

    /// 服务启动时恢复数据库中未完成的下载任务。
    ///
    /// 运行中/排队的任务转为排队，暂停的保持暂停，失败的任务只恢复快照不自动重试。
    pub fn restore_tasks(&self) -> eyre::Result<usize> {
        let Some(store) = self.app.task_store() else {
            return Ok(0);
        };
        let records: Vec<TaskRecord> = store.load_tasks()?;
        let mut restored = 0;
        let mut tasks = self.download_tasks.write();
        for record in records {
            if matches!(record.state, DownloadTaskState::Completed) {
                continue;
            }
            if tasks.contains_key(&record.chapter_id) {
                continue;
            }
            let state = match record.state {
                DownloadTaskState::Downloading | DownloadTaskState::Pending => {
                    DownloadTaskState::Pending
                }
                DownloadTaskState::Paused => DownloadTaskState::Paused,
                DownloadTaskState::Failed => DownloadTaskState::Failed,
                DownloadTaskState::Completed => continue,
            };
            let comic = Arc::new(record.comic);
            let task = match DownloadTask::new(self.app.clone(), comic, record.chapter_id, state) {
                Ok(task) => task,
                Err(err) => {
                    tracing::error!(message = err.to_message(), "恢复下载任务失败");
                    continue;
                }
            };
            tasks.insert(record.chapter_id, task);
            restored += 1;
        }
        Ok(restored)
    }

    /// 周期性统计并推送全局下载速度。
    async fn emit_download_speed_loop(app: AppHandle, byte_per_sec: Arc<AtomicU64>) {
        let mut interval = tokio::time::interval(Duration::from_secs(1));

        loop {
            interval.tick().await;
            let byte_per_sec = byte_per_sec.swap(0, Ordering::Relaxed);
            #[allow(clippy::cast_precision_loss)]
            let mega_byte_per_sec = byte_per_sec as f64 / 1024.0 / 1024.0;
            let speed = format!("{mega_byte_per_sec:.2}MB/s");
            let _ = DownloadEvent::Speed { speed }.emit(&app);
        }
    }

    #[instrument(
        level = "error",
        skip_all,
        fields(
            comic_id = comic.id,
            comic_title = comic.name,
            chapter_id = chapter_id
        )
    )]
    /// 为单个章节创建下载任务。
    pub fn create_download_task(&self, mut comic: Comic, chapter_id: i64) -> eyre::Result<()> {
        use DownloadTaskState::{Downloading, Paused, Pending};

        comic
            .ensure_download_dir_fields(&self.app)
            .wrap_err("更新下载目录字段失败")?;
        // 与批量创建保持一致：先保存一次漫画元数据，章节开始时只需检查文件是否存在。
        comic.save_comic_metadata().wrap_err("保存漫画元数据失败")?;
        let comic = Arc::new(comic);

        let comic_title = comic.name.clone();
        let mut tasks = self.download_tasks.write();

        if let Some(task) = tasks.get(&chapter_id) {
            let state = *task.state_sender.borrow();
            if matches!(state, Pending | Downloading | Paused) {
                return Err(eyre!("章节ID为`{chapter_id}`的下载任务已存在"));
            }
        }

        if let Some(task) = tasks.remove(&chapter_id) {
            if let Err(err) = task
                .delete_sender
                .send(())
                .wrap_err(format!("章节ID为`{chapter_id}`的旧下载任务删除失败"))
            {
                let err_title =
                    format!("`{comic_title}`的章节ID为`{chapter_id}`的下载任务替换失败");
                let message = err.to_message();
                tracing::error!(err_title, message);
            }
        }

        let task = DownloadTask::new(
            self.app.clone(),
            comic,
            chapter_id,
            DownloadTaskState::Pending,
        )
        .wrap_err("DownloadTask创建失败")?;
        task.persist_record().wrap_err("下载任务持久化失败")?;

        tasks.insert(chapter_id, task);

        Ok(())
    }

    /// 暂停指定章节任务。
    #[instrument(level = "error", skip_all, fields(chapter_id = chapter_id))]
    pub fn pause_download_task(&self, chapter_id: i64) -> eyre::Result<()> {
        let tasks = self.download_tasks.read();
        let Some(task) = tasks.get(&chapter_id) else {
            return Err(eyre!("未找到章节ID为`{chapter_id}`的下载任务"));
        };
        task.set_state(DownloadTaskState::Paused);
        Ok(())
    }

    /// 继续指定章节任务。
    #[instrument(level = "error", skip_all, fields(chapter_id = chapter_id))]
    pub fn resume_download_task(&self, chapter_id: i64) -> eyre::Result<()> {
        let tasks = self.download_tasks.read();
        let Some(task) = tasks.get(&chapter_id) else {
            return Err(eyre!("未找到章节ID为`{chapter_id}`的下载任务"));
        };
        task.set_state(DownloadTaskState::Pending);
        Ok(())
    }

    /// 删除指定章节任务并清理持久化快照。
    #[instrument(level = "error", skip_all, fields(chapter_id = chapter_id))]
    pub fn delete_download_task(&self, chapter_id: i64) -> eyre::Result<()> {
        let mut tasks = self.download_tasks.write();
        if let Some(task) = tasks.remove(&chapter_id) {
            task.delete_sender
                .send(())
                .wrap_err(format!("通知章节ID为`{chapter_id}`的下载任务删除失败"))?;
        }
        // 已完成/失败的历史任务可能只在数据库里，不在内存任务表中；
        // 删除接口仍需把这类记录清掉。
        self.app
            .delete_persisted_task(chapter_id)
            .wrap_err("删除持久化下载任务失败")?;
        Ok(())
    }
}
