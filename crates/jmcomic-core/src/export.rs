//! PDF/CBZ 导出公共入口与按漫画串行锁。

mod cbz;
mod pdf;

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

pub use cbz::{cbz, cbz_chapters};
use eyre::WrapErr;
use parking_lot::Mutex;
pub use pdf::{pdf, pdf_chapters};
use tracing::instrument;

use crate::{extensions::PathIsImg, types::ChapterInfo};

/// 导出互斥锁管理器，确保同一漫画的导出操作串行执行
/// 按漫画 ID 控制的导出互斥锁。
#[derive(Debug, Clone, Default)]
pub struct ComicExportLock {
    /// 正在导出的漫画 ID 集合
    locked_comic_ids: Arc<Mutex<HashSet<i64>>>,
}

impl ComicExportLock {
    /// 创建空的导出锁。
    pub fn new() -> Self {
        Self {
            locked_comic_ids: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    /// 尝试获取漫画导出锁，返回是否成功
    pub fn try_acquire(&self, comic_id: i64) -> bool {
        let mut locked = self.locked_comic_ids.lock();
        if locked.contains(&comic_id) {
            return false;
        }
        locked.insert(comic_id);
        true
    }

    /// 释放漫画导出锁
    pub fn release(&self, comic_id: i64) {
        self.locked_comic_ids.lock().remove(&comic_id);
    }
}

/// 导出锁守卫，离开作用域时自动释放。
pub struct ComicExportLockGuard {
    lock: ComicExportLock,
    comic_id: i64,
}

impl Drop for ComicExportLockGuard {
    /// 离开作用域时自动释放导出锁。
    fn drop(&mut self) {
        self.lock.release(self.comic_id);
    }
}

/// 导出格式
pub enum ExportFormat {
    /// PDF 格式。
    Pdf,
    /// CBZ 格式。
    Cbz,
}

impl ExportFormat {
    /// 返回导出格式对应的文件扩展名。
    pub fn extension(&self) -> &str {
        match self {
            ExportFormat::Pdf => "pdf",
            ExportFormat::Cbz => "cbz",
        }
    }
}

/// 获取已下载的章节
fn get_downloaded_chapters(chapter_infos: &[ChapterInfo]) -> Vec<ChapterInfo> {
    chapter_infos
        .iter()
        .filter(|chapter_info| chapter_info.is_downloaded.unwrap_or(false))
        .cloned()
        .collect()
}

/// 根据章节 ID 列表获取已下载的章节
fn get_downloaded_chapters_by_ids(
    chapter_infos: &[ChapterInfo],
    chapter_ids: &[i64],
) -> Vec<ChapterInfo> {
    let chapter_id_set: HashSet<_> = chapter_ids.iter().copied().collect();
    chapter_infos
        .iter()
        .filter(|chapter_info| {
            chapter_info.is_downloaded.unwrap_or(false)
                && chapter_id_set.contains(&chapter_info.chapter_id)
        })
        .cloned()
        .collect()
}

#[instrument(
    level = "error",
    skip_all,
    fields(images_dir = %images_dir.display(), must_be_common_img = must_be_common_img)
)]
/// 扫描章节目录中的图片并按自然顺序返回。
fn get_image_paths(images_dir: &Path, must_be_common_img: bool) -> eyre::Result<Vec<PathBuf>> {
    let mut image_paths: Vec<PathBuf> = std::fs::read_dir(images_dir)
        .wrap_err(format!("读取目录`{}`失败", images_dir.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            if must_be_common_img {
                path.is_common_img()
            } else {
                path.is_img()
            }
        })
        .collect();
    // 自然排序：`2.jpg` 要排在 `10.jpg` 前面，避免非定宽命名的章节导出后页码错乱。
    image_paths.sort_by_cached_key(|path| {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        crate::utils::natural_sort_key(name.as_deref().unwrap_or_default())
    });
    Ok(image_paths)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::{
        config::ExportSkipMode,
        events::CoreEvent,
        extensions::AppHandleExt,
        test_support::TestApp,
        types::{ChapterInfo, Comic},
    };

    /// 测试辅助：write jpeg。
    fn write_jpeg(path: &Path) {
        let image = image::RgbImage::from_pixel(6, 4, image::Rgb([180, 40, 40]));
        image.save(path).expect("写入测试图片");
    }

    /// 构造一本已下载的漫画，章节目录里放三张乱序命名的图片。
    fn sample_comic(app: &TestApp, chapters: &[i64]) -> Comic {
        let comic_dir = app.download_dir().join("测试漫画");
        std::fs::create_dir_all(&comic_dir).unwrap();
        let mut comic = Comic {
            id: 501,
            name: "测试漫画".to_string(),
            author: vec!["作者".to_string()],
            comic_download_dir: Some(comic_dir.clone()),
            ..Default::default()
        };
        write_jpeg(&comic_dir.join("cover.jpg"));

        for (index, chapter_id) in chapters.iter().enumerate() {
            let chapter_dir = comic_dir.join(format!("第{}话", index + 1));
            std::fs::create_dir_all(&chapter_dir).unwrap();
            write_jpeg(&chapter_dir.join("10.jpg"));
            write_jpeg(&chapter_dir.join("2.png"));
            write_jpeg(&chapter_dir.join("1.webp"));
            comic.chapter_infos.push(ChapterInfo {
                chapter_id: *chapter_id,
                chapter_title: format!("第{}话", index + 1),
                order: index as i64 + 1,
                is_downloaded: Some(true),
                chapter_download_dir: Some(chapter_dir),
                ..Default::default()
            });
        }
        comic
    }

    /// 订阅事件并返回收集器；广播通道不会重放，必须在操作前订阅。
    fn subscribe(app: &TestApp) -> tokio::sync::broadcast::Receiver<CoreEvent> {
        app.app.events().subscribe()
    }

    /// 测试辅助：drain。
    fn drain(mut receiver: tokio::sync::broadcast::Receiver<CoreEvent>) -> Vec<CoreEvent> {
        let mut events = Vec::new();
        while let Ok(event) = receiver.try_recv() {
            events.push(event);
        }
        events
    }

    /// 测试用例：导出锁互斥且可以重复释放。
    #[test]
    fn 导出锁互斥且可以重复释放() {
        let lock = ComicExportLock::new();
        assert!(lock.try_acquire(1));
        assert!(!lock.try_acquire(1));
        assert!(lock.try_acquire(2));
        lock.release(1);
        assert!(lock.try_acquire(1));
        lock.release(1);
        lock.release(1);
    }

    /// 测试用例：导出锁 guard 在 drop 时释放。
    #[test]
    fn 导出锁_guard_在_drop_时释放() {
        let lock = ComicExportLock::new();
        assert!(lock.try_acquire(9));
        {
            let _guard = ComicExportLockGuard {
                lock: lock.clone(),
                comic_id: 9,
            };
            assert!(!lock.try_acquire(9));
        }
        assert!(lock.try_acquire(9));
    }

    /// 测试用例：导出格式扩展名。
    #[test]
    fn 导出格式扩展名() {
        assert_eq!(ExportFormat::Pdf.extension(), "pdf");
        assert_eq!(ExportFormat::Cbz.extension(), "cbz");
    }

    /// 测试用例：只导出已下载章节。
    #[test]
    fn 只导出已下载章节() {
        let chapters = vec![
            ChapterInfo {
                chapter_id: 1,
                is_downloaded: Some(true),
                ..Default::default()
            },
            ChapterInfo {
                chapter_id: 2,
                is_downloaded: None,
                ..Default::default()
            },
            ChapterInfo {
                chapter_id: 3,
                is_downloaded: Some(false),
                ..Default::default()
            },
        ];
        let downloaded = get_downloaded_chapters(&chapters);
        assert_eq!(downloaded.len(), 1);
        assert_eq!(downloaded[0].chapter_id, 1);
    }

    /// 测试用例：按 id 过滤已下载章节。
    #[test]
    fn 按_id_过滤已下载章节() {
        let chapters = vec![
            ChapterInfo {
                chapter_id: 1,
                is_downloaded: Some(true),
                ..Default::default()
            },
            ChapterInfo {
                chapter_id: 2,
                is_downloaded: Some(true),
                ..Default::default()
            },
            ChapterInfo {
                chapter_id: 3,
                is_downloaded: Some(false),
                ..Default::default()
            },
        ];
        let selected = get_downloaded_chapters_by_ids(&chapters, &[1, 3]);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].chapter_id, 1);
    }

    /// 测试用例：图片路径按自然顺序排列且过滤非图片。
    #[test]
    fn 图片路径按自然顺序排列且过滤非图片() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["10.jpg", "2.jpg", "1.jpg", "cover.txt"] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        std::fs::write(dir.path().join("3.gif"), b"x").unwrap();

        let all = get_image_paths(dir.path(), false).unwrap();
        let names: Vec<String> = all
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, vec!["1.jpg", "2.jpg", "3.gif", "10.jpg"]);

        let common = get_image_paths(dir.path(), true).unwrap();
        assert!(common
            .iter()
            .all(|path| path.extension().and_then(|ext| ext.to_str()) != Some("gif")));
    }

    /// 测试用例：读取不存在的图片目录报错。
    #[test]
    fn 读取不存在的图片目录报错() {
        let app = TestApp::new();
        let err = get_image_paths(&app.download_dir().join("不存在"), false).unwrap_err();
        assert!(err.to_string().contains("读取目录"));
    }

    /// 测试用例：导出 cbz 写入 comicinfo 图片和章节状态。
    #[test]
    fn 导出_cbz_写入_comicinfo_图片和章节状态() {
        let app = TestApp::new();
        let comic = sample_comic(&app, &[11]);
        let receiver = subscribe(&app);

        cbz(&app.app, &comic).unwrap();

        let zip_path = app.export_dir().join("测试漫画/cbz/第1话.cbz");
        assert!(zip_path.exists());
        let file = std::fs::File::open(&zip_path).unwrap();
        let mut zip = zip::ZipArchive::new(file).unwrap();
        let names: Vec<String> = (0..zip.len())
            .map(|index| zip.by_index(index).unwrap().name().to_string())
            .collect();
        assert!(names.contains(&"ComicInfo.xml".to_string()));
        assert_eq!(
            names
                .iter()
                .filter(|name| name.ends_with(".jpg")
                    || name.ends_with(".png")
                    || name.ends_with(".webp"))
                .count(),
            3
        );
        // 封面会复制到导出目录
        assert!(app.export_dir().join("测试漫画/cbz/cover.jpg").exists());

        let metadata = std::fs::read_to_string(
            comic.chapter_infos[0]
                .chapter_download_dir
                .as_ref()
                .unwrap()
                .join("章节元数据.json"),
        )
        .unwrap();
        assert!(metadata.contains("\"isCbzExported\": true"));

        let events = drain(receiver);
        assert!(events
            .iter()
            .any(|event| event.event == "export-cbz-event" && event.data["event"] == "Start"));
        assert!(events
            .iter()
            .any(|event| event.event == "export-cbz-event" && event.data["event"] == "End"));
    }

    /// 测试用例：导出 cbz 缺少章节目录时报错并补发错误事件。
    #[test]
    fn 导出_cbz_缺少章节目录时报错并补发错误事件() {
        let app = TestApp::new();
        let mut comic = sample_comic(&app, &[11]);
        comic.chapter_infos[0].chapter_download_dir = None;
        let receiver = subscribe(&app);

        assert!(cbz(&app.app, &comic).is_err());
        let events = drain(receiver);
        assert!(events
            .iter()
            .any(|event| event.event == "export-cbz-event" && event.data["event"] == "Error"));
    }

    /// 测试用例：导出 cbz 时重复导出会被锁拒绝。
    #[test]
    fn 导出_cbz_时重复导出会被锁拒绝() {
        let app = TestApp::new();
        let comic = sample_comic(&app, &[11]);
        assert!(app.app.get_export_lock().try_acquire(comic.id));
        let err = cbz(&app.app, &comic).unwrap_err();
        assert!(err.to_string().contains("正在导出"));
        app.app.get_export_lock().release(comic.id);
    }

    /// 测试用例：导出 cbz 跳过模式生效。
    #[test]
    fn 导出_cbz_跳过模式生效() {
        let app = TestApp::new();
        let comic = sample_comic(&app, &[11]);
        {
            let mut config = app.app.config_ref().write();
            config.export_skip_mode = ExportSkipMode::SkipExported;
        }
        let mut exported = comic.clone();
        exported.chapter_infos[0].is_cbz_exported = true;
        cbz(&app.app, &exported).unwrap();
        assert!(!app.export_dir().join("测试漫画/cbz/第1话.cbz").exists());

        {
            let mut config = app.app.config_ref().write();
            config.export_skip_mode = ExportSkipMode::SkipExisting;
        }
        // 文件已存在时也会跳过
        std::fs::create_dir_all(app.export_dir().join("测试漫画/cbz")).unwrap();
        std::fs::write(app.export_dir().join("测试漫画/cbz/第1话.cbz"), b"old").unwrap();
        cbz(&app.app, &comic).unwrap();
        assert_eq!(
            std::fs::read(app.export_dir().join("测试漫画/cbz/第1话.cbz")).unwrap(),
            b"old"
        );
    }

    /// 测试用例：指定章节导出 cbz。
    #[test]
    fn 指定章节导出_cbz() {
        let app = TestApp::new();
        let comic = sample_comic(&app, &[11, 12]);
        cbz_chapters(&app.app, &comic, vec![12]).unwrap();
        assert!(!app.export_dir().join("测试漫画/cbz/第1话.cbz").exists());
        assert!(app.export_dir().join("测试漫画/cbz/第2话.cbz").exists());
    }

    /// 测试用例：导出 pdf 生成章节文件并合并。
    #[test]
    fn 导出_pdf_生成章节文件并合并() {
        let app = TestApp::new();
        let comic = sample_comic(&app, &[11, 12]);
        let receiver = subscribe(&app);

        pdf(&app.app, &comic).unwrap();

        let chapter_pdf = app.export_dir().join("测试漫画/pdf/第1话.pdf");
        assert!(chapter_pdf.exists());
        let merged = app.export_dir().join("测试漫画/测试漫画.pdf");
        assert!(merged.exists());
        assert!(std::fs::read(&merged).unwrap().starts_with(b"%PDF"));

        let events = drain(receiver);
        for name in ["CreateStart", "CreateEnd", "MergeStart", "MergeEnd"] {
            assert!(
                events
                    .iter()
                    .any(|event| event.event == "export-pdf-event" && event.data["event"] == name),
                "缺少事件 {name}"
            );
        }
    }

    /// 测试用例：导出 pdf 可以关闭合并。
    #[test]
    fn 导出_pdf_可以关闭合并() {
        let app = TestApp::new();
        let comic = sample_comic(&app, &[11]);
        app.app.config_ref().write().enable_merge_pdf = false;

        pdf(&app.app, &comic).unwrap();

        assert!(app.export_dir().join("测试漫画/pdf/第1话.pdf").exists());
        assert!(!app.export_dir().join("测试漫画/测试漫画.pdf").exists());
    }

    /// 测试用例：跳过已存在文件时仍可合并旧文件。
    #[test]
    fn 跳过已存在文件时仍可合并旧文件() {
        let app = TestApp::new();
        let comic = sample_comic(&app, &[11]);
        app.app.config_ref().write().export_skip_mode = ExportSkipMode::SkipExisting;
        // 先正常导出一遍，再删掉合并结果重跑：章节 PDF 命中 skip，但合并仍会把它拼起来
        pdf(&app.app, &comic).unwrap();
        std::fs::remove_file(app.export_dir().join("测试漫画/测试漫画.pdf")).unwrap();

        pdf(&app.app, &comic).unwrap();
        assert!(app.export_dir().join("测试漫画/测试漫画.pdf").exists());
    }

    /// 测试用例：导出 pdf 缺少章节目录时报错。
    #[test]
    fn 导出_pdf_缺少章节目录时报错() {
        let app = TestApp::new();
        let mut comic = sample_comic(&app, &[11]);
        comic.chapter_infos[0].chapter_download_dir = None;
        assert!(pdf(&app.app, &comic).is_err());
    }

    /// 测试用例：指定章节导出 pdf 不合并。
    #[test]
    fn 指定章节导出_pdf_不合并() {
        let app = TestApp::new();
        let comic = sample_comic(&app, &[11, 12]);
        pdf_chapters(&app.app, &comic, vec![11]).unwrap();
        assert!(app.export_dir().join("测试漫画/pdf/第1话.pdf").exists());
        assert!(!app.export_dir().join("测试漫画/pdf/第2话.pdf").exists());
        assert!(!app.export_dir().join("测试漫画/测试漫画.pdf").exists());
    }

    /// 测试用例：空章节列表导出直接结束。
    #[test]
    fn 空章节列表导出直接结束() {
        let app = TestApp::new();
        let comic = sample_comic(&app, &[]);
        cbz(&app.app, &comic).unwrap();
        pdf(&app.app, &comic).unwrap();
    }

    /// 测试用例：章节相对目录计算异常路径会报错。
    #[test]
    fn 章节相对目录计算异常路径会报错() {
        let app = TestApp::new();
        let mut comic = sample_comic(&app, &[11]);
        comic.comic_download_dir = Some(PathBuf::from("/other"));
        assert!(cbz(&app.app, &comic).is_err());
        assert!(pdf(&app.app, &comic).is_err());
    }
}
