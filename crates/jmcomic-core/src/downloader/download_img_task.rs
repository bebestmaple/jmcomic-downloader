//! 单张图片下载、解密与落盘。

use std::{
    io::Cursor,
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

use crate::app::AppHandle;
use bytes::Bytes;
use eyre::WrapErr;
use image::codecs::png;
use image::codecs::png::PngEncoder;
use image::{ImageFormat, RgbImage};
use tokio::{
    sync::{watch, OwnedSemaphorePermit},
    time::sleep,
};
use tracing::instrument;

use crate::{
    downloader::{download_task::DownloadTask, download_task_state::DownloadTaskState},
    extensions::{AppHandleExt, EyreReportToMessage},
    types::DownloadFormat,
    utils,
};

/// 单张图片下载任务，负责下载、解密、转码和原子落盘。
pub struct DownloadImgTask {
    app: AppHandle,
    download_task: Arc<DownloadTask>,
    url: String,
    index: usize,
    temp_download_dir: PathBuf,
    block_num: u32,
}

impl DownloadImgTask {
    /// 创建图片任务；同一章节共享漫画与章节信息。
    pub fn new(
        download_task: Arc<DownloadTask>,
        url: String,
        index: usize,
        temp_download_dir: PathBuf,
        block_num: u32,
    ) -> Self {
        Self {
            app: download_task.app.clone(),
            download_task,
            url,
            index,
            temp_download_dir,
            block_num,
        }
    }

    #[instrument(
        level = "error",
        skip_all,
        fields(
            index = self.index,
            url = self.url,
            comic_id = self.download_task.comic.id,
            comic_title = self.download_task.comic.name,
            chapter_id = self.download_task.chapter_info.chapter_id,
            chapter_title = self.download_task.chapter_info.chapter_title
        )
    )]
    /// 执行下载流程：请求、解密、格式处理、写临时文件和改名。
    pub async fn process(self) {
        let download_img_task = self.download_img();
        tokio::pin!(download_img_task);

        let mut state_receiver = self.download_task.state_sender.subscribe();
        state_receiver.mark_changed();

        let mut delete_receiver = self.download_task.delete_sender.subscribe();

        let mut permit = None;

        loop {
            let state_is_downloading = *state_receiver.borrow() == DownloadTaskState::Downloading;
            tokio::select! {
                () = &mut download_img_task, if state_is_downloading && permit.is_some() => break,

                control_flow = self.acquire_img_permit(&mut permit), if state_is_downloading && permit.is_none() => {
                    match control_flow {
                        ControlFlow::Continue(()) => {}
                        ControlFlow::Break(()) => break,
                    }
                }

                _ = state_receiver.changed() => {
                    match self.handle_state_change(&mut permit, &mut state_receiver).await {
                        ControlFlow::Continue(()) => {}
                        ControlFlow::Break(()) => break,
                    }
                }

                _ = delete_receiver.changed() => {
                    self.handle_delete_receiver_change(&mut permit).await;
                    return;
                }
            }
        }
    }

    #[instrument(level = "error", skip_all)]
    /// 执行单张图片的下载、校验和落盘。
    async fn download_img(&self) {
        let url = &self.url;

        let index_filename = format!("{:04}", self.index + 1);
        // 单张图片内配置不会热更新，读一次即可，避免每张图重复获取配置锁。
        let (download_format, img_download_interval_sec) = {
            let config = self.app.get_config();
            let config = config.read();
            (config.download_format, config.img_download_interval_sec)
        };
        let extension = download_format.extension();

        let user_format_path = self
            .temp_download_dir
            .join(format!("{index_filename}.{extension}"));
        let gif_path = self.temp_download_dir.join(format!("{index_filename}.gif"));

        if user_format_path.exists() || gif_path.exists() {
            self.download_task
                .downloaded_img_count
                .fetch_add(1, Ordering::Relaxed);

            self.download_task.emit_download_task_progress_event();

            tracing::trace!("图片已存在，跳过下载");
            return;
        }

        tracing::trace!("开始下载图片");

        // 网络抖动、JM 临时限流都可能导致单张图片失败。整章因为一张图直接失败代价太大，
        // 这里做两次短退避重试；暂停时该 future 不会被轮询，退避也会随任务一起暂停。
        /// 单张图片下载失败后的最大重试次数。
        const MAX_RETRIES: u32 = 2;
        let mut attempt = 0_u32;
        let (img_data, format) = loop {
            match self.app.get_jm_client().get_img_data_and_format(url).await {
                Ok(data) => break data,
                Err(err) => {
                    if attempt >= MAX_RETRIES {
                        let err_title = "下载图片失败";
                        let message = err.to_message();
                        tracing::error!(err_title, message);
                        return;
                    }
                    attempt += 1;
                    tracing::warn!(attempt, error = ?err, "下载图片失败，准备重试");
                    sleep(Duration::from_secs(u64::from(attempt))).await;
                }
            }
        };
        let img_data_len = img_data.len() as u64;

        tracing::trace!("图片成功下载到内存");

        let save_path = if format == ImageFormat::Gif {
            gif_path
        } else {
            user_format_path
        };

        if let Err(err) = save_img(
            &save_path,
            download_format,
            self.block_num,
            img_data,
            format,
        )
        .await
        {
            let err_title = "保存图片失败";
            let message = err.to_message();
            tracing::error!(err_title, message);
            return;
        }

        tracing::trace!("图片成功保存到磁盘");

        self.app
            .get_download_manager()
            .byte_per_sec
            .fetch_add(img_data_len, Ordering::Relaxed);

        self.download_task
            .downloaded_img_count
            .fetch_add(1, Ordering::Relaxed);

        self.download_task.emit_download_task_progress_event();

        if img_download_interval_sec > 0 {
            sleep(Duration::from_secs(img_download_interval_sec)).await;
        }
    }

    #[instrument(level = "error", skip_all)]
    /// 获取图片下载并发许可，支持取消和暂停。
    async fn acquire_img_permit(
        &self,
        permit: &mut Option<OwnedSemaphorePermit>,
    ) -> ControlFlow<()> {
        tracing::trace!("图片开始排队");

        *permit = match permit.take() {
            Some(permit) => Some(permit),
            None => match self
                .app
                .get_download_manager()
                .img_sem()
                .acquire_owned()
                .await
                .map_err(eyre::Report::from)
            {
                Ok(permit) => Some(permit),
                Err(err) => {
                    let err_title = "获取下载图片的permit失败";
                    let message = err.to_message();
                    tracing::error!(err_title, message);
                    return ControlFlow::Break(());
                }
            },
        };

        ControlFlow::Continue(())
    }

    #[instrument(level = "error", skip_all)]
    /// 响应任务状态变化，暂停或取消图片下载。
    async fn handle_state_change(
        &self,
        permit: &mut Option<OwnedSemaphorePermit>,
        state_receiver: &mut watch::Receiver<DownloadTaskState>,
    ) -> ControlFlow<()> {
        let state = *state_receiver.borrow();
        if state == DownloadTaskState::Paused {
            sleep(Duration::from_millis(100)).await;
            tracing::trace!("图片暂停下载");
            if let Some(permit) = permit.take() {
                drop(permit);
            }
        } else if state == DownloadTaskState::Failed {
            sleep(Duration::from_millis(100)).await;
            tracing::trace!("图片取消下载");
            if let Some(permit) = permit.take() {
                drop(permit);
            }
        }

        ControlFlow::Continue(())
    }

    #[instrument(level = "error", skip_all)]
    /// 响应删除信号并释放并发许可。
    async fn handle_delete_receiver_change(&self, permit: &mut Option<OwnedSemaphorePermit>) {
        if permit.is_some() {
            sleep(Duration::from_millis(100)).await;
        }

        tracing::trace!("图片取消下载");
    }
}

/// 按打散 ID、图片 ID 和文件名计算分块数量。
pub fn calculate_block_num(scramble_id: i64, id: i64, filename: &str) -> u32 {
    if id < scramble_id {
        0
    } else if id < 268_850 {
        10
    } else {
        let x = if id < 421_926 { 10 } else { 8 };
        let s = format!("{id}{filename}");
        let s = utils::md5_hex(&s);
        // md5十六进制字符串一定非空且只包含ASCII字符，直接取最后一个字节即可。
        let mut block_num = u32::from(*s.as_bytes().last().unwrap());
        block_num %= x;
        block_num = block_num * 2 + 2;
        block_num
    }
}

#[instrument(
    level = "error",
    skip_all,
    fields(
        save_path = %save_path.display(),
        download_format = ?download_format,
        block_num = block_num,
        src_format = ?src_format
    )
)]
/// 把下载完成的图片写入目标路径。
async fn save_img(
    save_path: &Path,
    download_format: DownloadFormat,
    block_num: u32,
    src_img_data: Bytes,
    src_format: ImageFormat,
) -> eyre::Result<()> {
    if src_format == ImageFormat::Gif {
        write_atomic(save_path, &src_img_data).await?;
        tracing::trace!("图片成功保存到磁盘");
        return Ok(());
    }

    // 未被分割且源格式与目标格式一致时，原始数据已经是最终文件，直接落盘。
    // 这样能省掉一次解码和一次重新编码，对不需要拼接的旧漫画尤其明显。
    if block_num == 0 && src_format == download_format.to_image_format() {
        write_atomic(save_path, &src_img_data).await?;
        tracing::trace!("图片格式无需转换，直接保存到磁盘");
        return Ok(());
    }

    let current_span = tracing::Span::current();
    // 解码、拼接和编码放到rayon线程池；磁盘写入留在异步运行时，
    // 避免在 rayon 工作线程里做阻塞文件IO，也避免在 Tokio 工作线程里做CPU密集解码。
    let process_img = move || -> eyre::Result<Vec<u8>> {
        let _enter = current_span.enter();
        let mut src_img = image::load_from_memory_with_format(&src_img_data, src_format)
            .wrap_err("解码图片失败")?
            .into_rgb8();

        if block_num != 0 {
            // 原地反转块顺序，省掉第二张完整图片的分配和拷贝
            stitch_img_in_place(&mut src_img, block_num);
        }

        let mut dst_img_data = Vec::new();
        match download_format {
            DownloadFormat::Jpeg => {
                src_img.write_to(&mut Cursor::new(&mut dst_img_data), ImageFormat::Jpeg)?;
            }
            DownloadFormat::Png => {
                let encoder = PngEncoder::new_with_quality(
                    Cursor::new(&mut dst_img_data),
                    png::CompressionType::Best,
                    png::FilterType::default(),
                );
                src_img.write_with_encoder(encoder)?;
            }
            DownloadFormat::Webp => {
                src_img.write_to(&mut Cursor::new(&mut dst_img_data), ImageFormat::WebP)?;
            }
        }

        Ok(dst_img_data)
    };

    let (sender, receiver) = tokio::sync::oneshot::channel::<eyre::Result<Vec<u8>>>();
    rayon::spawn(move || {
        let _ = sender.send(process_img());
    });

    let dst_img_data = receiver.await??;
    write_atomic(save_path, &dst_img_data).await?;
    tracing::trace!("图片成功保存到磁盘");
    Ok(())
}

/// 先写入同目录的 `.part` 文件，再原子重命名到目标路径。
///
/// 这样进程被 kill 时不会留下看起来完整、实际截断的图片；启动清理只需
/// 删除 `.part` 文件，已存在的正式文件可以安全复用。
async fn write_atomic(save_path: &Path, data: &[u8]) -> eyre::Result<()> {
    let extension = save_path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    let temp_path = save_path.with_extension(format!("{extension}.part"));
    tokio::fs::write(&temp_path, data)
        .await
        .wrap_err(format!("保存图片`{}`失败", temp_path.display()))?;
    if let Err(err) = tokio::fs::rename(&temp_path, save_path).await {
        let _ = tokio::fs::remove_file(&temp_path).await;
        return Err(err).wrap_err(format!(
            "将`{}`重命名为`{}`失败",
            temp_path.display(),
            save_path.display()
        ));
    }
    Ok(())
}

/// 原地按原来的“从最后一块到第一块”的顺序重排图片。
///
/// 原实现为每个块计算源/目标行区间并复制到一张新图；这里先整图上下翻转，
/// 再把每个块内部翻转，结果与原实现逐字节一致，但只需要一行交换缓冲。
fn stitch_img_in_place(src_img: &mut RgbImage, block_num: u32) {
    let (width, height) = src_img.dimensions();
    if block_num <= 1 || width == 0 || height == 0 {
        return;
    }

    let remainder_height = height % block_num;
    let block_height = height / block_num;
    let row_bytes = width as usize * 3;
    let data = src_img.as_mut();

    reverse_rows(data, 0, height, row_bytes);

    let mut y = 0;
    for i in 0..block_num {
        let rows = if i == 0 {
            block_height + remainder_height
        } else {
            block_height
        };
        reverse_rows(data, y, rows, row_bytes);
        y += rows;
    }
}

/// 原地反转从`start_row`开始的`rows`行，使用`swap_with_slice`逐行交换。
fn reverse_rows(data: &mut [u8], start_row: u32, rows: u32, row_bytes: usize) {
    if rows <= 1 {
        return;
    }

    let mut top = start_row as usize;
    let mut bottom = top + rows as usize - 1;

    while top < bottom {
        let top_start = top * row_bytes;
        let bottom_start = bottom * row_bytes;
        let (left, right) = data.split_at_mut(bottom_start);
        left[top_start..top_start + row_bytes].swap_with_slice(&mut right[..row_bytes]);
        top += 1;
        bottom -= 1;
    }
}
