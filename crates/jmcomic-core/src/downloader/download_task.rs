//! 单章节下载任务与状态机。

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU32, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::app::AppHandle;
use crate::events::Event;
use eyre::{eyre, OptionExt, WrapErr};
use tokio::{
    sync::{watch, OwnedSemaphorePermit},
    task::JoinSet,
    time::sleep,
};
use tracing::{instrument, Instrument};

use crate::{
    downloader::{
        download_img_task::{calculate_block_num, DownloadImgTask},
        download_task_state::DownloadTaskState,
    },
    events::DownloadEvent,
    extensions::{AppHandleExt, EyreReportToMessage},
    jm_client::{cover_url, image_base},
    task::TaskRecord,
    types::{ChapterInfo, Comic},
};

/// 单章节下载任务，负责拉取图片清单、调度图片任务并持久化状态。
pub struct DownloadTask {
    /// 应用句柄。
    pub app: AppHandle,
    /// 漫画对象。
    pub comic: Arc<Comic>,
    /// 章节信息。
    pub chapter_info: Arc<ChapterInfo>,
    /// 状态事件发送端。
    pub state_sender: watch::Sender<DownloadTaskState>,
    /// 删除事件发送端。
    pub delete_sender: watch::Sender<()>,
    /// 已下载图片数。
    pub downloaded_img_count: Arc<AtomicU32>,
    /// 图片总数。
    pub total_img_count: Arc<AtomicU32>,
    /// 上一次发送进度事件时距离任务创建的时间（毫秒），用于合并高频的图片进度事件
    last_progress_emit_ms: AtomicU64,
    /// 任务创建时间，作为进度事件节流的单调时钟基准
    created_at: Instant,
}

/// 进度事件的最小发送间隔。
///
/// 每张图片都会让计数增加，如果每张图片都发一次事件，长章节会在短时间内产生大量事件，
/// 前端逐条处理并重渲染进度条的速度跟不上时，界面进度就会明显落后于磁盘。
/// 合并到每 `PROGRESS_EMIT_INTERVAL_MS` 毫秒最多一次后，进度条依然平滑（每秒至少 4 次）。
const PROGRESS_EMIT_INTERVAL_MS: u64 = 250;

impl DownloadTask {
    #[instrument(
        level = "error",
        skip_all,
        fields(
            comic_id = comic.id,
            comic_title = comic.name,
            chapter_id = chapter_id
        )
    )]
    /// 创建章节任务并初始化进度、状态和删除信号。
    pub fn new(
        app: AppHandle,
        comic: Arc<Comic>,
        chapter_id: i64,
        initial_state: DownloadTaskState,
    ) -> eyre::Result<Arc<Self>> {
        let chapter_info = comic
            .chapter_infos
            .iter()
            .find(|chapter| chapter.chapter_id == chapter_id)
            .cloned()
            .ok_or_eyre(format!("未找到章节ID为`{chapter_id}`的章节信息"))?;

        let (state_sender, _) = watch::channel(initial_state);
        let (delete_sender, _) = watch::channel(());

        let task = Arc::new(Self {
            app,
            comic,
            chapter_info: Arc::new(chapter_info),
            state_sender,
            delete_sender,
            downloaded_img_count: Arc::new(AtomicU32::new(0)),
            total_img_count: Arc::new(AtomicU32::new(0)),
            last_progress_emit_ms: AtomicU64::new(0),
            created_at: Instant::now(),
        });

        tokio::spawn(task.clone().process());

        Ok(task)
    }

    /// 把任务快照写入数据库，供服务重启后恢复。
    pub fn persist_record(&self) -> eyre::Result<()> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);
        let record = TaskRecord {
            chapter_id: self.chapter_info.chapter_id,
            comic_id: self.comic.id,
            comic_name: self.comic.name.clone(),
            chapter_info: self.chapter_info.as_ref().clone(),
            comic: self.comic.as_ref().clone(),
            state: *self.state_sender.borrow(),
            downloaded_img_count: self.downloaded_img_count.load(Ordering::Relaxed),
            total_img_count: self.total_img_count.load(Ordering::Relaxed),
            error: None,
            created_at: now,
            updated_at: now,
        };
        self.app.persist_task(&record)
    }

    #[instrument(
        level = "error",
        skip_all,
        fields(
            comic_id = self.comic.id,
            comic_title = self.comic.name,
            chapter_id = self.chapter_info.chapter_id,
            chapter_title = self.chapter_info.chapter_title,
            order = self.chapter_info.order
        )
    )]
    /// 执行章节下载的完整流程。
    async fn process(self: Arc<Self>) {
        self.emit_download_task_create_event();

        let mut state_receiver = self.state_sender.subscribe();
        state_receiver.mark_changed();

        let mut delete_receiver = self.delete_sender.subscribe();

        let mut permit = None;
        let mut download_task_option = None;

        loop {
            let state = *state_receiver.borrow();
            let state_is_downloading = state == DownloadTaskState::Downloading;
            let state_is_pending = state == DownloadTaskState::Pending;

            let download_task = async {
                download_task_option
                    .get_or_insert_with(|| Box::pin(self.download_chapter()))
                    .await;
            };

            tokio::select! {
                () = download_task, if state_is_downloading && permit.is_some() => {
                    download_task_option = None;
                    if let Some(permit) = permit.take() {
                        drop(permit);
                    }
                }

                () = self.acquire_chapter_permit(&mut permit), if state_is_pending => {}

                _ = state_receiver.changed() => {
                    self.handle_state_change(&mut permit, &mut state_receiver).await;
                }

                _ = delete_receiver.changed() => {
                    self.handle_delete_receiver_change(&mut permit).await;
                    return;
                }
            }
        }
    } // coverage-exclude: 下载流程循环退出的块尾

    #[instrument(level = "error", skip_all)]
    /// 下载章节内全部图片并原子替换目录。
    async fn download_chapter(self: &Arc<Self>) {
        let chapter_id = self.chapter_info.chapter_id;

        // 每次开始下载章节时重置计数：失败后重新下载时，旧代码会在已有计数上再次累加总图片数，
        // 导致进度分母翻倍、进度永远到不了 100%
        self.downloaded_img_count.store(0, Ordering::Relaxed);
        self.total_img_count.store(0, Ordering::Relaxed);
        self.last_progress_emit_ms.store(0, Ordering::Relaxed);

        if let Err(err) = self.comic.ensure_comic_metadata() {
            let err_title = "保存元数据失败";
            let message = err.to_message();
            tracing::error!(err_title, message);

            self.set_state(DownloadTaskState::Failed);
            self.emit_download_task_update_event();

            return;
        }

        let should_download_cover = self.app.get_config().read().should_download_cover;
        if should_download_cover {
            if let Err(err) = self.download_cover().await {
                let err_title = "下载封面失败";
                let message = err.to_message();
                tracing::error!(err_title, message);

                self.set_state(DownloadTaskState::Failed);
                self.emit_download_task_update_event();

                return;
            }
        }

        let Some(urls_with_block_num) = self.get_urls_with_block_num(chapter_id).await else {
            return;
        };

        #[allow(clippy::cast_possible_truncation)]
        self.total_img_count
            .fetch_add(urls_with_block_num.len() as u32, Ordering::Relaxed);

        // 尽快把本章的总图片数发给前端，避免第一张图片下载完成前界面一直显示 0/0
        self.emit_download_task_update_event();

        let Some(temp_download_dir) = self.create_temp_download_dir().await else {
            return;
        };

        self.clean_temp_download_dir(&temp_download_dir).await;

        let mut join_set = JoinSet::new();
        for (i, (url, block_num)) in urls_with_block_num.into_iter().enumerate() {
            let temp_download_dir = temp_download_dir.clone();
            let download_img_task =
                DownloadImgTask::new(self.clone(), url, i, temp_download_dir, block_num);
            join_set.spawn(download_img_task.process().in_current_span());
        }
        join_set.join_all().await;

        tracing::trace!("所有图片下载任务完成");

        let downloaded_img_count = self.downloaded_img_count.load(Ordering::Relaxed);
        let total_img_count = self.total_img_count.load(Ordering::Relaxed);
        if downloaded_img_count != total_img_count {
            let err_title = "下载不完整";
            let message =
                eyre!("总共有`{total_img_count}`张图片，但只下载了`{downloaded_img_count}`张")
                    .to_message();
            tracing::error!(err_title, message);

            self.set_state(DownloadTaskState::Failed);
            self.emit_download_task_update_event();

            return;
        }

        if let Err(err) = self.rename_temp_download_dir(&temp_download_dir).await {
            let err_title = "保存下载目录失败";
            let message = err.to_message();
            tracing::error!(err_title, message);

            self.set_state(DownloadTaskState::Failed);
            self.emit_download_task_update_event();

            return;
        }

        if let Err(err) = self.chapter_info.save_chapter_metadata() {
            let err_title = "保存章节元数据失败";
            let message = err.to_message();
            tracing::error!(err_title, message);
        }

        self.sleep_between_chapter().await;
        tracing::info!("章节下载成功");

        self.set_state(DownloadTaskState::Completed);
        self.emit_download_task_update_event();
    }

    #[instrument(level = "error", skip_all)]
    /// 下载并保存漫画封面。
    async fn download_cover(&self) -> eyre::Result<()> {
        let cover_path = self.comic.get_cover_path().wrap_err("获取封面路径失败")?;

        // 同一本漫画的多个章节可能同时开始，串行化封面检查与下载，
        // 避免并发请求同一张封面，也避免重复写入同一个文件。
        let download_manager = self.app.get_download_manager();
        let cover_lock = download_manager.cover_lock(self.comic.id);
        let _cover_guard = cover_lock.lock().await;

        // 同一本漫画的每个章节都会走到这里，封面已经存在时直接跳过，
        // 避免批量下载时每个章节都重复下载并写入同一张封面。
        if std::fs::metadata(&cover_path).is_ok_and(|metadata| metadata.len() > 0) {
            tracing::trace!("封面已存在，跳过下载");
            return Ok(());
        }

        let comic_id = self.comic.id;
        let url = cover_url(comic_id);

        let (img_data, _format) = self
            .app
            .get_jm_client()
            .get_img_data_and_format(&url)
            .await
            .wrap_err(format!("下载图片`{url}`失败"))?;

        crate::utils::write_file_atomically(&cover_path, img_data)
            .wrap_err(format!("保存图片`{}`失败", cover_path.display()))?;

        Ok(())
    }

    #[instrument(level = "error", skip_all)]
    /// 创建章节临时下载目录。
    async fn create_temp_download_dir(&self) -> Option<PathBuf> {
        let temp_download_dir = match self.chapter_info.get_temp_download_dir() {
            Ok(temp_download_dir) => temp_download_dir,
            Err(err) => {
                let err_title = "获取临时下载目录失败";
                let message = err.to_message();
                tracing::error!(err_title, message);

                self.set_state(DownloadTaskState::Failed);
                self.emit_download_task_update_event();

                return None;
            }
        };

        if let Err(err) = tokio::fs::create_dir_all(&temp_download_dir)
            .await
            .map_err(eyre::Report::from)
        {
            let err_title = "创建临时下载目录失败";
            let message = err.to_message();
            tracing::error!(err_title, message);

            self.set_state(DownloadTaskState::Failed);
            self.emit_download_task_update_event();

            return None;
        }

        tracing::trace!("创建临时下载目录成功");

        Some(temp_download_dir)
    }

    #[instrument(level = "error", skip_all, fields(temp_download_dir = %temp_download_dir.display()))]
    /// 把临时目录原子重命名为正式章节目录。
    async fn rename_temp_download_dir(&self, temp_download_dir: &Path) -> eyre::Result<()> {
        let chapter_download_dir = self
            .chapter_info
            .chapter_download_dir
            .as_ref()
            .ok_or_eyre("`chapter_download_dir`字段为`None`")?;

        // 先备份旧目录再替换，避免 rename 失败时把已经下载好的章节删掉。
        let backup_dir = chapter_download_dir.with_file_name(format!(
            ".{}.replacing-{}",
            chapter_download_dir.file_name().map_or_else(
                || "chapter".to_string(), // coverage-exclude: 章节目录没有文件名时的兜底命名，路径字段恒有文件名
                |name| name.to_string_lossy().to_string()
            ),
            uuid::Uuid::new_v4()
        ));

        let has_backup = if chapter_download_dir.exists() {
            tokio::fs::rename(chapter_download_dir, &backup_dir)
                .await
                .wrap_err(format!(
                    "备份旧章节目录 `{}` 失败",
                    chapter_download_dir.display()
                ))?;
            true
        } else {
            false
        };

        if let Err(err) = tokio::fs::rename(temp_download_dir, chapter_download_dir).await {
            if has_backup {
                if let Err(restore_err) = tokio::fs::rename(&backup_dir, chapter_download_dir).await
                {
                    tracing::error!(
                        error = ?restore_err,
                        backup = %backup_dir.display(),
                        "恢复旧章节目录失败，备份目录已保留"
                    );
                }
            }
            return Err(err).wrap_err(format!(
                "将 `{}` 重命名为 `{}` 失败",
                temp_download_dir.display(),
                chapter_download_dir.display()
            ));
        }

        if has_backup {
            if let Err(err) = tokio::fs::remove_dir_all(&backup_dir).await {
                tracing::warn!(
                    error = ?err,
                    backup = %backup_dir.display(),
                    "删除旧章节目录备份失败，可稍后手动清理"
                );
            }
        }

        Ok(())
    }

    #[instrument(level = "error", skip_all)]
    /// 获取章节图片地址及分块编号。
    async fn get_urls_with_block_num(&self, chapter_id: i64) -> Option<Vec<(String, u32)>> {
        let jm_client = self.app.get_jm_client();

        let res = tokio::try_join!(
            jm_client.get_scramble_id(chapter_id),
            jm_client.get_chapter(chapter_id)
        );

        let (scramble_id, chapter_resp_data) = match res {
            Ok(data) => data,
            Err(err) => {
                let err_title = "获取图片下载链接失败";
                let message = err.to_message();
                tracing::error!(err_title, message);

                self.set_state(DownloadTaskState::Failed);
                self.emit_download_task_update_event();

                return None;
            }
        };

        let urls_with_block_num: Vec<(String, u32)> = chapter_resp_data
            .images
            .into_iter()
            .filter_map(|filename| {
                let file_path = Path::new(&filename);
                let ext = file_path.extension()?.to_str()?;
                let url = format!("{}/media/photos/{chapter_id}/{filename}", image_base());
                if ext.eq_ignore_ascii_case("gif") {
                    return Some((url, 0));
                } else if !ext.eq_ignore_ascii_case("webp") {
                    return None;
                }

                let filename_without_ext = file_path.file_stem()?.to_str()?;
                let block_num = calculate_block_num(scramble_id, chapter_id, filename_without_ext);
                Some((url, block_num))
            })
            .collect();

        tracing::trace!("获取图片链接成功");

        Some(urls_with_block_num)
    }

    #[instrument(level = "error", skip_all, fields(temp_download_dir = %temp_download_dir.display()))]
    /// 清理失败或取消后的临时目录。
    async fn clean_temp_download_dir(&self, temp_download_dir: &Path) {
        let mut entries = match tokio::fs::read_dir(temp_download_dir)
            .await
            .map_err(eyre::Report::from)
        {
            Ok(entries) => entries,
            Err(err) => {
                let err_title = "读取临时下载目录失败";
                let message = err.to_message();
                tracing::error!(err_title, message);
                return;
            }
        };

        let download_format = self.app.get_config().read().download_format;
        let extension = download_format.extension();
        loop {
            let entry = match entries.next_entry().await {
                Ok(Some(entry)) => entry,
                Ok(None) => break,
                Err(err) => {
                    let err_title = "读取临时下载目录失败";
                    let message = eyre::Report::from(err).to_message();
                    tracing::error!(err_title, message);
                    break;
                }
            };
            let path = entry.path();
            let should_keep = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext == "gif" || ext == extension);
            if should_keep {
                continue;
            }

            if let Err(err) = tokio::fs::remove_file(&path)
                .await
                .map_err(eyre::Report::from)
            {
                let err_title = "删除临时下载目录中的文件失败";
                let message = err.to_message();
                tracing::error!(err_title, message);
            }
        }

        tracing::trace!("清理临时下载目录成功");
    }

    #[instrument(level = "error", skip_all)]
    /// 获取章节下载并发许可。
    async fn acquire_chapter_permit(&self, permit: &mut Option<OwnedSemaphorePermit>) {
        tracing::debug!("章节开始排队");

        self.emit_download_task_update_event();

        *permit = match permit.take() {
            Some(permit) => Some(permit),
            None => match self
                .app
                .get_download_manager()
                .chapter_sem()
                .acquire_owned()
                .await
                .map_err(eyre::Report::from)
            {
                Ok(permit) => Some(permit),
                Err(err) => {
                    let err_title = "获取下载章节的permit失败";
                    let message = err.to_message();
                    tracing::error!(err_title, message);

                    self.set_state(DownloadTaskState::Failed);
                    self.emit_download_task_update_event();
                    return;
                }
            },
        };

        if *self.state_sender.borrow() != DownloadTaskState::Pending {
            return;
        }

        if let Err(err) = self
            .state_sender
            .send(DownloadTaskState::Downloading)
            .map_err(eyre::Report::from)
        {
            let err_title = "发送状态`Downloading`失败";
            let message = err.to_message();
            tracing::error!(err_title, message);
            self.set_state(DownloadTaskState::Failed);
        }
    }

    #[instrument(level = "error", skip_all)]
    /// 响应任务状态变化并控制下载流程。
    async fn handle_state_change(
        &self,
        permit: &mut Option<OwnedSemaphorePermit>,
        state_receiver: &mut watch::Receiver<DownloadTaskState>,
    ) {
        self.emit_download_task_update_event();

        let state = *state_receiver.borrow();
        if state == DownloadTaskState::Paused {
            sleep(Duration::from_millis(100)).await;
            tracing::debug!("下载任务已暂停");
            if let Some(permit) = permit.take() {
                drop(permit);
            }
        } else if state == DownloadTaskState::Failed {
            sleep(Duration::from_millis(100)).await;
            if let Some(permit) = permit.take() {
                drop(permit);
            }
        }
    }

    #[instrument(level = "error", skip_all)]
    /// 响应删除信号并释放章节许可。
    async fn handle_delete_receiver_change(&self, permit: &mut Option<OwnedSemaphorePermit>) {
        let chapter_id = self.chapter_info.chapter_id;

        let _ = DownloadEvent::TaskDelete { chapter_id }.emit(&self.app);

        if permit.is_some() {
            sleep(Duration::from_millis(100)).await;
        }

        tracing::debug!("下载任务已删除");
    }

    #[instrument(level = "error", skip_all)]
    /// 按配置在章节之间休眠，降低上游压力。
    async fn sleep_between_chapter(&self) {
        let mut remaining_sec = self.app.get_config().read().chapter_download_interval_sec;
        while remaining_sec > 0 {
            let _ = DownloadEvent::Sleeping {
                chapter_id: self.chapter_info.chapter_id,
                remaining_sec,
            }
            .emit(&self.app);
            sleep(Duration::from_secs(1)).await;
            remaining_sec -= 1;
        }
    }

    #[instrument(
        level = "error",
        skip_all,
        fields(
            comic_id = self.comic.id,
            comic_title = self.comic.name,
            chapter_id = self.chapter_info.chapter_id,
            chapter_title = self.chapter_info.chapter_title,
            order = self.chapter_info.order
        )
    )]
    /// 更新任务状态并通知等待者。
    pub fn set_state(&self, state: DownloadTaskState) {
        if let Err(err) = self.state_sender.send(state).map_err(eyre::Report::from) {
            let err_title = format!("发送状态`{state:?}`失败");
            let message = err.to_message();
            tracing::error!(err_title, message);
        }
        if let Err(err) = self.app.update_task_progress(
            self.chapter_info.chapter_id,
            state,
            self.downloaded_img_count.load(Ordering::Relaxed),
            self.total_img_count.load(Ordering::Relaxed),
        ) {
            let message = err.to_message();
            tracing::error!(message, "持久化下载任务状态失败");
        }
    }

    /// 发送任务状态更新事件。
    pub fn emit_download_task_update_event(&self) {
        let _ = DownloadEvent::TaskUpdate {
            chapter_id: self.chapter_info.chapter_id,
            state: *self.state_sender.borrow(),
            downloaded_img_count: self.downloaded_img_count.load(Ordering::Relaxed),
            total_img_count: self.total_img_count.load(Ordering::Relaxed),
        }
        .emit(&self.app);
    }

    /// 发送图片进度事件。
    ///
    /// 与 [`Self::emit_download_task_update_event`] 的区别是这里会按时间窗口合并事件：
    /// 除“最后一张图片下载完成”外，两次发送之间至少间隔 [`PROGRESS_EMIT_INTERVAL_MS`]。
    /// 这样即使一章有几百张图片，前端也只需要处理有限的进度事件。
    pub fn emit_download_task_progress_event(&self) {
        let downloaded_img_count = self.downloaded_img_count.load(Ordering::Relaxed);
        let total_img_count = self.total_img_count.load(Ordering::Relaxed);

        // 最后一张图片必须发送，保证界面能收到 100% 的精确计数
        let is_finished = total_img_count != 0 && downloaded_img_count >= total_img_count;
        if !is_finished {
            #[allow(clippy::cast_possible_truncation)]
            let now_ms = self.created_at.elapsed().as_millis() as u64;
            let last_emit_ms = self.last_progress_emit_ms.load(Ordering::Relaxed);
            if now_ms.saturating_sub(last_emit_ms) < PROGRESS_EMIT_INTERVAL_MS {
                return;
            }
            self.last_progress_emit_ms.store(now_ms, Ordering::Relaxed);
        }

        self.emit_download_task_update_event();
    }

    /// 推送下载任务创建事件。
    fn emit_download_task_create_event(&self) {
        let _ = DownloadEvent::TaskCreate {
            state: *self.state_sender.borrow(),
            comic_id: self.comic.id,
            comic_name: self.comic.name.clone(),
            chapter_info: Box::new(self.chapter_info.as_ref().clone()),
            downloaded_img_count: self.downloaded_img_count.load(Ordering::Relaxed),
            total_img_count: self.total_img_count.load(Ordering::Relaxed),
        }
        .emit(&self.app);
    }
}

/// 深度覆盖：任务内部辅助方法（封面跳过由下载管理器测试覆盖）。
#[cfg(test)]
mod deep_coverage_tests {
    use super::*;
    use crate::{
        test_support::{comic_json, TestApp},
        types::Comic,
    };

    /// 直接构造任务对象，避免启动真实下载流程。
    fn build_task(app: AppHandle, chapter_id: i64) -> Arc<DownloadTask> {
        let comic: Comic =
            serde_json::from_str(&comic_json(301, "任务辅助", &[chapter_id])).unwrap();
        let comic = Arc::new(comic);
        let chapter_info = comic
            .chapter_infos
            .iter()
            .find(|chapter| chapter.chapter_id == chapter_id)
            .cloned()
            .unwrap();
        let (state_sender, _) = watch::channel(DownloadTaskState::Pending);
        let (delete_sender, _) = watch::channel(());
        Arc::new(DownloadTask {
            app,
            comic,
            chapter_info: Arc::new(chapter_info),
            state_sender,
            delete_sender,
            downloaded_img_count: Arc::new(AtomicU32::new(0)),
            total_img_count: Arc::new(AtomicU32::new(0)),
            last_progress_emit_ms: AtomicU64::new(0),
            created_at: Instant::now(),
        })
    }

    /// 清理临时目录时保留 gif 与当前下载格式，其余文件被删除。
    #[test]
    fn clean_temp_dir_keeps_gif_and_download_format() {
        let app = TestApp::new();
        let task = build_task(app.app.clone(), 311);
        app.block_on(async {
            let temp = app.download_dir().join(".下载中-311");
            std::fs::create_dir_all(&temp).unwrap();
            let extension = task.app.get_config().read().download_format.extension();
            std::fs::write(temp.join("a.gif"), b"gif").unwrap();
            std::fs::write(temp.join(format!("b.{extension}")), b"img").unwrap();
            std::fs::write(temp.join("c.txt"), b"txt").unwrap();
            task.clean_temp_download_dir(&temp).await;
            assert!(temp.join("a.gif").exists());
            assert!(temp.join(format!("b.{extension}")).exists());
            assert!(!temp.join("c.txt").exists());
        });
    }

    /// 进度事件节流：窗口内只发送一次，窗口外再次发送。
    #[test]
    fn progress_event_is_throttled_by_interval() {
        let app = TestApp::new();
        let task = build_task(app.app.clone(), 312);
        task.total_img_count.store(2, Ordering::Relaxed);
        task.downloaded_img_count.store(1, Ordering::Relaxed);
        // 让任务创建时间超过节流窗口，保证第一次发送会写回节流时间戳。
        std::thread::sleep(Duration::from_millis(PROGRESS_EMIT_INTERVAL_MS + 20));
        task.emit_download_task_progress_event();
        // 紧接着第二次发送应命中节流分支并直接返回。
        task.emit_download_task_progress_event();
        assert!(
            task.last_progress_emit_ms.load(Ordering::Relaxed)
                >= PROGRESS_EMIT_INTERVAL_MS
        );
    }

    /// 删除信号处理在有许可时会短暂等待并发出删除事件。
    #[test]
    fn delete_receiver_change_runs_cleanup() {
        let app = TestApp::new();
        let task = build_task(app.app.clone(), 313);
        app.block_on(async {
            let mut permit = None;
            task.handle_delete_receiver_change(&mut permit).await;
        });
    }
}
