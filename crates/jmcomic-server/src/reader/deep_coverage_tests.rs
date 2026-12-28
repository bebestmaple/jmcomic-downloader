
use std::io::Write;

use super::*;
use crate::test_support::TestServer;
use jmcomic_core::types::{ChapterInfo, Comic};

/// 创建干净的临时目录。
fn temp_dir(tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("jmcomic-deep-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

/// 生成 1x1 JPEG 字节。
fn jpeg_bytes() -> Vec<u8> {
    let image = image::RgbImage::from_pixel(1, 1, image::Rgb([9, 9, 9]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Jpeg,
        )
        .unwrap();
    bytes
}

/// 写入 ZIP 归档；名字以 `/` 结尾时写成目录条目。
fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let file = std::fs::File::create(path).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    for (name, data) in entries {
        if name.ends_with('/') {
            writer.add_directory(*name, options).unwrap();
        } else {
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
    }
    writer.finish().unwrap();
}

/// 写入漫画元数据文件。
fn save_comic(comic: &Comic) {
    let dir = comic.comic_download_dir.clone().unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("元数据.json"),
        serde_json::to_string(comic).unwrap(),
    )
    .unwrap();
}

/// 构造带章节目录字段的漫画。
fn build_comic(server: &TestServer, id: i64, chapter_ids: &[i64]) -> Comic {
    let comic_dir = server.download_dir().join(format!("深度漫画{id}"));
    std::fs::create_dir_all(&comic_dir).unwrap();
    let mut comic = Comic {
        id,
        name: format!("深度漫画{id}"),
        comic_download_dir: Some(comic_dir.clone()),
        ..Default::default()
    };
    for chapter_id in chapter_ids {
        let dir = comic_dir.join(format!("第{chapter_id}话"));
        std::fs::create_dir_all(&dir).unwrap();
        comic.chapter_infos.push(ChapterInfo {
            chapter_id: *chapter_id,
            chapter_title: format!("第{chapter_id}话"),
            order: *chapter_id,
            is_downloaded: Some(true),
            chapter_download_dir: Some(dir),
            ..Default::default()
        });
    }
    save_comic(&comic);
    comic
}

/// 章节源解析：空目录回退、未下载与目录缺失三种兜底。
#[tokio::test]
async fn 章节源解析覆盖空目录与未下载分支() {
    let server = TestServer::new();
    let comic = build_comic(&server, 801, &[1]);

    // 目录存在但没有图片，仍返回目录源，交给页面清单给出空结果。
    let source = resolve_chapter_source_sync(&server.app, 801, 1).unwrap();
    assert!(matches!(source, ChapterSource::Directory(_)));

    // 目录被删除且章节未标记下载完成。
    let dir = comic.chapter_infos[0].chapter_download_dir.clone().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let mut updated = comic.clone();
    updated.chapter_infos[0].is_downloaded = Some(false);
    save_comic(&updated);
    let err = resolve_chapter_source_sync(&server.app, 801, 1).unwrap_err();
    assert_eq!(err.status, StatusCode::NOT_FOUND);

    // 标记已下载但目录与归档都不存在。
    updated.chapter_infos[0].is_downloaded = Some(true);
    save_comic(&updated);
    let err = resolve_chapter_source_sync(&server.app, 801, 1).unwrap_err();
    assert_eq!(err.status, StatusCode::NOT_FOUND);

    // 章节 ID 不存在。
    let err = resolve_chapter_source_sync(&server.app, 801, 999).unwrap_err();
    assert_eq!(err.status, StatusCode::NOT_FOUND);
}

/// 归档候选：目录字段指向归档、同名 `.cbz`、导出目录下的归档。
#[tokio::test]
async fn 归档候选覆盖同名与导出目录() {
    let server = TestServer::new();
    let comic = build_comic(&server, 802, &[2]);
    let root = download_root(&server.app);
    let export = export_root(&server.app);
    let chapter = comic.chapter_infos[0].clone();
    let dir = chapter.chapter_download_dir.clone().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let archive = dir.with_file_name("第2话.cbz");
    write_zip(&archive, &[("1.jpg", &jpeg_bytes())]);

    let found = resolve_chapter_archive_path(&server.app, &comic, &chapter, &root, &export)
        .expect("同名归档");
    assert_eq!(found, archive.canonicalize().unwrap());

    // 章节路径字段直接指向归档文件。
    let mut file_chapter = chapter.clone();
    file_chapter.chapter_download_dir = Some(archive.clone());
    assert!(
        resolve_chapter_archive_path(&server.app, &comic, &file_chapter, &root, &export).is_some()
    );

    // 导出目录下按章节相对路径命中的归档。
    std::fs::remove_file(&archive).unwrap();
    let comic_export_dir = comic.get_comic_export_dir(&server.app).unwrap();
    let export_archive = comic_export_dir.join("cbz").join("第2话.cbz");
    std::fs::create_dir_all(export_archive.parent().unwrap()).unwrap();
    write_zip(&export_archive, &[("1.jpg", &jpeg_bytes())]);
    let found = resolve_chapter_archive_path(&server.app, &comic, &chapter, &root, &export)
        .expect("导出目录归档");
    assert_eq!(found, export_archive.canonicalize().unwrap());
}

/// 导出目录扫描：扩展名过滤、目录项跳过与 30 秒缓存命中。
#[test]
fn 导出目录扫描覆盖过滤与缓存() {
    let dir = temp_dir("scan");
    std::fs::create_dir_all(dir.join("第1卷/第2卷")).unwrap();
    write_zip(&dir.join("第1卷/第1话.cbz"), &[("1.jpg", &jpeg_bytes())]);
    std::fs::write(dir.join("说明.txt"), b"x").unwrap();
    std::fs::write(dir.join("没有扩展名"), b"x").unwrap();
    std::fs::create_dir_all(dir.join("目录.cbz")).unwrap();

    let first = scan_export_archives(&dir);
    assert_eq!(first.len(), 1);
    let second = scan_export_archives(&dir);
    assert!(Arc::ptr_eq(&first, &second), "第二次应命中缓存");
    std::fs::remove_dir_all(dir).unwrap();
}

/// 章节源缓存超过上限时淘汰最旧条目。
#[test]
fn 章节源缓存写入会淘汰最旧条目() {
    let root = temp_dir("chapter-cache");
    for chapter_id in 0..(CHAPTER_CACHE_MAX_ENTRIES as i64 + 3) {
        insert_chapter_cache(
            root.clone(),
            1,
            chapter_id,
            ChapterSource::Directory(root.clone()),
        );
    }
    let cache = CHAPTER_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    assert!(cache.read().unwrap().len() <= CHAPTER_CACHE_MAX_ENTRIES);
    std::fs::remove_dir_all(root).unwrap();
}

/// 页面清单：目录缺失报错、子目录与非图片过滤、缓存超限淘汰。
#[test]
fn 页面清单覆盖目录分支与淘汰() {
    let missing = temp_dir("pages-missing").join("不存在");
    assert!(collect_page_files(&missing).is_err());

    let dir = temp_dir("pages");
    std::fs::create_dir_all(dir.join("子目录")).unwrap();
    std::fs::write(dir.join("0001.jpg"), jpeg_bytes()).unwrap();
    std::fs::write(dir.join("10.jpg"), jpeg_bytes()).unwrap();
    std::fs::write(dir.join("2.jpg"), jpeg_bytes()).unwrap();
    std::fs::write(dir.join("说明.txt"), b"x").unwrap();
    let files = collect_page_files(&dir).unwrap();
    assert_eq!(files.len(), 3, "子目录和非图片都要跳过");
    assert!(files[0].filename.ends_with("0001.jpg"));
    assert!(files[1].filename.ends_with("2.jpg"));
    assert!(files[2].filename.ends_with("10.jpg"), "按自然序排序");

    for index in 0..=PAGE_CACHE_MAX_ENTRIES {
        let chapter = temp_dir(&format!("page-cache-{index}"));
        std::fs::write(chapter.join("1.jpg"), jpeg_bytes()).unwrap();
        get_pages(&ChapterSource::Directory(chapter)).unwrap();
    }
    let cache = PAGE_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    assert!(cache.read().unwrap().len() <= PAGE_CACHE_MAX_ENTRIES);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 归档页面清单：目录项、零字节与非图片条目被跳过，坏归档解析失败。
#[test]
fn 归档页面清单覆盖过滤分支() {
    let dir = temp_dir("archive-pages");
    let good = dir.join("好.cbz");
    write_zip(
        &good,
        &[
            ("第一卷/", b""),
            ("第一卷/空.jpg", b""),
            ("第一卷/说明.txt", b"x"),
            ("第一卷/001.jpg", &jpeg_bytes()),
        ],
    );
    let pages = collect_archive_pages(&good).unwrap();
    assert_eq!(pages.len(), 1);
    assert!(pages[0].filename.ends_with("001.jpg"));

    let bad = dir.join("坏.cbz");
    std::fs::write(&bad, b"not a zip").unwrap();
    assert!(collect_archive_pages(&bad).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

/// 转码：非图片、像素上限与缓存目录不可写都返回失败。
#[test]
fn 转码覆盖失败分支() {
    let dir = temp_dir("transcode");
    let junk = dir.join("junk.jpg");
    std::fs::write(&junk, b"\x00\x01\x02").unwrap();
    assert!(transcode_image(&junk, &dir.join("out.webp"), ImageTarget::Webp, 80, 64).is_none());

    let source = dir.join("src.jpg");
    std::fs::write(&source, jpeg_bytes()).unwrap();
    assert!(transcode_image(&source, &dir.join("out2.webp"), ImageTarget::Webp, 80, 0).is_none());

    // 缓存父路径被文件占用时无法创建目录。
    let blocked = dir.join("blocked");
    std::fs::write(&blocked, b"x").unwrap();
    assert!(transcode_image(
        &source,
        &blocked.join("深层/out.webp"),
        ImageTarget::Webp,
        80,
        64
    )
    .is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

/// 图片服务：零字节文件与缺失文件都返回 404。
#[tokio::test]
async fn 图片服务覆盖零字节与缺失() {
    let dir = temp_dir("serve");
    let empty = dir.join("empty.jpg");
    std::fs::write(&empty, b"").unwrap();
    let err = serve_plain_image(empty, HeaderMap::new())
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::NOT_FOUND);

    let missing = dir.join("missing.jpg");
    let err = serve_file(
        &missing,
        &HeaderMap::new(),
        "\"x\"",
        "image/jpeg",
        CACHE_CONTROL_SHORT,
        false,
    )
    .await
    .unwrap_err();
    assert_eq!(err.status, StatusCode::NOT_FOUND);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 归档条目数超过上限时直接报错，避免解压炸弹。
#[test]
fn 归档条目过多时报错() {
    let dir = temp_dir("too-many");
    let path = dir.join("超大.cbz");
    {
        let file = std::fs::File::create(&path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        let data = jpeg_bytes();
        for index in 0..=MAX_ARCHIVE_PAGES {
            writer
                .start_file(format!("{index:05}.jpg"), options)
                .unwrap();
            writer.write_all(&data).unwrap();
        }
        writer.finish().unwrap();
    }
    let err = collect_archive_pages(&path).unwrap_err().to_string();
    assert!(err.contains("条目过多"), "{err}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// 同一张图的并发转码只执行一次，所有等待者都返回成功并复用缓存。
#[tokio::test]
async fn 同图并发转码共享结果() {
    let dir =
        std::env::temp_dir().join(format!("jmcomic-transcode-flight-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.png");
    let cache_path = dir.join("out.jpg");
    // 构造较大图片让首个转码在阻塞线程中停留，确保第二个请求能在进行中合并。
    let image = image::RgbImage::from_fn(1600, 1600, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
    });
    image.save(&source).unwrap();
    let first = {
        let source = source.clone();
        let cache_path = cache_path.clone();
        tokio::spawn(async move {
            transcode_to_cache(&source, &cache_path, ImageTarget::Jpeg, 75, 64).await
        })
    };
    tokio::time::sleep(Duration::from_millis(5)).await;
    let second = {
        let source = source.clone();
        let cache_path = cache_path.clone();
        tokio::spawn(async move {
            transcode_to_cache(&source, &cache_path, ImageTarget::Jpeg, 75, 64).await
        })
    };
    let (first, second) = tokio::join!(first, second);
    assert!(first.unwrap().is_some());
    assert!(second.unwrap().is_some());
    assert!(std::fs::metadata(&cache_path).unwrap().len() > 0);
    // 已完成的转码不会留在单飞表里：再次调用会重新执行并覆盖缓存。
    assert!(
        transcode_to_cache(&source, &cache_path, ImageTarget::Jpeg, 75, 64)
            .await
            .is_some()
    );
    // 像素上限导致失配失败时返回空，不会留下半成品。
    let failed_path = dir.join("failed.jpg");
    assert!(
        transcode_to_cache(&source, &failed_path, ImageTarget::Jpeg, 75, 0)
            .await
            .is_none()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 转码失败时删除半成品缓存并回退原图。
#[tokio::test]
async fn 转码失败时回退原图() {
    let server = TestServer::new();
    let mut config = server.app.config_ref().read().clone();
    config.reader_image_transcode_enabled = true;
    config.reader_image_transcode_format = ReaderImageTranscodeFormat::Webp;
    let dir = temp_dir("serve-transcode");
    let junk = dir.join("坏图.jpg");
    std::fs::write(&junk, b"\x00\x01\x02").unwrap();
    let cache = dir.join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(header::ACCEPT, "image/webp".parse().unwrap());
    let query = PageImageQuery { v: None, m: None };
    let response = serve_image(&junk, "坏图.jpg", "v1", &headers, &config, &cache, &query)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        std::fs::read_dir(&cache).unwrap().count(),
        0,
        "转码失败不应留下缓存文件"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// Accept 头解析：非法 q 值与零权重都视为不接受。
#[test]
fn accept头解析覆盖非法质量值() {
    assert!(!accepts_image("image/webp;q=abc", "image/webp"));
    assert!(accepts_image("image/webp;q=0.5", "image/webp"));
    assert!(accepts_image("*/*", "image/png"));
    assert!(!accepts_image("image/jpeg;q=0", "image/jpeg"));
    assert!(!accepts_image("text/html", "image/png"));
}
