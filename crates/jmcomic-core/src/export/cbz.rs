use std::{
    io::Write,
    path::Path,
    sync::{atomic::AtomicU32, Arc},
};

use crate::app::AppHandle;
use crate::events::Event;
use eyre::{eyre, OptionExt, WrapErr};
use rayon::iter::{IntoParallelIterator, ParallelIterator};
use tracing::instrument;
use zip::{write::SimpleFileOptions, ZipWriter};

use crate::{
    config::ExportSkipMode,
    events::ExportCbzEvent,
    export::{
        get_downloaded_chapters, get_downloaded_chapters_by_ids, get_image_paths,
        ComicExportLockGuard, ExportFormat,
    },
    extensions::{AppHandleExt, EyreReportToMessage},
    types::{ChapterInfo, Comic, ComicInfo},
};

/// CBZ 导出错误事件守卫，在提前返回或 panic 时补发失败事件。
struct CbzErrorEventGuard {
    uuid: String,
    app: AppHandle,
    success: bool,
}

impl Drop for CbzErrorEventGuard {
    /// 离开作用域时释放 CBZ 导出锁。
    fn drop(&mut self) {
        if self.success {
            return;
        }

        let uuid = self.uuid.clone();
        let _ = ExportCbzEvent::Error { uuid }.emit(&self.app);
    }
}

#[allow(clippy::cast_possible_wrap)]
#[allow(clippy::cast_possible_truncation)]
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
/// 把整本漫画导出为 CBZ。
pub fn cbz(app: &AppHandle, comic: &Comic) -> eyre::Result<()> {
    let comic_id = comic.id;
    let comic_title = &comic.name;
    let export_lock = app.get_export_lock().clone();

    if !export_lock.try_acquire(comic_id) {
        return Err(eyre!("漫画`{comic_title}`正在导出，请稍后再试"));
    }

    let _guard = ComicExportLockGuard {
        lock: export_lock.clone(),
        comic_id,
    };

    let skip_mode = app.get_config().read().export_skip_mode;
    let downloaded_chapters = get_downloaded_chapters(&comic.chapter_infos);

    cbz_internal(app, comic, downloaded_chapters, skip_mode)
}

#[allow(clippy::cast_possible_wrap)]
#[allow(clippy::cast_possible_truncation)]
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
/// 把指定章节导出为 CBZ。
pub fn cbz_chapters(app: &AppHandle, comic: &Comic, chapter_ids: Vec<i64>) -> eyre::Result<()> {
    let comic_id = comic.id;
    let comic_title = &comic.name;
    let export_lock = app.get_export_lock().clone();

    if !export_lock.try_acquire(comic_id) {
        return Err(eyre!("漫画`{comic_title}`正在导出，请稍后再试"));
    }

    let _guard = ComicExportLockGuard {
        lock: export_lock.clone(),
        comic_id,
    };

    let downloaded_chapters = get_downloaded_chapters_by_ids(&comic.chapter_infos, &chapter_ids);
    cbz_internal(app, comic, downloaded_chapters, ExportSkipMode::None)
}

#[allow(clippy::cast_possible_wrap)]
#[allow(clippy::cast_possible_truncation)]
#[allow(clippy::too_many_lines)]
#[instrument(level = "error", skip_all, fields(skip_mode = ?skip_mode))]
/// CBZ 导出的内部实现。
fn cbz_internal(
    app: &AppHandle,
    comic: &Comic,
    downloaded_chapters: Vec<ChapterInfo>,
    skip_mode: ExportSkipMode,
) -> eyre::Result<()> {
    // 生成格式化的xml
    let cfg = yaserde::ser::Config {
        perform_indent: true,
        ..Default::default()
    };
    let event_uuid = uuid::Uuid::new_v4().to_string();
    // 发送开始导出cbz事件
    let _ = ExportCbzEvent::Start {
        uuid: event_uuid.clone(),
        comic_title: comic.name.clone(),
        total: downloaded_chapters.len() as u32,
    }
    .emit(app);
    // 如果success为false，drop时发送Error事件
    let mut error_event_guard = CbzErrorEventGuard {
        uuid: event_uuid.clone(),
        app: app.clone(),
        success: false,
    };
    // 用来记录导出进度
    let current = Arc::new(AtomicU32::new(0));

    let extension = ExportFormat::Cbz.extension();
    let comic_export_dir = comic
        .get_comic_export_dir(app)
        .wrap_err("获取导出目录失败")?;
    let cbz_export_dir = comic_export_dir.join(extension);
    // 保证导出目录存在
    std::fs::create_dir_all(&cbz_export_dir)
        .wrap_err(format!("创建目录`{}`失败", cbz_export_dir.display()))?;
    // 先把封面拷贝到导出目录(如果有)
    if let Err(err) = copy_cover(comic, &cbz_export_dir) {
        let err_title = "将封面拷贝到导出目录失败";
        let message = err.to_message();
        tracing::error!(err_title, message);
    }
    // 并发处理
    let current_span = tracing::Span::current();
    let downloaded_chapters = downloaded_chapters.into_par_iter();
    downloaded_chapters.try_for_each(|mut chapter_info| -> eyre::Result<()> {
        let _enter = current_span.enter();
        let span = tracing::error_span!(
            "export_cbz_rayon",
            comic_id = comic.id,
            comic_title = comic.name,
            chapter_id = chapter_info.chapter_id,
            chapter_title = chapter_info.chapter_title
        );
        let _enter = span.enter();

        // 获取导出路径
        let chapter_download_dir = chapter_info
            .chapter_download_dir
            .as_ref()
            .ok_or_eyre("`chapter_download_dir`字段为`None`")?;
        let chapter_download_dir_name = chapter_info
            .get_chapter_download_dir_name()
            .wrap_err("获取章节下载目录名失败")?;
        let chapter_relative_dir = chapter_info
            .get_chapter_relative_dir(comic)
            .wrap_err("获取章节相对目录失败")?;
        let chapter_export_dir = match chapter_relative_dir.parent() {
            Some(parent) => cbz_export_dir.join(parent),
            None => cbz_export_dir.clone(),
        };

        // 保证导出目录存在
        std::fs::create_dir_all(&chapter_export_dir)
            .wrap_err(format!("创建目录`{}`失败", chapter_export_dir.display()))?;

        let zip_path = chapter_export_dir.join(format!("{chapter_download_dir_name}.{extension}"));

        // 跳过逻辑
        let should_skip = match skip_mode {
            ExportSkipMode::SkipExported if chapter_info.is_cbz_exported => true,
            ExportSkipMode::SkipExisting if zip_path.exists() => true,
            _ => false,
        };

        if should_skip {
            // 更新进度
            let current = current.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            let _ = ExportCbzEvent::Progress {
                uuid: event_uuid.clone(),
                current,
            }
            .emit(app);
            return Ok(());
        }

        // 生成ComicInfo
        let comic_info = ComicInfo::from(comic, &chapter_info);
        // 序列化ComicInfo为xml
        let comic_info_xml = yaserde::ser::to_string_with_config(&comic_info, &cfg)
            .map_err(|err_msg| eyre!("序列化`ComicInfo.xml`失败: {err_msg}"))?; // coverage-exclude: ComicInfo 结构固定，序列化失败不可达

        // 创建cbz文件
        let zip_file = std::fs::File::create(&zip_path)
            .wrap_err(format!("创建文件`{}`失败", zip_path.display()))?;
        // BufWriter 减少小写入次数；图片本身已经压缩，ZIP 内直接使用 Stored，
        // 避免对 JPEG/WebP/PNG 再做一次无意义的 Deflate 压缩，导出CPU占用会明显下降。
        let mut zip_writer = ZipWriter::new(std::io::BufWriter::new(zip_file));
        let image_options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        // 把ComicInfo.xml写入cbz
        zip_writer
            .start_file("ComicInfo.xml", SimpleFileOptions::default())
            .wrap_err(format!("在`{}`创建`ComicInfo.xml`失败", zip_path.display()))?;
        zip_writer
            .write_all(comic_info_xml.as_bytes())
            .wrap_err("写入`ComicInfo.xml`失败")?;

        let image_paths = get_image_paths(chapter_download_dir, false).wrap_err(format!(
            "获取`{}`中的图片失败",
            chapter_download_dir.display()
        ))?;

        for image_path in image_paths {
            let filename = image_path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_eyre(format!("获取`{}`的文件名失败", image_path.display()))?;
            // 将文件写入cbz
            zip_writer
                .start_file(filename, image_options)
                .wrap_err(format!("在`{}`创建`{filename}`失败", zip_path.display()))?;
            let mut file = std::fs::File::open(&image_path)
                .wrap_err(format!("打开`{}`失败", image_path.display()))?;
            std::io::copy(&mut file, &mut zip_writer).wrap_err(format!(
                "将`{}`写入`{}`失败",
                image_path.display(),
                zip_path.display()
            ))?;
        }

        let mut buffered_writer = zip_writer
            .finish()
            .wrap_err(format!("关闭`{}`失败", zip_path.display()))?;
        buffered_writer
            .flush()
            .wrap_err(format!("刷新`{}`失败", zip_path.display()))?;

        // 更新章节导出状态
        chapter_info.is_cbz_exported = true;
        chapter_info.save_chapter_metadata()?;

        // 更新导出cbz的进度
        let current = current.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        // 发送导出cbz进度事件
        let _ = ExportCbzEvent::Progress {
            uuid: event_uuid.clone(),
            current,
        }
        .emit(app);

        Ok(())
    })?;
    // 标记为成功，后面drop时就不会发送Error事件
    error_event_guard.success = true;
    // 发送导出cbz完成事件
    let _ = ExportCbzEvent::End {
        uuid: event_uuid,
        comic_id: comic.id,
        chapter_export_dir: cbz_export_dir,
    }
    .emit(app);

    Ok(())
}

#[instrument(
    level = "error",
    skip_all,
    fields(
        comic_id = comic.id,
        comic_title = comic.name,
        chapter_export_dir = %chapter_export_dir.display()
    )
)]
/// 把封面复制到导出目录。
fn copy_cover(comic: &Comic, chapter_export_dir: &Path) -> eyre::Result<()> {
    let src_cover_path = comic.get_cover_path().wrap_err("获取封面路径失败")?;
    let cover_filename = src_cover_path
        .file_name()
        .ok_or_eyre("获取封面的文件名失败")?;

    if src_cover_path.exists() {
        let dst_cover_path = chapter_export_dir.join(cover_filename);
        std::fs::copy(src_cover_path, dst_cover_path)?;
    }

    Ok(())
}

/// 深度覆盖：导出锁占用与封面缺失。
#[cfg(test)]
mod deep_coverage_tests {
    use super::*;
    use crate::{
        test_support::TestApp,
        types::{ChapterInfo, Comic},
    };

    /// 构造带真实图片、但没有封面的漫画。
    fn prepare(app: &TestApp, id: i64) -> Comic {
        let comic_dir = app.download_dir().join(format!("导出漫画{id}"));
        let chapter_dir = comic_dir.join("第1话");
        std::fs::create_dir_all(&chapter_dir).unwrap();
        let image = image::RgbImage::from_pixel(2, 2, image::Rgb([1, 2, 3]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(image)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        std::fs::write(chapter_dir.join("1.jpg"), &bytes).unwrap();

        let mut comic = Comic {
            id,
            name: format!("导出漫画{id}"),
            comic_download_dir: Some(comic_dir),
            ..Default::default()
        };
        comic.chapter_infos.push(ChapterInfo {
            chapter_id: 1,
            chapter_title: "第1话".to_string(),
            order: 1,
            is_downloaded: Some(true),
            chapter_download_dir: Some(chapter_dir),
            ..Default::default()
        });
        comic
    }

    /// 导出锁被占用时两种入口都立即失败；封面缺失时只记录日志。
    #[test]
    fn cbz导出覆盖锁占用与封面缺失() {
        let app = TestApp::new();
        let comic = prepare(&app, 910);
        assert!(app.app.get_export_lock().try_acquire(comic.id));
        assert!(cbz(&app.app, &comic).is_err());
        assert!(cbz_chapters(&app.app, &comic, vec![1]).is_err());
        app.app.get_export_lock().release(comic.id);

        let result = cbz(&app.app, &comic);
        assert!(result.is_ok(), "缺少封面不应导致失败: {result:?}");
        assert!(app
            .export_dir()
            .join("导出漫画910/cbz/第1话.cbz")
            .exists());
    }
}

/// 深度覆盖：扁平目录、封面拷贝失败与 ComicInfo 序列化分支。
#[cfg(test)]
mod deep_coverage_extra_tests {
    use super::*;
    use crate::{
        test_support::TestApp,
        types::{ChapterInfo, Comic},
    };

    /// 构造指定章节目录的漫画。
    fn prepare_with_dir(app: &TestApp, id: i64, flat: bool) -> Comic {
        let comic_dir = app.download_dir().join(format!("导出漫画{id}"));
        let chapter_dir = if flat {
            comic_dir.clone()
        } else {
            comic_dir.join("第1话")
        };
        std::fs::create_dir_all(&chapter_dir).unwrap();
        let image = image::RgbImage::from_pixel(2, 2, image::Rgb([1, 2, 3]));
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(image)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Jpeg,
            )
            .unwrap();
        std::fs::write(chapter_dir.join("1.jpg"), &bytes).unwrap();

        let mut comic = Comic {
            id,
            name: format!("导出漫画{id}"),
            comic_download_dir: Some(comic_dir),
            ..Default::default()
        };
        comic.chapter_infos.push(ChapterInfo {
            chapter_id: 1,
            chapter_title: "第1话".to_string(),
            order: 1,
            is_downloaded: Some(true),
            chapter_download_dir: Some(chapter_dir),
            ..Default::default()
        });
        comic
    }

    /// 章节相对目录没有父级时直接导出到 cbz 根目录；封面是目录时只记录错误继续导出。
    #[test]
    fn cbz导出覆盖扁平目录与封面拷贝失败() {
        let app = TestApp::new();
        // 扁平目录：章节下载目录就是漫画目录，导出文件直接落在 cbz 根目录下。
        let comic = prepare_with_dir(&app, 911, true);
        let result = cbz(&app.app, &comic);
        assert!(result.is_ok(), "扁平目录导出不应失败: {result:?}");
        assert!(app
            .export_dir()
            .join("导出漫画911/cbz/导出漫画911.cbz")
            .exists());

        // 封面路径被目录占用，copy_cover 失败只记录日志，不影响章节导出。
        let comic2 = prepare_with_dir(&app, 912, false);
        let cover = comic2.comic_download_dir.clone().unwrap().join("cover.jpg");
        std::fs::create_dir_all(&cover).unwrap();
        let result = cbz(&app.app, &comic2);
        assert!(result.is_ok(), "封面拷贝失败不应中断导出: {result:?}");
        assert!(app
            .export_dir()
            .join("导出漫画912/cbz/第1话.cbz")
            .exists());
    }
}
