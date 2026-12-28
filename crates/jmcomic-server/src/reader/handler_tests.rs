
use super::*;
use crate::test_support::TestServer;
use axum::{body::Body, http::Request};
use jmcomic_core::types::{ChapterInfo, Comic};
use std::io::Write;

/// 生成一张最小 JPEG 图片。
fn jpeg_bytes(color: [u8; 3]) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(2, 2, image::Rgb(color));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image)
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Jpeg)
        .unwrap();
    bytes
}

/// 写入漫画元数据，返回漫画对象。
fn seed_comic(server: &TestServer, id: i64) -> Comic {
    let comic_dir = server.download_dir().join(format!("测试漫画{id}"));
    std::fs::create_dir_all(&comic_dir).unwrap();
    std::fs::write(comic_dir.join("cover.jpg"), jpeg_bytes([200, 10, 10])).unwrap();
    let chapter_dir = comic_dir.join("第1话");
    std::fs::create_dir_all(&chapter_dir).unwrap();
    std::fs::write(chapter_dir.join("1.jpg"), jpeg_bytes([10, 200, 10])).unwrap();
    std::fs::write(chapter_dir.join("2.png"), {
        let image = image::RgbaImage::from_fn(128, 128, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8, 255])
        });
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    })
    .unwrap();

    let mut comic = Comic {
        id,
        name: format!("测试漫画{id}"),
        comic_download_dir: Some(comic_dir.clone()),
        ..Default::default()
    };
    comic.chapter_infos.push(ChapterInfo {
        chapter_id: 11,
        chapter_title: "第1话".to_string(),
        order: 1,
        is_downloaded: Some(true),
        chapter_download_dir: Some(chapter_dir),
        ..Default::default()
    });
    std::fs::write(
        comic_dir.join("元数据.json"),
        serde_json::to_string_pretty(&comic).unwrap(),
    )
    .unwrap();
    comic
}

/// 生成只含指定图片的 CBZ 归档。
fn write_cbz(path: &Path, files: &[(&str, Vec<u8>)]) {
    let file = std::fs::File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    for (name, bytes) in files {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

/// 测试用例：覆盖目录、归档、封面与条件请求。
#[tokio::test]
async fn 阅读接口覆盖目录归档封面与条件请求() {
    let server = TestServer::new();
    let comic = seed_comic(&server, 801);
    let cookie = server.login_cookie().await;

    let response = server
        .get("/api/v1/library/comics/801/cover", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("image/jpeg")
    );

    let response = server
        .get("/api/v1/library/comics/801/chapters/11/pages", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    let json = response.json();
    assert_eq!(json["pageCount"], 2);
    assert_eq!(json["source"], "directory");
    let first_url = json["pages"][0]["url"].as_str().unwrap().to_string();

    let response = server
        .send(
            Request::get(&first_url)
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    let etag = response.header("etag").unwrap().to_string();
    assert_eq!(response.header("accept-ranges").as_deref(), Some("bytes"));

    let response = server
        .send(
            Request::get(&first_url)
                .header("cookie", &cookie)
                .header("range", "bytes=0-3")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status, StatusCode::PARTIAL_CONTENT);
    assert!(response
        .header("content-range")
        .unwrap()
        .starts_with("bytes 0-3/"));

    let response = server
        .send(
            Request::get(&first_url)
                .header("cookie", &cookie)
                .header("range", "bytes=999-")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status, StatusCode::RANGE_NOT_SATISFIABLE);

    let response = server
        .send(
            Request::get(&first_url)
                .header("cookie", &cookie)
                .header("if-none-match", etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status, StatusCode::NOT_MODIFIED);

    // 删除章节目录后回退到同名 CBZ，阅读页仍可访问。
    let chapter_dir = comic.chapter_infos[0].chapter_download_dir.clone().unwrap();
    let archive = chapter_dir.with_file_name("第1话.cbz");
    write_cbz(
        &archive,
        &[
            ("001.jpg", jpeg_bytes([1, 2, 3])),
            ("002.png", jpeg_bytes([4, 5, 6])),
            ("说明.txt", b"skip".to_vec()),
        ],
    );
    std::fs::remove_dir_all(&chapter_dir).unwrap();

    let response = server
        .get("/api/v1/library/comics/801/chapters/11/pages", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    let json = response.json();
    assert_eq!(json["source"], "archive");
    assert_eq!(json["pageCount"], 2);
    let first_url = json["pages"][0]["url"].as_str().unwrap().to_string();
    let response = server
        .send(
            Request::get(&first_url)
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("image/jpeg")
    );
}

/// 测试用例：转码开启后返回缓存图片并复用缓存。
#[tokio::test]
async fn 阅读转码开启后返回缓存图片并复用缓存() {
    let server = TestServer::with_config(|config| {
        config.reader_image_transcode_enabled = true;
        config.reader_image_transcode_format = ReaderImageTranscodeFormat::Jpeg;
        config.reader_image_quality = 70;
    });
    seed_comic(&server, 802);
    let cookie = server.login_cookie().await;

    let response = server
        .get("/api/v1/library/comics/802/chapters/11/pages", &cookie)
        .await;
    let json = response.json();
    let second = json["pages"][1]["url"].as_str().unwrap().to_string();
    assert!(second.contains("m=v3-jpeg"));

    for _ in 0..2 {
        let response = server
            .send(
                Request::get(&second)
                    .header("cookie", &cookie)
                    .header("accept", "image/jpeg")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(
            response.header("content-type").as_deref(),
            Some("image/jpeg")
        );
        assert_eq!(response.header("vary").as_deref(), Some("Accept"));
    }
    let cache_dir = server.paths.data_dir.join(READER_CACHE_DIR);
    assert!(std::fs::read_dir(cache_dir).unwrap().next().is_some());
}

/// 测试用例：缺失资源返回明确错误。
#[tokio::test]
async fn 阅读接口对缺失资源返回明确错误() {
    let server = TestServer::new();
    seed_comic(&server, 803);
    let cookie = server.login_cookie().await;

    for path in [
        "/api/v1/library/comics/999/chapters/11/pages",
        "/api/v1/library/comics/803/chapters/99/pages",
        "/api/v1/library/comics/999/cover",
        "/api/v1/library/comics/803/chapters/11/pages/-1",
    ] {
        let response = server.get(path, &cookie).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
    }

    // 目录存在但为空时页面清单为空而不是 404。
    let comic_dir = server.download_dir().join("测试漫画803");
    let mut comic: Comic =
        serde_json::from_str(&std::fs::read_to_string(comic_dir.join("元数据.json")).unwrap())
            .unwrap();
    let chapter_dir = comic_dir.join("空章节");
    std::fs::create_dir_all(&chapter_dir).unwrap();
    comic.chapter_infos.push(ChapterInfo {
        chapter_id: 12,
        chapter_title: "空章节".to_string(),
        is_downloaded: Some(true),
        chapter_download_dir: Some(chapter_dir),
        ..Default::default()
    });
    std::fs::write(
        comic_dir.join("元数据.json"),
        serde_json::to_string(&comic).unwrap(),
    )
    .unwrap();

    let response = server
        .get("/api/v1/library/comics/803/chapters/12/pages", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json()["pageCount"], 0);
}

/// 测试用例：章节源解析与可读性判断覆盖目录、归档和错误分支。
#[test]
fn 章节源解析与可读性判断覆盖目录归档和错误分支() {
    let server = TestServer::new();
    let comic = seed_comic(&server, 804);
    let chapter = &comic.chapter_infos[0];
    let root = download_root(&server.app);
    let export_root = export_root(&server.app);

    assert!(chapter_is_readable(
        &server.app,
        &comic,
        chapter,
        &root,
        &export_root
    ));

    let source = resolve_chapter_source_sync(&server.app, 804, 11).unwrap();
    assert!(matches!(source, ChapterSource::Directory(_)));
    assert_eq!(get_pages(&source).unwrap().len(), 2);
    // 第二次走页面缓存。
    assert_eq!(get_pages(&source).unwrap().len(), 2);

    let error = resolve_chapter_source_sync(&server.app, 999, 11).unwrap_err();
    assert_eq!(error.status, StatusCode::NOT_FOUND);

    let mut missing = chapter.clone();
    missing.is_downloaded = Some(false);
    missing.chapter_download_dir = None;
    assert!(!chapter_is_readable(
        &server.app,
        &comic,
        &missing,
        &root,
        &export_root
    ));
}
