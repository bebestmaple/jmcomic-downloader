
use super::*;
use crate::test_support::TestServer;
use axum::{body::Body, http::Request};
use jmcomic_core::types::{ChapterInfo, Comic};
use std::io::Write;

/// 生成一张最小 JPEG 图片。
fn jpeg_bytes(color: [u8; 3]) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(4, 4, image::Rgb(color));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image)
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Jpeg)
        .unwrap();
    bytes
}

/// 生成一张足够大的 JPEG 封面，确保能触发缩略图生成。
fn big_jpeg_bytes(color: [u8; 3]) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(240, 320, image::Rgb(color));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image)
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Jpeg)
        .unwrap();
    bytes
}

/// 写入一本漫画（封面 + 一个章节目录），返回漫画对象。
fn seed(server: &TestServer, id: i64, chapter_id: i64, pages: usize) -> Comic {
    let comic_dir = server.download_dir().join(format!("额外测试漫画{id}"));
    std::fs::create_dir_all(&comic_dir).unwrap();
    std::fs::write(comic_dir.join("cover.jpg"), big_jpeg_bytes([9, 9, 200])).unwrap();
    let chapter_dir = comic_dir.join("第1话");
    std::fs::create_dir_all(&chapter_dir).unwrap();
    for index in 1..=pages {
        std::fs::write(
            chapter_dir.join(format!("{index:04}.jpg")),
            jpeg_bytes([index as u8, 1, 2]),
        )
        .unwrap();
    }
    let mut comic = Comic {
        id,
        name: format!("额外测试漫画{id}"),
        comic_download_dir: Some(comic_dir.clone()),
        ..Default::default()
    };
    comic.chapter_infos.push(ChapterInfo {
        chapter_id,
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

/// 生成只含指定文件的 CBZ 归档。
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

/// 测试用例：封面缩略图按宽度生成，封面缺失时返回 404。
#[tokio::test]
async fn 封面缩略图与缺失封面() {
    let server = TestServer::new();
    let comic = seed(&server, 901, 21, 1);
    let cookie = server.login_cookie().await;

    let response = server
        .get("/api/v1/library/comics/901/cover?w=64", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("image/jpeg")
    );
    assert!(response.header("etag").unwrap().contains("w64"));

    // 第二次命中缩略图缓存。
    let response = server
        .get("/api/v1/library/comics/901/cover?w=2048", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);

    let cover = comic.comic_download_dir.as_ref().unwrap().join("cover.jpg");
    std::fs::remove_file(&cover).unwrap();
    let response = server
        .get("/api/v1/library/comics/901/cover?w=64", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    let response = server
        .get("/api/v1/library/comics/901/cover", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

/// 测试用例：封面不是有效图片时回退原图，而不是报错。
#[tokio::test]
async fn 封面损坏时回退原图() {
    let server = TestServer::new();
    let comic = seed(&server, 902, 22, 1);
    let cookie = server.login_cookie().await;
    let cover = comic.comic_download_dir.as_ref().unwrap().join("cover.jpg");
    std::fs::write(&cover, b"definitely not an image").unwrap();

    let response = server
        .get("/api/v1/library/comics/902/cover?w=64", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.text(), "definitely not an image");
}

/// 测试用例：页面文件被删除或为零字节时返回 404。
#[tokio::test]
async fn 页面图片缺失与零字节() {
    let server = TestServer::new();
    let comic = seed(&server, 903, 23, 2);
    let cookie = server.login_cookie().await;
    let chapter_dir = comic.chapter_infos[0].chapter_download_dir.clone().unwrap();

    let response = server
        .get("/api/v1/library/comics/903/chapters/23/pages", &cookie)
        .await;
    let urls: Vec<String> = response.json()["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|page| page["url"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(urls.len(), 2);

    std::fs::remove_file(chapter_dir.join("0002.jpg")).unwrap();
    let response = server
        .send(
            Request::get(&urls[1])
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);

    std::fs::write(chapter_dir.join("0002.jpg"), b"").unwrap();
    let response = server
        .send(
            Request::get(&urls[1])
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
}

/// 测试用例：保存进度校验页数范围，并把“已读”归一化到最后一页。
#[tokio::test]
async fn 保存进度参数校验与已读归一化() {
    let server = TestServer::new();
    seed(&server, 904, 24, 3);
    let cookie = server.login_cookie().await;

    for body in [
        serde_json::json!({"comicId": 904, "chapterId": 24, "page": 1, "pageCount": 0}),
        serde_json::json!({"comicId": 904, "chapterId": 24, "page": 9, "pageCount": 3}),
        serde_json::json!({"comicId": 0, "chapterId": 24, "page": 1, "pageCount": 3}),
    ] {
        let response = server
            .json("PUT", "/api/v1/reading/progress", &cookie, body)
            .await;
        assert_eq!(
            response.status,
            StatusCode::BAD_REQUEST,
            "{}",
            response.text()
        );
    }

    let response = server
        .json(
            "PUT",
            "/api/v1/reading/progress",
            &cookie,
            serde_json::json!({
                "comicId": 904, "chapterId": 24, "page": 2, "pageCount": 3
            }),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json()["page"], 2);

    let response = server
        .json(
            "PUT",
            "/api/v1/reading/progress",
            &cookie,
            serde_json::json!({
                "comicId": 904, "chapterId": 24, "page": 1, "pageCount": 3, "completed": true
            }),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json()["page"], 3);
    assert_eq!(response.json()["completed"], true);

    let response = server
        .get("/api/v1/reading/progress?comicId=904&chapterId=24", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json()["page"], 3);
}

/// 测试用例：书架游标非法返回 400，损坏或缺失的记录会被跳过。
#[tokio::test]
async fn 书架游标与跳过不可读记录() {
    let server = TestServer::new();
    seed(&server, 905, 25, 2);
    seed(&server, 906, 31, 2);
    let cookie = server.login_cookie().await;
    let progress = |comic_id: i64, chapter_id: i64| {
        serde_json::json!({
            "comicId": comic_id, "chapterId": chapter_id, "page": 1, "pageCount": 2
        })
    };

    for cursor in ["abc", "1:abc", "-1:2", "2:0"] {
        let response = server
            .get(
                &format!("/api/v1/reading/continue?cursor={cursor}"),
                &cookie,
            )
            .await;
        assert_eq!(response.status, StatusCode::BAD_REQUEST, "{cursor}");
    }

    // 可读记录。
    server
        .json(
            "PUT",
            "/api/v1/reading/progress",
            &cookie,
            progress(905, 25),
        )
        .await;
    // 库存里没有的漫画。
    server
        .json("PUT", "/api/v1/reading/progress", &cookie, progress(999, 1))
        .await;
    // 章节不在元数据里。
    server
        .json(
            "PUT",
            "/api/v1/reading/progress",
            &cookie,
            progress(906, 99),
        )
        .await;

    let response = server.get("/api/v1/reading/continue", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    let json = response.json();
    let items = json["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["comicId"], 905);
    assert_eq!(items[0]["chapterId"], 25);
    assert_eq!(json["hasMore"], false);

    // 用最后一条记录的位置作为游标，下一页应当为空。
    let updated_at = items[0]["updatedAt"].as_i64().unwrap();
    let response = server
        .get(
            &format!("/api/v1/reading/continue?cursor={updated_at}:905"),
            &cookie,
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert!(response.json()["items"].as_array().unwrap().is_empty());
}

/// 测试用例：章节未下载、目录被替换为归档、目录缺失时的解析结果。
#[test]
fn 章节源覆盖未下载归档与缺失目录() {
    let server = TestServer::new();
    let mut comic = seed(&server, 907, 27, 2);
    let root = download_root(&server.app);
    let export_root = export_root(&server.app);
    let chapter = comic.chapter_infos[0].clone();
    let chapter_dir = chapter.chapter_download_dir.clone().unwrap();

    assert!(chapter_is_readable(
        &server.app,
        &comic,
        &chapter,
        &root,
        &export_root
    ));

    // 目录换成同名归档：章节仍可读。
    let archive = chapter_dir.with_file_name("第1话.cbz");
    write_cbz(&archive, &[("001.jpg", jpeg_bytes([3, 3, 3]))]);
    std::fs::remove_dir_all(&chapter_dir).unwrap();
    let source = resolve_chapter_source_sync(&server.app, 907, 27).unwrap();
    assert!(matches!(source, ChapterSource::Archive(_)));

    // 章节被标记为未下载且没有任何目录时，给出明确错误。
    comic.chapter_infos[0].is_downloaded = Some(false);
    comic.chapter_infos[0].chapter_download_dir = None;
    let error = resolve_chapter_source_sync(&server.app, 907, 28).unwrap_err();
    assert_eq!(error.status, StatusCode::NOT_FOUND);
}

/// 测试用例：漫画元数据损坏时接口返回明确错误。
#[tokio::test]
async fn 漫画元数据损坏返回错误() {
    let server = TestServer::new();
    let broken_dir = server.download_dir().join("损坏元数据");
    std::fs::create_dir_all(&broken_dir).unwrap();
    // 扫描阶段只看 id，完整解析时才会因为 chapterInfos 类型不对而失败。
    std::fs::write(
        broken_dir.join("元数据.json"),
        r#"{"id":908,"name":"损坏元数据","chapterInfos":"坏数据"}"#,
    )
    .unwrap();
    let cookie = server.login_cookie().await;
    let response = server.get("/api/v1/library/comics/908", &cookie).await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);
    assert!(response.json()["error"]["message"]
        .as_str()
        .unwrap()
        .contains("读取漫画元数据失败"));
}

/// 测试用例：路径校验拒绝不存在、越界与非目录的路径。
#[test]
fn 路径校验拒绝非法路径() {
    let root = std::env::temp_dir().join(format!("jmcomic-reader-root-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let file = root.join("a.jpg");
    std::fs::write(&file, b"x").unwrap();

    assert!(check_file_under_root(&root, &root.join("missing.jpg")).is_err());
    assert!(check_dir_under_root(&root, &root.join("missing")).is_err());
    assert!(check_dir_under_root(&root, &file).is_err());

    let outside =
        std::env::temp_dir().join(format!("jmcomic-reader-outside-{}", std::process::id()));
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("b.jpg"), b"x").unwrap();
    let outside_file = outside.canonicalize().unwrap().join("b.jpg");
    assert!(check_file_under_root(&root, &outside_file).is_err());

    assert!(check_file_under_root(&root, &file).is_ok());
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::remove_dir_all(&outside).unwrap();
}

/// 测试用例：归档候选会跳过目录、越界与不匹配的文件名。
#[test]
fn 归档候选与文件名主干匹配() {
    let root = std::env::temp_dir().join(format!("jmcomic-reader-arc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let export_dir = root.join("export");
    std::fs::create_dir_all(export_dir.join("cbz")).unwrap();
    let root = root.canonicalize().unwrap();

    // 目录形式的候选不是文件，必须跳过。
    std::fs::create_dir_all(export_dir.join("cbz/第1话.cbz")).unwrap();
    assert!(find_archive_candidate(vec![export_dir.join("cbz/第1话.cbz")], &[&root]).is_none());

    let archive = export_dir.join("cbz/第2话.cbz");
    std::fs::write(&archive, b"zip").unwrap();
    assert!(find_archive_candidate(vec![archive.clone()], &[&root]).is_some());

    // 主干不匹配时不返回结果。
    assert!(find_archive_by_stem(&export_dir, &["不存在的名字".to_string()], &[&root]).is_none());
    let stems = vec!["第2话".to_string()];
    assert!(find_archive_by_stem(&export_dir, &stems, &[&root]).is_some());

    let mut stems = Vec::new();
    push_stem(&mut stems, "   ");
    push_stem(&mut stems, "第2话");
    push_stem(&mut stems, "第2话");
    assert_eq!(stems, vec!["第2话".to_string()]);

    std::fs::remove_dir_all(&root).unwrap();
}

/// 测试用例：导出目录扫描会跳过非归档与过深的目录。
#[test]
fn 导出目录扫描跳过非归档() {
    let export_dir =
        std::env::temp_dir().join(format!("jmcomic-reader-scan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&export_dir);
    std::fs::create_dir_all(export_dir.join("深层/一层/二层/三层/四层")).unwrap();
    std::fs::write(export_dir.join("说明.txt"), b"x").unwrap();
    std::fs::write(export_dir.join("第1话.CBZ"), b"zip").unwrap();
    std::fs::write(
        export_dir.join("深层/一层/二层/三层/四层/第2话.zip"),
        b"zip",
    )
    .unwrap();

    let archives = scan_export_archives(&export_dir);
    let stems: Vec<&str> = archives.iter().map(|(stem, _)| stem.as_str()).collect();
    assert!(stems.contains(&"第1话"));
    // 超过最大深度（4 层）的归档不会被扫描到。
    assert!(!stems.contains(&"第2话"));

    // 第二次调用命中缓存。
    assert!(Arc::ptr_eq(&archives, &scan_export_archives(&export_dir)));
    std::fs::remove_dir_all(&export_dir).unwrap();
}

/// 测试用例：归档页收集会跳过目录、空文件与非图片，并拒绝空包。
#[test]
fn 归档页收集过滤非法条目() {
    let root = std::env::temp_dir().join(format!("jmcomic-arc-pages-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let empty_zip = root.join("empty.zip");
    write_cbz(
        &empty_zip,
        &[("pages/", Vec::new()), ("readme.txt", b"x".to_vec())],
    );
    assert!(collect_archive_pages(&empty_zip).is_err());

    let broken = root.join("broken.zip");
    std::fs::write(&broken, b"not-zip").unwrap();
    assert!(collect_archive_pages(&broken).is_err());
    assert!(collect_archive_pages(&root.join("missing.zip")).is_err());

    let mixed = root.join("mixed.zip");
    write_cbz(
        &mixed,
        &[
            ("第10话/0002.jpg", vec![2; 8]),
            ("第2话/0001.png", vec![1; 8]),
            ("第2话/说明.txt", vec![3; 8]),
        ],
    );
    let pages = collect_archive_pages(&mixed).unwrap();
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].filename, "第2话/0001.png");
    assert_eq!(pages[1].filename, "第10话/0002.jpg");
    std::fs::remove_dir_all(&root).unwrap();
}

/// 测试用例：页面图片支持 ETag、Range 与非法页码。
#[tokio::test]
async fn 页面图片支持缓存协商与范围请求() {
    let server = TestServer::new();
    seed(&server, 910, 30, 2);
    let cookie = server.login_cookie().await;
    let path = "/api/v1/library/comics/910/chapters/30/pages/1";

    let first = server.get(path, &cookie).await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(first.header("accept-ranges").as_deref(), Some("bytes"));
    let etag = first.header("etag").expect("ETag").to_string();

    let not_modified = server
        .send(
            Request::get(path)
                .header("cookie", &cookie)
                .header("if-none-match", &etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(not_modified.status, StatusCode::NOT_MODIFIED);

    let star = server
        .send(
            Request::get(path)
                .header("cookie", &cookie)
                .header("if-none-match", "*")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(star.status, StatusCode::NOT_MODIFIED);

    let partial = server
        .send(
            Request::get(path)
                .header("cookie", &cookie)
                .header("range", "bytes=0-3")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(partial.status, StatusCode::PARTIAL_CONTENT);
    assert!(partial
        .header("content-range")
        .unwrap()
        .starts_with("bytes 0-3/"));

    let invalid_range = server
        .send(
            Request::get(path)
                .header("cookie", &cookie)
                .header("range", "bytes=999999-")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(invalid_range.status, StatusCode::RANGE_NOT_SATISFIABLE);

    let zero = server
        .get("/api/v1/library/comics/910/chapters/30/pages/0", &cookie)
        .await;
    assert_eq!(zero.status, StatusCode::NOT_FOUND);
    let too_large = server
        .get("/api/v1/library/comics/910/chapters/30/pages/99", &cookie)
        .await;
    assert_eq!(too_large.status, StatusCode::NOT_FOUND);
}

/// 测试用例：页面文件被删除后返回 404。
#[tokio::test]
async fn 页面文件删除后返回_404() {
    let server = TestServer::new();
    let comic = seed(&server, 911, 31, 1);
    let cookie = server.login_cookie().await;
    let page = comic.chapter_infos[0]
        .chapter_download_dir
        .as_ref()
        .unwrap()
        .join("0001.jpg");
    std::fs::remove_file(page).unwrap();
    let response = server
        .get("/api/v1/library/comics/911/chapters/31/pages/1", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
}
/// 测试用例：空目录没有被判为可读章节。
#[test]
fn 空目录没有可读页面() {
    let dir = std::env::temp_dir().join(format!("jmcomic-reader-empty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    assert!(!directory_has_pages(&dir));
    assert!(!directory_has_pages(&dir.join("不存在")));
    std::fs::write(dir.join("说明.txt"), b"x").unwrap();
    assert!(!directory_has_pages(&dir));
    std::fs::remove_dir_all(&dir).unwrap();
}
