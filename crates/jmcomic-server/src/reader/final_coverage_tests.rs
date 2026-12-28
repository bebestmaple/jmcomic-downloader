
use std::io::Write;

use axum::extract::{Path as AxumPath, State};
use jmcomic_core::types::{ChapterInfo, Comic};

use super::*;
use crate::test_support::TestServer;

/// 生成 1x1 JPEG 字节。
fn jpeg_bytes() -> Vec<u8> {
    let image = image::RgbImage::from_pixel(1, 1, image::Rgb([7, 8, 9]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Jpeg,
        )
        .unwrap();
    bytes
}

/// 创建干净临时目录。
fn temp_dir(tag: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("jmcomic-final-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

/// 写入 ZIP 归档。
fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let file = std::fs::File::create(path).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    for (name, data) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap();
}

/// 构造带章节目录字段的漫画。
fn build_comic(server: &TestServer, id: i64, chapter_id: i64) -> Comic {
    let comic_dir = server.download_dir().join(format!("最终漫画{id}"));
    let chapter_dir = comic_dir.join(format!("第{chapter_id}话"));
    std::fs::create_dir_all(&chapter_dir).unwrap();
    let mut comic = Comic {
        id,
        name: format!("最终漫画{id}"),
        comic_download_dir: Some(comic_dir.clone()),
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
    std::fs::write(
        comic_dir.join("元数据.json"),
        serde_json::to_string(&comic).unwrap(),
    )
    .unwrap();
    comic
}

/// 章节归档损坏时 pages 接口返回 400 并带上错误信息。
#[tokio::test]
async fn 页面接口包装损坏归档错误() {
    let server = TestServer::new();
    let comic = build_comic(&server, 811, 2);
    let chapter_dir = comic.chapter_infos[0].chapter_download_dir.clone().unwrap();
    std::fs::remove_dir_all(&chapter_dir).unwrap();
    let archive = chapter_dir.with_file_name("第2话.cbz");
    std::fs::write(&archive, b"not a zip").unwrap();

    let error = pages(State(server.state.clone()), AxumPath((811, 2)))
        .await
        .unwrap_err();
    assert_eq!(error.status, StatusCode::BAD_REQUEST);
    assert!(
        error.message.contains("读取章节页面失败"),
        "{}",
        error.message
    );
}

/// serve_file 对零字节文件返回 404。
#[tokio::test]
async fn serve_file_rejects_empty_file() {
    let dir = temp_dir("empty");
    let empty = dir.join("empty.jpg");
    std::fs::write(&empty, b"").unwrap();
    let error = serve_file(
        &empty,
        &HeaderMap::new(),
        "\"v\"",
        "image/jpeg",
        CACHE_CONTROL_SHORT,
        false,
    )
    .await
    .unwrap_err();
    assert_eq!(error.status, StatusCode::NOT_FOUND);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 目录页清单缓存后图片被删除或截断为 0 字节，单页接口都返回 404。
#[tokio::test]
async fn 单页图片在缓存后消失或变空返回404() {
    use axum::extract::Query;

    let server = TestServer::new();
    let comic = build_comic(&server, 812, 1);
    let chapter_dir = comic.chapter_infos[0].chapter_download_dir.clone().unwrap();
    let image_path = chapter_dir.join("1.jpg");
    std::fs::write(&image_path, jpeg_bytes()).unwrap();

    let first = page_image(
        State(server.state.clone()),
        AxumPath((812, 1, 1)),
        Query(PageImageQuery { v: None, m: None }),
        HeaderMap::new(),
    )
    .await
    .unwrap();
    assert_eq!(first.status(), StatusCode::OK);

    // 页面清单仍命中缓存，但文件已被删除。
    std::fs::remove_file(&image_path).unwrap();
    let missing = page_image(
        State(server.state.clone()),
        AxumPath((812, 1, 1)),
        Query(PageImageQuery { v: None, m: None }),
        HeaderMap::new(),
    )
    .await
    .expect_err("文件删除后应返回 404");
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    // 文件恢复成 0 字节同样视为不存在。
    std::fs::write(&image_path, b"").unwrap();
    let empty = page_image(
        State(server.state.clone()),
        AxumPath((812, 1, 1)),
        Query(PageImageQuery { v: None, m: None }),
        HeaderMap::new(),
    )
    .await
    .expect_err("零字节文件应返回 404");
    assert_eq!(empty.status, StatusCode::NOT_FOUND);
}

/// 解压归档条目遇到 CRC 校验失败时删除临时文件并报错。
#[test]
fn 解压归档条目校验失败会清理临时文件() {
    let dir = temp_dir("crc");
    let archive_path = dir.join("章节.cbz");
    let image = jpeg_bytes();
    write_zip(&archive_path, &[("001.jpg", &image)]);
    // 破坏本地文件头之后的第一段压缩数据，使解压过程出错。
    let mut raw = std::fs::read(&archive_path).unwrap();
    let name_len = u16::from_le_bytes([raw[26], raw[27]]) as usize;
    let extra_len = u16::from_le_bytes([raw[28], raw[29]]) as usize;
    let data_offset = 30 + name_len + extra_len;
    raw[data_offset] ^= 0xFF;
    raw[data_offset + 1] ^= 0xFF;
    std::fs::write(&archive_path, &raw).unwrap();

    let cache_dir = dir.join("cache");
    let page = PageFile {
        path: archive_path.clone(),
        filename: "001.jpg".to_string(),
        version: "v1".to_string(),
        archive_index: Some(0),
    };
    let cache_path = cache_dir.join("001.jpg");
    let result = extract_archive_entry(&page, &cache_path);
    assert!(result.is_err(), "CRC 损坏应返回错误");
    assert!(!cache_path.exists());
    assert_eq!(std::fs::read_dir(&cache_dir).unwrap().count(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}
