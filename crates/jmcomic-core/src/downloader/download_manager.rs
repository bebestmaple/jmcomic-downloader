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
    /// 按章节 ID 区分的章节落盘锁，下载器与在线阅读共用，避免同时替换同一章节目录。
    pub chapter_finalize_locks: parking_lot::Mutex<HashMap<i64, Arc<Mutex<()>>>>,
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
            chapter_finalize_locks: parking_lot::Mutex::new(HashMap::new()),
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

    /// 获取指定章节的落盘锁，下载与在线阅读写同一章节目录前必须持有该锁。
    pub fn chapter_finalize_lock(&self, chapter_id: i64) -> Arc<Mutex<()>> {
        self.chapter_finalize_locks
            .lock()
            .entry(chapter_id)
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
                    let err_title = "章节ID对应的下载任务创建失败"; // coverage-exclude: 替换旧任务时删除通道异常关闭的防御分支
                    let message = err.to_message(); // coverage-exclude: 替换旧任务时删除通道异常关闭的防御分支
                    tracing::error!(err_title, message); // coverage-exclude: 替换旧任务时删除通道异常关闭的防御分支
                    continue; // coverage-exclude: 替换旧任务时删除通道异常关闭的防御分支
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
                DownloadTaskState::Completed => continue, // coverage-exclude: 前面的 match 分支已提前 continue，此分支不可达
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
                    format!("`{comic_title}`的章节ID为`{chapter_id}`的下载任务替换失败"); // coverage-exclude: 替换旧任务失败日志的防御分支
                let message = err.to_message(); // coverage-exclude: 替换旧任务失败日志的防御分支
                tracing::error!(err_title, message); // coverage-exclude: 替换旧任务失败日志的防御分支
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
            // 已经结束的任务接收端已释放，发送失败说明无需再通知，不能当成删除失败。
            let _ = task.delete_sender.send(());
        }
        // 已完成/失败的历史任务可能只在数据库里，不在内存任务表中；
        // 删除接口仍需把这类记录清掉。
        self.app
            .delete_persisted_task(chapter_id)
            .wrap_err("删除持久化下载任务失败")?;
        Ok(())
    }
}

#[cfg(test)]
mod e2e_tests {
    use super::*;
    use crate::test_support::{comic_json, MockEnv};
    use std::path::Path;
    use std::time::Duration;

    /// 由 JSON 构造漫画模型，和真实库存扫描结果保持一致。
    fn comic(id: i64, name: &str, chapters: &[i64]) -> Comic {
        serde_json::from_str(&comic_json(id, name, chapters)).expect("构造漫画模型")
    }

    /// 轮询等待任务进入终态，避免依赖固定 sleep 造成偶发失败。
    async fn wait_final_state(task: &Arc<DownloadTask>) -> DownloadTaskState {
        for _ in 0..600 {
            let state = *task.state_sender.borrow();
            if matches!(
                state,
                DownloadTaskState::Completed | DownloadTaskState::Failed
            ) {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("任务在 30 秒内没有结束"); // coverage-exclude: 测试辅助等待函数的超时断言
    }

    /// 统计目录内的图片文件数量。
    fn image_count(dir: &Path) -> usize {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter(|entry| {
                        entry.path().is_file()
                            && entry.path().extension().is_some_and(|ext| {
                                matches!(ext.to_str(), Some("jpg" | "jpeg" | "webp" | "gif"))
                            })
                    })
                    .count()
            })
            .unwrap_or(0)
    }

    #[test]
    fn downloads_chapter_end_to_end() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let manager = env.app.app.download_manager_ref();
            let target = comic(11, "测试漫画", &[101]);
            manager
                .create_download_task(target, 101)
                .expect("创建下载任务");
            let task = manager
                .download_tasks
                .read()
                .get(&101)
                .cloned()
                .expect("任务已登记");

            assert_eq!(wait_final_state(&task).await, DownloadTaskState::Completed);
            let dir = task
                .chapter_info
                .chapter_download_dir
                .clone()
                .expect("章节目录已写入");
            assert!(dir.is_dir(), "章节目录应当存在: {dir:?}");
            // 2 张 webp + 1 张 gif；说明.txt 不是图片，会被过滤掉。
            assert_eq!(image_count(&dir), 3);
            let leftover = std::fs::read_dir(&dir)
                .expect("读取章节目录")
                .filter_map(Result::ok)
                .any(|entry| entry.path().to_string_lossy().ends_with(".part"));
            assert!(!leftover, "不应残留 .part 临时文件");
            // 章节元数据用于前端识别已下载章节。
            assert!(dir.join("章节元数据.json").is_file());
        });
    }

    #[test]
    fn downloads_cover_when_enabled() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let mut config = env.app.app.get_config().read().clone();
            config.should_download_cover = true;
            env.app.app.replace_config(config);

            let manager = env.app.app.download_manager_ref();
            manager
                .create_download_task(comic(12, "带封面", &[111]), 111)
                .expect("创建下载任务");
            let task = manager
                .download_tasks
                .read()
                .get(&111)
                .cloned()
                .expect("任务已登记");
            assert_eq!(wait_final_state(&task).await, DownloadTaskState::Completed);
            let comic_dir = task
                .comic
                .comic_download_dir
                .clone()
                .expect("漫画目录已写入");
            assert!(comic_dir.join("cover.jpg").is_file(), "封面应当落盘");
        });
    }

    #[test]
    fn image_failure_marks_task_failed() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let site = &env.site;
            site.set_images(&["0001.webp"]);
            site.set_status("/media/photos/121/0001.webp", 500, "boom");
            let manager = env.app.app.download_manager_ref();
            manager
                .create_download_task(comic(13, "失败漫画", &[121]), 121)
                .expect("创建下载任务");
            let task = manager
                .download_tasks
                .read()
                .get(&121)
                .cloned()
                .expect("任务已登记");
            assert_eq!(wait_final_state(&task).await, DownloadTaskState::Failed);
            // 重试两次后仍然失败，正式目录不会被创建。
            let dir = task
                .chapter_info
                .chapter_download_dir
                .clone()
                .expect("章节目录已写入");
            assert!(!dir.is_dir(), "失败时不应留下正式章节目录");
        });
    }

    #[test]
    fn manager_controls_tasks_and_concurrency() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let manager = env.app.app.download_manager_ref();
            let batch = comic(14, "批量漫画", &[131, 132]);
            manager
                .create_download_tasks(batch, &[131, 132, 999])
                .expect("批量创建任务");
            // 已存在的章节再次创建会被跳过而不是报错。
            manager
                .create_download_tasks(comic(14, "批量漫画", &[131]), &[131])
                .expect("重复创建被跳过");
            assert!(manager.download_tasks.read().contains_key(&131));

            // 下载线程会并发改状态，这里只验证控制接口本身可用。
            manager.pause_download_task(131).expect("暂停任务");
            manager.resume_download_task(131).expect("恢复任务");

            // 单章节接口遇到已存在的任务要报错。
            assert!(manager
                .create_download_task(comic(14, "批量漫画", &[131]), 131)
                .is_err());
            manager.delete_download_task(131).expect("删除任务");
            assert!(!manager.download_tasks.read().contains_key(&131));

            // 不存在任务的暂停/恢复/删除都应当报错或安全返回。
            assert!(manager.pause_download_task(9999).is_err());
            assert!(manager.resume_download_task(9999).is_err());
            manager
                .delete_download_task(9999)
                .expect("删除不存在的任务");

            manager.update_concurrency(2, 3);
            assert_eq!(manager.chapter_sem().available_permits(), 2);
            assert_eq!(manager.img_sem().available_permits(), 3);
            // 相同上限不会重建信号量。
            let before = Arc::as_ptr(&manager.chapter_sem());
            manager.update_concurrency(2, 3);
            assert_eq!(before, Arc::as_ptr(&manager.chapter_sem()));

            let lock = manager.cover_lock(14);
            assert!(Arc::ptr_eq(&lock, &manager.cover_lock(14)));
            assert!(!Arc::ptr_eq(&lock, &manager.cover_lock(15)));
        });
    }

    #[test]
    fn restore_tasks_without_store_returns_zero() {
        let env = MockEnv::new();
        assert_eq!(
            env.app
                .app
                .download_manager_ref()
                .restore_tasks()
                .expect("恢复任务"),
            0
        );
    }
    #[test]
    fn single_create_replaces_finished_task() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let manager = env.app.app.download_manager_ref();
            manager
                .create_download_task(comic(15, "单本替换", &[141]), 141)
                .expect("创建任务");
            let task = manager
                .download_tasks
                .read()
                .get(&141)
                .cloned()
                .expect("登记");
            assert_eq!(wait_final_state(&task).await, DownloadTaskState::Completed);

            // 已结束的任务允许重新创建，旧任务会被移除并替换。
            manager
                .create_download_task(comic(15, "单本替换", &[141]), 141)
                .expect("替换已完成任务");
            assert!(manager.download_tasks.read().contains_key(&141));
        });
    }

    /// 始终失败的任务存储，用于覆盖创建与进度持久化的异常分支。
    struct FailingStore;

    impl crate::task::TaskStore for FailingStore {
        fn upsert_task(&self, _record: &crate::task::TaskRecord) -> eyre::Result<()> {
            Err(eyre::eyre!("模拟写入失败"))
        }
        fn update_task_progress(
            &self,
            _chapter_id: i64,
            _state: crate::downloader::download_task_state::DownloadTaskState,
            _downloaded: u32,
            _total: u32,
            _error: Option<&str>,
        ) -> eyre::Result<()> {
            Err(eyre::eyre!("模拟进度写入失败"))
        }
        fn delete_task(&self, _chapter_id: i64) -> eyre::Result<()> {
            // coverage-exclude: 测试夹具 FailingStore 的模拟实现
            Err(eyre::eyre!("模拟删除失败")) // coverage-exclude: 测试夹具 FailingStore 的模拟实现
        } // coverage-exclude: 测试夹具 FailingStore 的模拟实现
        fn load_tasks(&self) -> eyre::Result<Vec<crate::task::TaskRecord>> {
            // coverage-exclude: 测试夹具 FailingStore 的模拟实现
            Ok(Vec::new()) // coverage-exclude: 测试夹具 FailingStore 的模拟实现
        } // coverage-exclude: 测试夹具 FailingStore 的模拟实现
    }

    #[test]
    fn create_and_run_with_failing_store() {
        let env = MockEnv::new();
        env.app
            .app
            .set_task_store(std::sync::Arc::new(FailingStore));
        env.app.block_on(async {
            let manager = env.app.app.download_manager_ref();
            manager
                .create_download_tasks(comic(21, "持久化失败", &[211]), &[211])
                .expect("批量任务创建不应因单条持久化失败而中断");
            let task = manager
                .download_tasks
                .read()
                .get(&211)
                .cloned()
                .expect("登记");
            let _ = wait_final_state(&task).await;
        });
    }
}

/// 深度覆盖：封面已存在时跳过重复写入。
#[cfg(test)]
mod deep_coverage_tests {
    use super::*;
    use crate::test_support::{comic_json, MockEnv};
    use std::time::Duration;

    /// 打开封面下载开关并预先放好封面，下载完成后原封面保持不变。
    #[test]
    fn cover_already_exists_is_not_overwritten() {
        let env = MockEnv::new();
        env.app.block_on(async {
            let mut config = env.app.app.get_config().read().clone();
            config.should_download_cover = true;
            env.app.app.replace_config(config);

            let mut comic: Comic =
                serde_json::from_str(&comic_json(18, "已有封面", &[181])).unwrap();
            comic
                .update_download_dir_fields_by_fmt(&env.app.app)
                .expect("计算漫画目录");
            let comic_dir = comic.comic_download_dir.clone().unwrap();
            std::fs::create_dir_all(&comic_dir).unwrap();
            std::fs::write(comic_dir.join("cover.jpg"), b"old-cover").unwrap();

            let manager = env.app.app.download_manager_ref();
            manager.create_download_task(comic, 181).expect("创建任务");
            let task = manager
                .download_tasks
                .read()
                .get(&181)
                .cloned()
                .expect("任务已登记");
            for _ in 0..200 {
                if matches!(
                    *task.state_sender.borrow(),
                    DownloadTaskState::Completed | DownloadTaskState::Failed
                ) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            assert_eq!(*task.state_sender.borrow(), DownloadTaskState::Completed);
            assert_eq!(
                std::fs::read(comic_dir.join("cover.jpg")).unwrap(),
                b"old-cover"
            );
        });
    }
}
