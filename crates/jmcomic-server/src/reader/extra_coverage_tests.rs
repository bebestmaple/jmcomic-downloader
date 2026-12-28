
use super::*;

/// 文件响应：非零起点 Range 需要 seek，304 响应按需带 Vary。
#[tokio::test]
async fn 文件响应支持偏移range与vary头() {
    let root = std::env::temp_dir().join(format!("jmcomic-serve-file-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("a.jpg");
    std::fs::write(&file, b"abcdef").unwrap();

    let mut headers = HeaderMap::new();
    headers.insert(header::RANGE, "bytes=2-3".parse().unwrap());
    let response = serve_file(
        &file,
        &headers,
        "\"etag\"",
        "image/jpeg",
        CACHE_CONTROL_SHORT,
        false,
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    let body = axum::body::to_bytes(response.into_body(), 16)
        .await
        .unwrap();
    assert_eq!(&body[..], b"cd");

    let mut headers = HeaderMap::new();
    headers.insert(header::IF_NONE_MATCH, "\"etag\"".parse().unwrap());
    let response = serve_file(
        &file,
        &headers,
        "\"etag\"",
        "image/jpeg",
        CACHE_CONTROL_SHORT,
        true,
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(response.headers().get(header::VARY).unwrap(), "Accept");

    std::fs::remove_dir_all(&root).unwrap();
}

/// 缓存清理：临时文件、非 UTF-8 名称、目录、过期与超限淘汰。
#[test]
fn 阅读缓存清理覆盖临时与超限分支() {
    use std::os::unix::ffi::OsStrExt;
    let root = std::env::temp_dir().join(format!("jmcomic-cache-clean-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let old = std::time::SystemTime::now() - Duration::from_secs(7200);
    let set_old = |path: &Path| {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(old)
            .unwrap();
    };

    let temp = root.join(".page.jpg.tmp-1");
    std::fs::write(&temp, b"tmp").unwrap();
    set_old(&temp);
    let expired = root.join("old.jpg");
    std::fs::write(&expired, b"old").unwrap();
    set_old(&expired);
    std::fs::create_dir_all(root.join("sub")).unwrap();
    std::fs::write(root.join("note.txt"), b"x").unwrap();
    let invalid = root.join(std::ffi::OsStr::from_bytes(b"bad-\xff.jpg"));
    std::fs::write(&invalid, b"x").unwrap();

    let first = cleanup_reader_image_cache(&root, Duration::from_secs(60), 0).unwrap();
    assert_eq!(first.temporary, 1);
    assert_eq!(first.expired, 1);
    assert!(!temp.exists());
    assert!(!expired.exists());
    assert!(invalid.exists());

    // 超限时从最旧文件开始淘汰，并统计释放字节。
    let oldest = root.join("a.jpg");
    let newer = root.join("b.jpg");
    std::fs::write(&oldest, vec![0u8; 8]).unwrap();
    std::fs::write(&newer, vec![0u8; 8]).unwrap();
    set_old(&oldest);
    let second = cleanup_reader_image_cache(&root, Duration::from_secs(86_400), 8).unwrap();
    assert_eq!(second.oversize, 1);
    assert_eq!(second.freed_bytes, 8);
    assert!(!oldest.exists());
    assert!(newer.exists());

    std::fs::remove_dir_all(&root).unwrap();
}

/// 转码异常：无法识别格式、头部可读但解码失败、缓存目录不可创建。
#[test]
fn 转码异常与格式元信息() {
    use image::{Rgba, RgbaImage};
    let root = std::env::temp_dir().join(format!("jmcomic-transcode-bad-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let text = root.join("fake.jpg");
    std::fs::write(&text, b"not an image").unwrap();
    assert!(transcode_image(&text, &root.join("a.png"), ImageTarget::Png, 80, 48).is_none());

    let png = root.join("valid.png");
    let image = RgbaImage::from_pixel(8, 8, Rgba([1, 2, 3, 255]));
    image.save(&png).unwrap();
    let bytes = std::fs::read(&png).unwrap();
    let broken = root.join("broken.png");
    std::fs::write(&broken, &bytes[..33]).unwrap();
    assert!(transcode_image(&broken, &root.join("b.webp"), ImageTarget::Webp, 80, 48).is_none());

    // 缓存父路径是普通文件，创建目录失败。
    let occupied = root.join("occupied");
    std::fs::write(&occupied, b"x").unwrap();
    let bmp = root.join("src.bmp");
    image.save(&bmp).unwrap();
    assert!(transcode_image(&bmp, &occupied.join("out.jpg"), ImageTarget::Jpeg, 80, 48).is_none());

    assert_eq!(ImageTarget::Png.extension(), "png");
    assert_eq!(ImageTarget::Png.mime(), "image/png");
    assert_eq!(ImageTarget::Png.etag_suffix(), "p");
    assert_eq!(ImageTarget::Jpeg.etag_suffix(), "j");
    assert_eq!(ImageTarget::Webp.etag_suffix(), "w");
    std::fs::remove_dir_all(&root).unwrap();
}

/// 缓存时间在未来时视为不新鲜，避免时钟回拨导致永久命中。
#[tokio::test]
async fn 缓存时间在未来时判定不新鲜() {
    let root = std::env::temp_dir().join(format!("jmcomic-future-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let cache = root.join("future.jpg");
    std::fs::write(&cache, b"x").unwrap();
    let future = std::time::SystemTime::now() + Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(&cache)
        .unwrap()
        .set_modified(future)
        .unwrap();
    assert!(!cache_is_fresh(&cache, 24).await);
    std::fs::remove_dir_all(&root).unwrap();
}

/// 继续阅读：跳过重复漫画、坏元数据、不可读章节与不存在的章节。
#[tokio::test]
async fn 继续阅读跳过异常条目() {
    use crate::db::ReadingProgressRow;
    use crate::test_support::{seed_comic_for_routes, TestServer};

    let server = TestServer::new();
    let valid = seed_comic_for_routes(&server, 9101);
    let valid_chapter = valid.chapter_infos[0].chapter_id;

    // 只有 id 的残缺元数据：能进 id 映射，但完整反序列化失败。
    let broken_dir = server.download_dir().join("坏元数据漫画");
    std::fs::create_dir_all(&broken_dir).unwrap();
    std::fs::write(broken_dir.join("元数据.json"), r#"{"id":9102}"#).unwrap();

    // 元数据完整但章节目录已删除：章节不可读。
    let missing = seed_comic_for_routes(&server, 9103);
    let missing_chapter = missing.chapter_infos[0].chapter_id;
    std::fs::remove_dir_all(
        missing.chapter_infos[0]
            .chapter_download_dir
            .as_ref()
            .unwrap(),
    )
    .unwrap();

    let rows = vec![
        ReadingProgressRow {
            comic_id: 9101,
            chapter_id: valid_chapter,
            page: 1,
            page_count: 10,
            completed: false,
            updated_at: 5,
            comic_name: None,
            chapter_title: None,
        },
        ReadingProgressRow {
            comic_id: 9101,
            chapter_id: valid_chapter,
            page: 2,
            page_count: 10,
            completed: false,
            updated_at: 4,
            comic_name: None,
            chapter_title: None,
        },
        ReadingProgressRow {
            comic_id: 9102,
            chapter_id: 1,
            page: 1,
            page_count: 10,
            completed: false,
            updated_at: 3,
            comic_name: None,
            chapter_title: None,
        },
        ReadingProgressRow {
            comic_id: 9103,
            chapter_id: missing_chapter,
            page: 1,
            page_count: 10,
            completed: false,
            updated_at: 2,
            comic_name: None,
            chapter_title: None,
        },
        ReadingProgressRow {
            comic_id: 9101,
            chapter_id: 999_999,
            page: 1,
            page_count: 10,
            completed: false,
            updated_at: 1,
            comic_name: None,
            chapter_title: None,
        },
    ];
    let items = build_continue_items(&server.app, rows, 50).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].comic_id, 9101);
}
