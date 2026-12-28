
use std::io::Write;

use image::{ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use zip::{write::SimpleFileOptions, ZipWriter};

use super::*;

/// 在指定路径生成 zip 归档。
fn write_zip(path: &std::path::Path, entries: &[(&str, &[u8])]) {
    let file = std::fs::File::create(path).expect("创建归档");
    let mut writer = ZipWriter::new(file);
    for (name, data) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .expect("写入条目");
        writer.write_all(data).expect("写入内容");
    }
    writer.finish().expect("完成归档");
}

/// 构造归档页面描述。
fn archive_page(archive: &std::path::Path, index: Option<usize>, filename: &str) -> PageFile {
    PageFile {
        path: archive.to_path_buf(),
        archive_index: index,
        filename: filename.to_string(),
        version: "v1".to_string(),
    }
}

/// 归档提取的全部异常分支都要给出明确错误。
#[test]
fn extract_archive_entry_rejects_invalid_inputs() {
    let root = std::env::temp_dir().join(format!("jmcomic-zip-branch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let archive = root.join("chapter.zip");
    write_zip(&archive, &[("0001.png", b"png-data")]);

    // 缺少条目下标。
    assert!(extract_archive_entry(
        &archive_page(&archive, None, "0001.png"),
        &root.join("a.png")
    )
    .unwrap_err()
    .to_string()
    .contains("缺少条目下标"));
    // 归档不存在。
    assert!(extract_archive_entry(
        &archive_page(&root.join("none.zip"), Some(0), "0001.png"),
        &root.join("a.png")
    )
    .unwrap_err()
    .to_string()
    .contains("打开归档"));
    // 不是 zip。
    let broken = root.join("broken.zip");
    std::fs::write(&broken, b"not-a-zip").unwrap();
    assert!(extract_archive_entry(
        &archive_page(&broken, Some(0), "0001.png"),
        &root.join("a.png")
    )
    .unwrap_err()
    .to_string()
    .contains("解析归档"));
    // 下标越界。
    assert!(extract_archive_entry(
        &archive_page(&archive, Some(9), "0001.png"),
        &root.join("a.png")
    )
    .unwrap_err()
    .to_string()
    .contains("第 9 项"));
    // 条目名与页面记录不一致。
    assert!(extract_archive_entry(
        &archive_page(&archive, Some(0), "0002.png"),
        &root.join("a.png")
    )
    .unwrap_err()
    .to_string()
    .contains("已变化"));

    // 目录条目。
    let dir_zip = root.join("dir.zip");
    write_zip(&dir_zip, &[("pages/", b"")]);
    assert!(extract_archive_entry(
        &archive_page(&dir_zip, Some(0), "pages/"),
        &root.join("a.png")
    )
    .unwrap_err()
    .to_string()
    .contains("不可读"));
    // 空文件。
    let empty_zip = root.join("empty.zip");
    write_zip(&empty_zip, &[("0001.png", b"")]);
    assert!(extract_archive_entry(
        &archive_page(&empty_zip, Some(0), "0001.png"),
        &root.join("a.png")
    )
    .unwrap_err()
    .to_string()
    .contains("大小异常"));

    // 缓存路径没有父目录。
    assert!(extract_archive_entry(
        &archive_page(&archive, Some(0), "0001.png"),
        std::path::Path::new("/")
    )
    .unwrap_err()
    .to_string()
    .contains("父目录"));
    // 缓存目录实际是文件，创建目录失败。
    let occupied = root.join("occupied");
    std::fs::write(&occupied, b"x").unwrap();
    assert!(extract_archive_entry(
        &archive_page(&archive, Some(0), "0001.png"),
        &occupied.join("a.png")
    )
    .is_err());
    // 目标路径被目录占用，重命名失败且清理临时文件。
    let blocked = root.join("blocked.png");
    std::fs::create_dir(&blocked).unwrap();
    assert!(extract_archive_entry(&archive_page(&archive, Some(0), "0001.png"), &blocked).is_err());
    assert!(!root.join(".blocked.png.tmp").exists());

    // 非法 UTF-8 文件名。
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let invalid = root.join(std::ffi::OsStr::from_bytes(b"\xff.png"));
        assert!(
            extract_archive_entry(&archive_page(&archive, Some(0), "0001.png"), &invalid).is_err()
        );
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// 转码需要覆盖两种透明通道分支、写入失败与“无收益”判断。
#[test]
fn transcode_image_covers_format_and_failure_branches() {
    let root =
        std::env::temp_dir().join(format!("jmcomic-transcode-branch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();

    assert!(transcode_image(
        &root.join("missing.png"),
        &root.join("out.jpg"),
        ImageTarget::Jpeg,
        82,
        48
    )
    .is_none());

    let mut rgb = RgbImage::new(200, 200);
    for (x, y, pixel) in rgb.enumerate_pixels_mut() {
        *pixel = Rgb([
            (x * 7 % 251) as u8,
            (y * 11 % 241) as u8,
            ((x + y) % 239) as u8,
        ]);
    }
    let bmp_path = root.join("source.bmp");
    rgb.save(&bmp_path).unwrap();
    // 像素上限为 0 时不转码。
    assert!(transcode_image(&bmp_path, &root.join("x.png"), ImageTarget::Png, 82, 0).is_none());
    let png_path = root.join("out.png");
    assert!(transcode_image(&bmp_path, &png_path, ImageTarget::Png, 82, 48).is_some());
    assert!(png_path.is_file());

    let mut rgba = RgbaImage::new(120, 120);
    for (x, y, pixel) in rgba.enumerate_pixels_mut() {
        *pixel = Rgba([
            (x * 13 % 251) as u8,
            (y * 17 % 241) as u8,
            ((x * y) % 239) as u8,
            (x % 256) as u8,
        ]);
    }
    let rgba_path = root.join("alpha.png");
    rgba.save(&rgba_path).unwrap();
    assert!(transcode_image(
        &rgba_path,
        &root.join("alpha.webp"),
        ImageTarget::Webp,
        82,
        48
    )
    .is_some());
    let rgb_png = root.join("rgb.png");
    rgb.save(&rgb_png).unwrap();
    assert!(transcode_image(&rgb_png, &root.join("rgb.webp"), ImageTarget::Webp, 82, 48).is_some());

    // 源图已经是 JPEG，再编码不会更小，应放弃缓存。
    let jpeg_path = root.join("source.jpg");
    rgb.save(&jpeg_path).unwrap();
    assert!(transcode_image(
        &jpeg_path,
        &root.join("again.jpg"),
        ImageTarget::Jpeg,
        82,
        48
    )
    .is_none());

    // 缓存父路径是文件，写入失败。
    let occupied = root.join("occupied");
    std::fs::write(&occupied, b"x").unwrap();
    assert!(
        transcode_image(&bmp_path, &occupied.join("x.png"), ImageTarget::Png, 82, 48).is_none()
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// 封面缩略图的缓存命中、尺寸不足、像素超限与写入失败。
#[test]
fn cover_thumbnail_handles_cache_and_limits() {
    let root = std::env::temp_dir().join(format!("jmcomic-cover-branch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let source = root.join("cover.jpg");
    let image = RgbImage::from_pixel(400, 600, Rgb([10, 20, 30]));
    image.save(&source).unwrap();

    assert!(
        ensure_cover_thumbnail(&root.join("missing.jpg"), &root.join("c.jpg"), 64, 48).is_none()
    );
    let cached = root.join("cached.jpg");
    std::fs::write(&cached, b"cached").unwrap();
    assert_eq!(
        ensure_cover_thumbnail(&source, &cached, 64, 48),
        Some(cached.clone())
    );
    // 源图不比目标宽。
    assert!(ensure_cover_thumbnail(&source, &root.join("wide.jpg"), 800, 48).is_none());
    // 像素超限。
    assert!(ensure_cover_thumbnail(&source, &root.join("big.jpg"), 64, 0).is_none());
    // 缓存父路径被文件占用。
    let occupied = root.join("occupied");
    std::fs::write(&occupied, b"x").unwrap();
    assert!(ensure_cover_thumbnail(&source, &occupied.join("x.jpg"), 64, 48).is_none());
    // 正常生成缩略图。
    let thumb = root.join("thumb.jpg");
    assert_eq!(
        ensure_cover_thumbnail(&source, &thumb, 64, 48),
        Some(thumb.clone())
    );
    assert!(thumb.is_file());
    std::fs::remove_dir_all(&root).unwrap();
}

/// 封面缩略图：头部可解析但像素数据损坏、重编码体积不占优时回退原图。
#[test]
fn 封面损坏数据与重编码无收益时回退() {
    let root = std::env::temp_dir().join(format!("jmcomic-cover-bad-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();

    let valid = root.join("valid.png");
    let image = RgbaImage::from_pixel(2, 2, Rgba([1, 2, 3, 255]));
    image.save(&valid).unwrap();
    let bytes = std::fs::read(&valid).unwrap();
    // 保留 PNG 签名和 IHDR，截断像素数据：尺寸可读，解码必然失败。
    let broken = root.join("broken.png");
    std::fs::write(&broken, &bytes[..33]).unwrap();
    assert!(ensure_cover_thumbnail(&broken, &root.join("b.jpg"), 1, 48).is_none());

    // 目标宽度小于源图，但小尺寸 JPEG 重编码后体积反而更大。
    assert!(ensure_cover_thumbnail(&valid, &root.join("tiny.jpg"), 1, 48).is_none());
    std::fs::remove_dir_all(&root).unwrap();
}

/// 图片服务：缺失、目录、空文件与格式选择全部分支。
#[tokio::test]
async fn 图片服务异常与格式选择分支() {
    use jmcomic_core::config::ReaderImageTranscodeFormat;
    use std::os::unix::ffi::OsStrExt;

    let root = std::env::temp_dir().join(format!("jmcomic-serve-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let empty = root.join("empty.jpg");
    std::fs::write(&empty, b"").unwrap();
    let headers = HeaderMap::new();

    let missing = serve_plain_image(root.join("missing.jpg"), headers.clone())
        .await
        .unwrap_err();
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    // 空文件走单独分支
    let empty_err = serve_plain_image(empty.clone(), headers.clone())
        .await
        .unwrap_err();
    assert_eq!(empty_err.status, StatusCode::NOT_FOUND);

    let config = Config::default_for_dir(&root);
    let query = PageImageQuery::default();
    let dir_err = serve_image(&root, "x.jpg", "v", &headers, &config, &root, &query)
        .await
        .unwrap_err();
    assert_eq!(dir_err.status, StatusCode::NOT_FOUND);
    let empty_err = serve_image(&empty, "empty.jpg", "v", &headers, &config, &root, &query)
        .await
        .unwrap_err();
    assert_eq!(empty_err.status, StatusCode::NOT_FOUND);
    let missing_err = serve_image(
        &root.join("none.jpg"),
        "none.jpg",
        "v",
        &headers,
        &config,
        &root,
        &query,
    )
    .await
    .unwrap_err();
    assert_eq!(missing_err.status, StatusCode::NOT_FOUND);

    // 非 UTF-8 扩展名视为不支持
    let weird = std::ffi::OsStr::from_bytes(b"cover.\xff");
    assert!(!is_supported_image(std::path::Path::new(weird)));

    // 显式格式与自动格式选择
    let mut config = Config::default_for_dir(&root);
    config.reader_image_transcode_enabled = true;
    let png = root.join("a.png");
    std::fs::write(&png, b"x").unwrap();
    let bmp = root.join("a.bmp");
    std::fs::write(&bmp, b"x").unwrap();
    for (format, expected) in [
        (ReaderImageTranscodeFormat::Jpeg, ImageTarget::Jpeg),
        (ReaderImageTranscodeFormat::Webp, ImageTarget::Webp),
        (ReaderImageTranscodeFormat::Png, ImageTarget::Png),
    ] {
        config.reader_image_transcode_format = format;
        assert_eq!(choose_target(&config, &headers, &bmp), Some(expected));
    }
    config.reader_image_transcode_format = ReaderImageTranscodeFormat::Auto;
    let mut accept = HeaderMap::new();
    accept.insert(header::ACCEPT, "image/webp,image/jpeg".parse().unwrap());
    assert_eq!(
        choose_target(&config, &accept, &png),
        Some(ImageTarget::Webp)
    );
    let jpg = root.join("a.jpg");
    std::fs::write(&jpg, b"x").unwrap();
    assert_eq!(choose_target(&config, &accept, &jpg), None);
    let gif = root.join("a.gif");
    std::fs::write(&gif, b"x").unwrap();
    assert_eq!(
        choose_target(&config, &accept, &gif),
        Some(ImageTarget::Webp)
    );

    // Accept 中无等号参数、非法 q 值
    assert!(!accepts_image(
        "image/webp;foo,image/jpeg;q=bad",
        "image/jpeg"
    ));
    assert!(accepts_image("image/webp;foo", "image/webp"));

    std::fs::remove_dir_all(&root).unwrap();
}
/// 归档页面物化：扩展名缺失、缓存命中与解压失败。
#[tokio::test]
async fn materialize_archive_page_handles_cache_and_errors() {
    let root = std::env::temp_dir().join(format!("jmcomic-materialize-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let cache = root.join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    let archive = root.join("chapter.zip");
    write_zip(&archive, &[("0001.png", b"png-data")]);

    let no_ext = archive_page(&archive, Some(0), "noext");
    assert_eq!(
        materialize_archive_page(&no_ext, &cache, 1)
            .await
            .unwrap_err()
            .status,
        StatusCode::NOT_FOUND
    );

    let page = archive_page(&archive, Some(0), "0001.png");
    let cache_path = archive_entry_cache_path(&cache, &page, "png");
    std::fs::write(&cache_path, b"cached").unwrap();
    assert_eq!(
        materialize_archive_page(&page, &cache, 1)
            .await
            .expect("缓存命中"),
        cache_path
    );

    let broken = archive_page(&root.join("broken.zip"), Some(0), "0001.png");
    std::fs::write(root.join("broken.zip"), b"not-zip").unwrap();
    let err = materialize_archive_page(&broken, &cache, 1)
        .await
        .expect_err("解压失败");
    assert_eq!(err.status, StatusCode::BAD_REQUEST);
    std::fs::remove_dir_all(&root).unwrap();
}

/// 图片格式枚举的 MIME 与扩展名映射完整。
#[test]
fn image_target_mappings_are_complete() {
    assert_eq!(ImageTarget::Jpeg.mime(), "image/jpeg");
    assert_eq!(ImageTarget::Png.mime(), "image/png");
    assert_eq!(ImageTarget::Webp.mime(), "image/webp");
    assert_eq!(ImageTarget::Jpeg.extension(), "jpg");
    assert_eq!(ImageTarget::Png.extension(), "png");
    assert_eq!(ImageTarget::Webp.extension(), "webp");
    assert_eq!(ImageFormat::Png, ImageFormat::Png);
}
