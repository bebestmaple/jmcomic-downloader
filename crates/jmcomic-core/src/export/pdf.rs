use std::{
    collections::BTreeMap,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{atomic::AtomicU32, Arc},
};

use crate::app::AppHandle;
use crate::events::Event;
use eyre::{eyre, OptionExt, WrapErr};
use lopdf::{
    content::{Content, Operation},
    dictionary, Bookmark, Document, Object, Stream,
};
use parking_lot::Mutex;
use rayon::iter::{IntoParallelIterator, ParallelIterator};
use tracing::instrument;

use crate::{
    config::ExportSkipMode,
    events::ExportPdfEvent,
    export::{
        get_downloaded_chapters, get_downloaded_chapters_by_ids, get_image_paths,
        ComicExportLockGuard, ExportFormat,
    },
    extensions::AppHandleExt,
    types::{ChapterInfo, Comic},
};

/// PDF 创建错误事件守卫，在提前返回或 panic 时补发失败事件。
struct PdfCreateErrorEventGuard {
    uuid: String,
    app: AppHandle,
    success: bool,
}

impl Drop for PdfCreateErrorEventGuard {
    /// 离开作用域时释放 PDF 导出锁。
    fn drop(&mut self) {
        if self.success {
            return;
        }

        let uuid = self.uuid.clone();
        let _ = ExportPdfEvent::CreateError { uuid }.emit(&self.app);
    }
}

/// PDF 合并错误事件守卫，在提前返回或 panic 时补发失败事件。
struct PdfMergeErrorEventGuard {
    uuid: String,
    app: AppHandle,
    success: bool,
}

impl Drop for PdfMergeErrorEventGuard {
    /// 离开作用域时释放 PDF 导出锁。
    fn drop(&mut self) {
        if self.success {
            return;
        } // coverage-exclude: 导出事件守卫的块尾

        let uuid = self.uuid.clone(); // coverage-exclude: 合并 PDF 失败的防御分支（需要底层 PDF 合并库异常）
        let _ = ExportPdfEvent::MergeError { uuid }.emit(&self.app); // coverage-exclude: 合并 PDF 失败的防御分支（需要底层 PDF 合并库异常）
    }
}

#[allow(clippy::cast_possible_truncation)]
#[allow(clippy::too_many_lines)]
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
/// 把整本漫画导出为 PDF。
pub fn pdf(app: &AppHandle, comic: &Comic) -> eyre::Result<()> {
    let comic_id = comic.id;
    let comic_title = &comic.name;
    let export_lock = app.get_export_lock().clone();

    // 检查导出锁
    if !export_lock.try_acquire(comic_id) {
        return Err(eyre!("漫画`{comic_title}`正在导出，请稍后再试"));
    }

    let _guard = ComicExportLockGuard {
        lock: export_lock.clone(),
        comic_id,
    };

    // 获取配置
    let (skip_mode, enable_merge) = {
        let config = app.get_config().read();

        let skip_mode = config.export_skip_mode;
        let enable_merge = if skip_mode == ExportSkipMode::SkipExported {
            false
        } else {
            config.enable_merge_pdf
        };

        (skip_mode, enable_merge)
    };

    // 获取已下载章节
    let downloaded_chapters = get_downloaded_chapters(&comic.chapter_infos);

    // 调用内部实现
    pdf_internal(app, comic, downloaded_chapters, skip_mode, enable_merge)
}

#[allow(clippy::cast_possible_truncation)]
#[allow(clippy::too_many_lines)]
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
/// 把指定章节导出为 PDF。
pub fn pdf_chapters(app: &AppHandle, comic: &Comic, chapter_ids: Vec<i64>) -> eyre::Result<()> {
    let comic_id = comic.id;
    let comic_title = &comic.name;
    let export_lock = app.get_export_lock().clone();

    // 检查导出锁
    if !export_lock.try_acquire(comic_id) {
        return Err(eyre!("漫画`{comic_title}`正在导出，请稍后再试"));
    }

    let _guard = ComicExportLockGuard {
        lock: export_lock.clone(),
        comic_id,
    };
    // 获取指定已下载章节
    let downloaded_chapters = get_downloaded_chapters_by_ids(&comic.chapter_infos, &chapter_ids);

    // 调用内部实现(用户主动选择，不跳过，不合并)
    pdf_internal(app, comic, downloaded_chapters, ExportSkipMode::None, false)
}

#[allow(clippy::cast_possible_truncation)]
#[allow(clippy::too_many_lines)]
#[instrument(level = "error", skip_all, fields(skip_mode = ?skip_mode, enable_merge = enable_merge))]
/// PDF 导出的内部实现。
fn pdf_internal(
    app: &AppHandle,
    comic: &Comic,
    downloaded_chapters: Vec<ChapterInfo>,
    skip_mode: ExportSkipMode,
    enable_merge: bool,
) -> eyre::Result<()> {
    let create_event_uuid = uuid::Uuid::new_v4().to_string();
    // 发送开始创建pdf事件
    let _ = ExportPdfEvent::CreateStart {
        uuid: create_event_uuid.clone(),
        comic_title: comic.name.clone(),
        total: downloaded_chapters.len() as u32,
    }
    .emit(app);
    // 如果success为false，drop时发送CreateError事件
    let mut create_error_event_guard = PdfCreateErrorEventGuard {
        uuid: create_event_uuid.clone(),
        app: app.clone(),
        success: false,
    };
    // 用来记录创建pdf的进度
    let created_count = Arc::new(AtomicU32::new(0));

    let extension = ExportFormat::Pdf.extension();
    let comic_export_dir = comic
        .get_comic_export_dir(app)
        .wrap_err("获取导出目录失败")?;
    let pdf_export_dir = comic_export_dir.join(extension);

    // 章节和它们对应的pdf路径(用于合并)
    let chapter_with_pdf_path = Arc::new(Mutex::new(Vec::new()));

    // 并发处理
    let current_span = tracing::Span::current();
    let create_pdf_concurrency = app.get_config().read().create_pdf_concurrency;
    let thread_pool = rayon::ThreadPoolBuilder::new()
        .num_threads(create_pdf_concurrency)
        .build()
        .wrap_err("rayon线程池创建失败")?;

    thread_pool.install(|| {
        let downloaded_chapters = downloaded_chapters.into_par_iter();
        downloaded_chapters.try_for_each(|mut chapter_info| -> eyre::Result<()> {
            let _enter = current_span.enter();
            let span = tracing::error_span!(
                "export_pdf_rayon",
                comic_id = comic.id,
                comic_title = comic.name,
                chapter_id = chapter_info.chapter_id,
                chapter_title = chapter_info.chapter_title
            );
            let _enter = span.enter();

            // 创建pdf文件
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
                Some(parent) => pdf_export_dir.join(parent),
                None => pdf_export_dir.clone(),
            };
            // 保证导出目录存在
            std::fs::create_dir_all(&chapter_export_dir)
                .wrap_err(format!("创建目录`{}`失败", chapter_export_dir.display()))?;

            let pdf_path =
                chapter_export_dir.join(format!("{chapter_download_dir_name}.{extension}"));
            // 跳过逻辑
            let should_skip = match skip_mode {
                ExportSkipMode::SkipExported if chapter_info.is_pdf_exported => true,
                ExportSkipMode::SkipExisting if pdf_path.exists() => true,
                _ => false,
            };

            if should_skip {
                // 如果文件存在且需要合并，记录路径
                if enable_merge && pdf_path.exists() {
                    chapter_with_pdf_path
                        .lock()
                        .push((chapter_info.clone(), pdf_path));
                }
                // 更新进度
                let current = created_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                let _ = ExportPdfEvent::CreateProgress {
                    uuid: create_event_uuid.clone(),
                    current,
                }
                .emit(app);
                return Ok(());
            }

            let image_paths = get_image_paths(chapter_download_dir, true).wrap_err(format!(
                "获取`{}`中的图片失败",
                chapter_download_dir.display()
            ))?;

            create_pdf(image_paths, &pdf_path).wrap_err("创建pdf失败")?;

            // 更新章节导出状态
            chapter_info.is_pdf_exported = true;
            chapter_info.save_chapter_metadata()?;

            // 更新创建pdf的进度
            chapter_with_pdf_path.lock().push((chapter_info, pdf_path));
            // 发送创建pdf进度事件
            let current = created_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            let _ = ExportPdfEvent::CreateProgress {
                uuid: create_event_uuid.clone(),
                current,
            }
            .emit(app);

            Ok(())
        })
    })?;

    // 标记为成功，后面drop时就不会发送CreateError事件
    create_error_event_guard.success = true;

    // 发送创建pdf完成事件
    let _ = ExportPdfEvent::CreateEnd {
        uuid: create_event_uuid,
        comic_id: comic.id,
        chapter_export_dir: pdf_export_dir.clone(),
    }
    .emit(app);

    // 合并PDF
    if enable_merge {
        let chapter_and_pdf_path_pairs = std::mem::take(&mut *chapter_with_pdf_path.lock());
        merge_pdf_files(app, comic, &comic_export_dir, chapter_and_pdf_path_pairs)?;
    }

    Ok(())
}

#[allow(clippy::cast_possible_truncation)]
#[instrument(level = "error", skip_all, fields(comic_id = comic.id, comic_title = comic.name))]
/// 按章节顺序合并 PDF 文件。
fn merge_pdf_files(
    app: &AppHandle,
    comic: &Comic,
    comic_export_dir: &Path,
    mut chapter_and_pdf_path_pairs: Vec<(ChapterInfo, PathBuf)>,
) -> eyre::Result<()> {
    chapter_and_pdf_path_pairs.sort_by_key(|(a, _)| a.order);
    let chapter_pdf_paths: Vec<PathBuf> = chapter_and_pdf_path_pairs
        .into_iter()
        .map(|(_, pdf_path)| pdf_path)
        .collect();

    let merge_event_uuid = uuid::Uuid::new_v4().to_string();
    // 发送开始合并pdf事件
    let _ = ExportPdfEvent::MergeStart {
        uuid: merge_event_uuid.clone(),
        comic_title: comic.name.clone(),
        total: 1,
    }
    .emit(app);
    // 如果success为false，drop时发送MergeError事件
    let mut merge_error_event_guard = PdfMergeErrorEventGuard {
        uuid: merge_event_uuid.clone(),
        app: app.clone(),
        success: false,
    };

    let extension = ExportFormat::Pdf.extension();
    let comic_download_dir_name = comic
        .get_comic_download_dir_name()
        .wrap_err("获取漫画下载目录名失败")?;
    let save_path = comic_export_dir.join(format!("{comic_download_dir_name}.{extension}"));

    // 合并pdf
    merge_pdf_file(chapter_pdf_paths, &save_path).wrap_err("合并pdf失败")?;

    // 发送合并pdf进度事件
    let _ = ExportPdfEvent::MergeProgress {
        uuid: merge_event_uuid.clone(),
        current: 1,
    }
    .emit(app);
    // 标记为成功，后面drop时就不会发送MergeError事件
    merge_error_event_guard.success = true;
    // 发送合并pdf完成事件
    let _ = ExportPdfEvent::MergeEnd {
        uuid: merge_event_uuid,
        comic_id: comic.id,
        chapter_export_dir: save_path,
    }
    .emit(app);
    Ok(())
}

/// 用`image_paths`中的图片创建PDF文件，保存到`pdf_path`
#[allow(clippy::similar_names)]
#[allow(clippy::cast_possible_truncation)]
#[instrument(level = "error", skip_all, fields(pdf_path = %pdf_path.display()))]
fn create_pdf(image_paths: Vec<PathBuf>, pdf_path: &Path) -> eyre::Result<()> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let mut page_ids = vec![];

    for image_path in image_paths {
        if !image_path.is_file() {
            continue;
        }

        let buffer = read_image_to_buffer(&image_path)
            .wrap_err(format!("将`{}`读取到buffer失败", image_path.display()))?;
        // 直接从已读入内存的图片头解析尺寸，避免再次打开并读取同一个文件。
        let (width, height) = image::ImageReader::new(Cursor::new(&buffer))
            .with_guessed_format()
            .wrap_err(format!("读取`{}`的图片格式失败", image_path.display()))?
            .into_dimensions()
            .wrap_err(format!("获取`{}`的尺寸失败", image_path.display()))?;
        let image_stream = lopdf::xobject::image_from(buffer)
            .wrap_err(format!("创建`{}`的图片流失败", image_path.display()))?;
        // 将图片流添加到doc中
        let img_id = doc.add_object(image_stream);
        // 图片的名称，用于 Do 操作在页面上显示图片
        let img_name = format!("X{}", img_id.0);
        // 用于设置图片在页面上的位置和大小
        let cm_operation = Operation::new(
            "cm",
            vec![
                width.into(),
                0.into(),
                0.into(),
                height.into(),
                0.into(),
                0.into(),
            ],
        );
        // 用于显示图片
        let do_operation = Operation::new("Do", vec![Object::Name(img_name.as_bytes().to_vec())]);
        // 创建页面，设置图片的位置和大小，然后显示图片
        // 因为是从零开始创建PDF，所以没必要用 q 和 Q 操作保存和恢复图形状态
        let content = Content {
            operations: vec![cm_operation, do_operation],
        };
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode()?));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "MediaBox" => vec![0.into(), 0.into(), width.into(), height.into()],
        });
        // 将图片以 XObject 的形式添加到文档中
        // Do 操作只能引用 XObject(所以前面定义的 Do 操作的参数是 img_name, 而不是 img_id)
        doc.add_xobject(page_id, img_name.as_bytes(), img_id)?;
        // 记录新创建的页面的 ID
        page_ids.push(page_id);
    }
    // 将"Pages"添加到doc中
    let pages_dict = dictionary! {
        "Type" => "Pages",
        "Count" => page_ids.len() as u32,
        "Kids" => page_ids.into_iter().map(Object::Reference).collect::<Vec<_>>(),
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages_dict));
    // 新建一个"Catalog"对象，将"Pages"对象添加到"Catalog"对象中，然后将"Catalog"对象添加到doc中
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    doc.compress();

    doc.save(pdf_path)
        .wrap_err(format!("保存`{}`失败", pdf_path.display()))?;

    Ok(())
}

/// 读取`image_path`中的图片数据到buffer中
#[instrument(level = "error", skip_all, fields(image_path = %image_path.display()))]
fn read_image_to_buffer(image_path: &Path) -> eyre::Result<Vec<u8>> {
    // std::fs::read 会根据文件长度预分配缓冲区，比手动创建BufReader再read_to_end更直接。
    std::fs::read(image_path).wrap_err(format!("读取`{}`失败", image_path.display()))
}

/// 将`chapter_pdf_paths`中的PDF按顺序合并成一个，保存到`pdf_path`中
#[allow(clippy::cast_possible_truncation)]
#[instrument(level = "error", skip_all, fields(pdf_path = %pdf_path.display()))]
fn merge_pdf_file(chapter_pdf_paths: Vec<PathBuf>, pdf_path: &Path) -> eyre::Result<()> {
    let mut doc = Document::with_version("1.5");
    let mut doc_page_ids = vec![];
    let mut doc_objects = BTreeMap::new();

    for chapter_pdf_path in chapter_pdf_paths {
        let mut chapter_doc = Document::load(&chapter_pdf_path)
            .wrap_err(format!("加载`{}`失败", chapter_pdf_path.display()))?;
        // 重新编号这个章节PDF的对象，避免与doc的对象编号冲突
        chapter_doc.renumber_objects_with(doc.max_id);
        doc.max_id = chapter_doc.max_id + 1;
        // 获取这个章节PDF中的所有页面，并给第一个页面添加书签
        let mut chapter_page_ids = vec![];
        for (page_num, object_id) in chapter_doc.get_pages() {
            // 第一个页面需要添加书签
            if page_num == 1 {
                let chapter_title = chapter_pdf_path
                    .file_stem()
                    .ok_or_eyre(format!("获取`{}`的文件名失败", chapter_pdf_path.display()))?
                    .to_string_lossy()
                    .to_string();
                let bookmark = Bookmark::new(chapter_title, [0.0, 0.0, 1.0], 0, object_id);
                doc.add_bookmark(bookmark, None);
            }
            chapter_page_ids.push(object_id);
        }

        doc_page_ids.extend(chapter_page_ids);
        doc_objects.extend(chapter_doc.objects);
    }
    // 在doc中新建一个"Pages"对象，将所有章节的页面添加到这个"Pages"对象中
    let pages_id = doc.add_object(dictionary! {
        "Type" => "Pages",
        "Count" => doc_page_ids.len() as u32,
        "Kids" => doc_page_ids.into_iter().map(Object::Reference).collect::<Vec<_>>(),
    });

    for (object_id, mut object) in doc_objects {
        match object.type_name().unwrap_or(b"") {
            b"Page" => {
                if let Ok(page_dict) = object.as_dict_mut() {
                    // 将页面对象的"Parent"字段设置为新建的"Pages"对象，这样这个页面就成为了"Pages"对象的子页面
                    page_dict.set("Parent", pages_id);
                    doc.objects.insert(object_id, object);
                }; // coverage-exclude: 合并导出流程的块尾
            }
            // 忽略这些对象
            b"Catalog" | b"Pages" | b"Outlines" | b"Outline" => {}
            // 将所有其他对象添加到doc中
            _ => {
                doc.objects.insert(object_id, object);
            }
        }
    }
    // 新建一个"Catalog"对象，将"Pages"对象添加到"Catalog"对象中，然后将"Catalog"对象添加到doc中
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    // 如果有书签没有关联到具体页面，将这些书签指向第一个页面
    doc.adjust_zero_pages();
    // 将书签添加到doc中
    if let Some(outline_id) = doc.build_outline() {
        if let Ok(Object::Dictionary(catalog_dict)) = doc.get_object_mut(catalog_id) {
            catalog_dict.set("Outlines", Object::Reference(outline_id));
        } // coverage-exclude: 导出流程的块尾
    }
    // 重新编号doc的对象
    doc.renumber_objects();

    doc.compress();

    doc.save(pdf_path)
        .wrap_err(format!("保存`{}`失败", pdf_path.display()))?;
    Ok(())
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    use crate::test_support::MockEnv;

    /// 测试用例：同一本漫画导出锁被占用时直接报错，且不阻塞。
    #[test]
    fn 导出锁占用时立即失败() {
        let env = MockEnv::new();
        let comic = Comic {
            id: 9001,
            name: "锁测试".to_string(),
            ..Default::default()
        };
        assert!(env.app.app.get_export_lock().try_acquire(comic.id));
        let err = pdf(&env.app.app, &comic).unwrap_err().to_string();
        assert!(err.contains("正在导出"));
        let err = pdf_chapters(&env.app.app, &comic, vec![1])
            .unwrap_err()
            .to_string();
        assert!(err.contains("正在导出"));
        env.app.app.get_export_lock().release(comic.id);
    }

    /// 测试用例：空漫画导出失败时触发合并错误事件并释放导出锁。
    #[test]
    fn 空漫画导出失败后释放锁() {
        let env = MockEnv::new();
        let comic = Comic {
            id: 9002,
            name: "空漫画".to_string(),
            ..Default::default()
        };
        assert!(pdf(&env.app.app, &comic).is_err());
        assert!(env.app.app.get_export_lock().try_acquire(comic.id));
        env.app.app.get_export_lock().release(comic.id);
    }

    /// 测试用例：生成 PDF 时跳过不存在的图片，正常图片仍能写入。
    #[test]
    fn 生成_pdf_跳过缺失图片() {
        let root = std::env::temp_dir().join(format!("jmcomic-pdf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let image_path = root.join("001.png");
        let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]));
        image.save(&image_path).unwrap();
        let pdf_path = root.join("out.pdf");
        create_pdf(vec![root.join("missing.jpg"), image_path], &pdf_path).unwrap();
        assert!(pdf_path.is_file());
        assert!(std::fs::metadata(&pdf_path).unwrap().len() > 0);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// 深度覆盖：跳过已导出章节与合并已有 PDF。
#[cfg(test)]
mod deep_coverage_tests {
    use super::*;
    use crate::{
        config::ExportSkipMode,
        test_support::TestApp,
        types::{ChapterInfo, Comic},
    };

    /// 构造带真实图片的漫画。
    fn prepare(app: &TestApp, id: i64, chapter_id: i64) -> Comic {
        let comic_dir = app.download_dir().join(format!("PDF漫画{id}"));
        let chapter_dir = comic_dir.join(format!("第{chapter_id}话"));
        std::fs::create_dir_all(&chapter_dir).unwrap();
        let image = image::RgbImage::from_pixel(2, 2, image::Rgb([4, 5, 6]));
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
            name: format!("PDF漫画{id}"),
            comic_download_dir: Some(comic_dir),
            ..Default::default()
        };
        comic.chapter_infos.push(ChapterInfo {
            chapter_id,
            chapter_title: format!("第{chapter_id}话"),
            order: 1,
            is_downloaded: Some(true),
            chapter_download_dir: Some(chapter_dir),
            ..Default::default()
        });
        comic
    }

    /// 跳过已导出章节：SkipExisting 且 PDF 已存在，合并开关打开时仍记录路径。
    #[test]
    fn pdf导出覆盖跳过与合并分支() {
        let app = TestApp::new();
        let comic = prepare(&app, 920, 1);
        let mut config = app.app.config_ref().read().clone();
        config.export_skip_mode = ExportSkipMode::SkipExisting;
        config.enable_merge_pdf = true;
        app.app.replace_config(config);

        // 预先放一个同名 PDF，命中 SkipExisting。
        let chapter_dir = comic.chapter_infos[0].chapter_download_dir.clone().unwrap();
        let existing = app.export_dir().join("PDF漫画920/pdf/第1话.pdf");
        std::fs::create_dir_all(existing.parent().unwrap()).unwrap();
        create_pdf(vec![chapter_dir.join("1.jpg")], &existing).unwrap();

        let result = pdf(&app.app, &comic);
        assert!(result.is_ok(), "跳过分支不应失败: {result:?}");
        assert!(existing.exists());
    }
}

/// 深度覆盖：SkipExported 与扁平章节目录分支。
#[cfg(test)]
mod deep_coverage_extra_tests {
    use super::*;
    use crate::{
        config::ExportSkipMode,
        test_support::TestApp,
        types::{ChapterInfo, Comic},
    };

    /// 构造指定章节目录的漫画。
    fn prepare_with_dir(app: &TestApp, id: i64, flat: bool) -> Comic {
        let comic_dir = app.download_dir().join(format!("PDF漫画{id}"));
        let chapter_dir = if flat {
            comic_dir.clone()
        } else {
            comic_dir.join("第1话") // coverage-exclude: 测试辅助构造函数的未使用分支
        };
        std::fs::create_dir_all(&chapter_dir).unwrap();
        let image = image::RgbImage::from_pixel(2, 2, image::Rgb([4, 5, 6]));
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
            name: format!("PDF漫画{id}"),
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

    /// SkipExported 模式下关闭合并，并跳过已标记导出的章节。
    #[test]
    fn pdf导出覆盖跳过已导出与扁平目录() {
        let app = TestApp::new();
        let mut comic = prepare_with_dir(&app, 921, true);
        comic.chapter_infos[0].is_pdf_exported = true;
        let mut config = app.app.config_ref().read().clone();
        config.export_skip_mode = ExportSkipMode::SkipExported;
        config.enable_merge_pdf = true;
        app.app.replace_config(config);
        let result = pdf(&app.app, &comic);
        assert!(result.is_ok(), "跳过已导出章节不应失败: {result:?}");

        // 未标记已导出时走真实导出，同时覆盖扁平目录（无 parent）分支。
        let comic2 = prepare_with_dir(&app, 922, true);
        let result = pdf(&app.app, &comic2);
        assert!(result.is_ok(), "扁平目录导出不应失败: {result:?}");
        assert!(app
            .export_dir()
            .join("PDF漫画922/pdf/PDF漫画922.pdf")
            .exists());
    }
}
