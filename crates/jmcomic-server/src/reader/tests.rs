
use super::{
    accepts_image, archive_entry_cache_path, archive_stem_candidates, auto_target,
    cached_chapter_source, cleanup_reader_image_cache, collect_archive_pages, collect_page_files,
    ensure_cover_thumbnail, extract_archive_entry, find_archive_by_stem, insert_chapter_cache,
    is_supported_image, parse_range, transcode_cache_path, transcode_image, ChapterSource,
    ImageTarget,
};
use jmcomic_core::config::{Config, ReaderImageTranscodeFormat};
use std::{
    io::{Cursor, Write},
    path::Path,
    time::{Duration, SystemTime},
};

/// 测试辅助：range parser handles normal open and suffix ranges。
#[test]
fn range_parser_handles_normal_open_and_suffix_ranges() {
    assert_eq!(parse_range("bytes=0-99", 100), Some((0, 99)));
    assert_eq!(parse_range("bytes=50-", 100), Some((50, 99)));
    assert_eq!(parse_range("bytes=-20", 100), Some((80, 99)));
    assert_eq!(parse_range("bytes=100-200", 100), None);
    assert_eq!(parse_range("bytes=0-1,3-4", 100), None);
}

/// 测试辅助：image filter is case insensitive and rejects metadata。
#[test]
fn image_filter_is_case_insensitive_and_rejects_metadata() {
    assert!(is_supported_image(Path::new("0001.JPG")));
    assert!(is_supported_image(Path::new("0002.webp")));
    assert!(!is_supported_image(Path::new("章节元数据.json")));
    assert!(!is_supported_image(Path::new("0001.txt")));
}

/// 测试辅助：accept header negotiation honors wildcards and zero quality。
#[test]
fn accept_header_negotiation_honors_wildcards_and_zero_quality() {
    assert!(accepts_image(
        "image/avif,image/webp,image/jpeg,*/*;q=0.8",
        "image/webp"
    ));
    assert!(accepts_image("image/*", "image/png"));
    assert!(!accepts_image("image/webp;q=0", "image/webp"));
    assert!(!accepts_image("text/html", "image/jpeg"));
}

/// 测试辅助：auto target prefers webp for alpha sources and jpeg otherwise。
#[test]
fn auto_target_prefers_webp_for_alpha_sources_and_jpeg_otherwise() {
    assert_eq!(
        auto_target(Path::new("0001.png"), "image/webp,image/jpeg"),
        ImageTarget::Webp
    );
    assert_eq!(
        auto_target(Path::new("0001.jpg"), "image/webp,image/jpeg"),
        ImageTarget::Jpeg
    );
    assert_eq!(
        auto_target(Path::new("0001.jpg"), "image/png"),
        ImageTarget::Png
    );
}

/// 测试辅助：transcode target skips same format and low quality variants。
#[test]
fn transcode_target_skips_same_format_and_low_quality_variants() {
    let mut config = Config::default_for_dir(Path::new("."));
    config.reader_image_transcode_enabled = true;
    config.reader_image_transcode_format = ReaderImageTranscodeFormat::Auto;
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        axum::http::header::ACCEPT,
        "image/webp,image/jpeg".parse().unwrap(),
    );
    assert_eq!(
        super::choose_target(&config, &headers, Path::new("0001.png")),
        Some(ImageTarget::Webp)
    );
    assert_eq!(
        super::choose_target(&config, &headers, Path::new("0001.jpg")),
        None
    );

    headers.insert(
        axum::http::header::ACCEPT,
        "image/webp;q=0,image/jpeg;q=0".parse().unwrap(),
    );
    assert_eq!(
        super::choose_target(&config, &headers, Path::new("0001.png")),
        None
    );
}

/// 封面缩略图按比例缩放并缓存，源图较小时不生成。
#[test]
fn cover_thumbnail_resizes_and_reuses_cache() {
    let root = std::env::temp_dir().join(format!(
        "jmcomic-cover-thumb-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let source_path = root.join("cover.jpg");
    let mut source = image::RgbImage::new(800, 1200);
    for (x, y, pixel) in source.enumerate_pixels_mut() {
        *pixel = image::Rgb([
            ((x * 31 + y * 17) % 251) as u8,
            ((x * 13 + y * 47) % 241) as u8,
            ((x * 71 + y * 11) % 239) as u8,
        ]);
    }
    source.save(&source_path).unwrap();
    let cache_path = root.join("cache").join("cover.jpg");

    let thumbnail =
        ensure_cover_thumbnail(&source_path, &cache_path, 200, 48).expect("大封面应生成缩略图");
    assert!(thumbnail.is_file());
    let dimensions = image::ImageReader::open(&thumbnail)
        .unwrap()
        .into_dimensions()
        .unwrap();
    assert_eq!(dimensions.0, 200);
    assert_eq!(dimensions.1, 300);

    // 像素上限为 0 时拒绝解码，防止超大封面拖垮低配设备。
    assert!(ensure_cover_thumbnail(&source_path, &root.join("too-big.jpg"), 200, 0).is_none());

    // 第二次直接命中缓存；即使源文件被删除也不应重新编码。
    std::fs::remove_file(&source_path).unwrap();
    assert_eq!(
        ensure_cover_thumbnail(&source_path, &cache_path, 200, 48),
        Some(thumbnail)
    );

    let small_path = root.join("small.jpg");
    image::RgbImage::from_pixel(8, 6, image::Rgb([1, 2, 3]))
        .save(&small_path)
        .unwrap();
    assert!(ensure_cover_thumbnail(&small_path, &root.join("small-cache.jpg"), 320, 48).is_none());

    std::fs::remove_dir_all(root).unwrap();
}

/// 测试辅助：transcode encodes small png and writes stable cache key。
#[test]
fn transcode_encodes_small_png_and_writes_stable_cache_key() {
    let root = std::env::temp_dir().join(format!(
        "jmcomic-reader-transcode-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let source_path = root.join("0001.png");
    let mut source = image::RgbaImage::new(800, 1200);
    for (x, y, pixel) in source.enumerate_pixels_mut() {
        // 随机噪点让 PNG 体积接近真实漫画页，JPEG 才有压缩收益。
        *pixel = image::Rgba([
            ((x * 31 + y * 17) % 251) as u8,
            ((x * 13 + y * 47) % 241) as u8,
            ((x * 71 + y * 11) % 239) as u8,
            255,
        ]);
    }
    source.save(&source_path).unwrap();
    let cache_dir = root.join("cache");
    let cache_path = transcode_cache_path(
        &cache_dir,
        &source_path,
        "v1",
        ImageTarget::Jpeg,
        82,
        "orig",
    );
    let converted = transcode_image(&source_path, &cache_path, ImageTarget::Jpeg, 82, 48)
        .expect("PNG 应能转成 JPEG");
    assert!(converted > 0);
    assert!(cache_path.is_file());
    assert_eq!(
        transcode_cache_path(
            &cache_dir,
            &source_path,
            "v1",
            ImageTarget::Jpeg,
            82,
            "orig"
        ),
        cache_path
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// 测试辅助：cache cleanup removes expired oversize and stale temp files。
#[test]
fn cache_cleanup_removes_expired_oversize_and_stale_temp_files() {
    let dir = std::env::temp_dir().join(format!(
        "jmcomic-reader-cache-cleanup-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["old.jpg", "medium.webp", "recent.png", ".stale.tmp-1"] {
        std::fs::write(dir.join(name), vec![0_u8; 10]).unwrap();
    }
    let old = SystemTime::now() - Duration::from_secs(3 * 24 * 3600);
    let medium = SystemTime::now() - Duration::from_secs(2 * 3600);
    let stale_temp = SystemTime::now() - Duration::from_secs(2 * 3600);
    for (name, time) in [
        ("old.jpg", old),
        ("medium.webp", medium),
        (".stale.tmp-1", stale_temp),
    ] {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(dir.join(name))
            .unwrap();
        file.set_modified(time).unwrap();
    }

    let stats = cleanup_reader_image_cache(&dir, Duration::from_secs(24 * 3600), 10).unwrap();
    assert_eq!(stats.expired, 1);
    assert_eq!(stats.temporary, 1);
    assert_eq!(stats.oversize, 1);
    assert!(!dir.join("old.jpg").exists());
    assert!(!dir.join(".stale.tmp-1").exists());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 测试辅助：chapter cache revalidates directory after replacement。
#[test]
fn chapter_cache_revalidates_directory_after_replacement() {
    let root = std::env::temp_dir().join(format!(
        "jmcomic-reader-chapter-cache-{}-{}",
        std::process::id(),
        line!()
    ));
    let chapter = root.join("chapter");
    let export_root = root.join("export");
    std::fs::create_dir_all(&chapter).unwrap();
    std::fs::create_dir_all(&export_root).unwrap();
    let root = root.canonicalize().unwrap();
    let chapter = chapter.canonicalize().unwrap();
    let export_root = export_root.canonicalize().unwrap();
    insert_chapter_cache(
        root.clone(),
        1,
        2,
        ChapterSource::Directory(chapter.clone()),
    );
    assert_eq!(
        cached_chapter_source(&root, &export_root, 1, 2),
        Some(ChapterSource::Directory(chapter.clone()))
    );

    std::fs::remove_dir_all(&chapter).unwrap();
    assert_eq!(cached_chapter_source(&root, &export_root, 1, 2), None);

    #[cfg(unix)]
    {
        let outside = root.parent().unwrap().join(format!(
            "jmcomic-reader-outside-{}-{}",
            std::process::id(),
            line!()
        ));
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, &chapter).unwrap();
        // 章节目录被替换成指向下载目录外的链接后，缓存不能继续放行。
        assert_eq!(cached_chapter_source(&root, &export_root, 1, 2), None);
        std::fs::remove_dir_all(&outside).unwrap();
    }

    std::fs::remove_dir_all(&root).unwrap();
}

/// 测试辅助：page files are sorted and non images ignored。
#[test]
fn page_files_are_sorted_and_non_images_ignored() {
    let dir = std::env::temp_dir().join(format!(
        "jmcomic-reader-pages-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("0010.png"), b"x").unwrap();
    std::fs::write(dir.join("0002.jpg"), b"x").unwrap();
    std::fs::write(dir.join("0001.webp"), b"x").unwrap();
    std::fs::write(dir.join("0003.jpg"), b"").unwrap();
    std::fs::write(dir.join("章节元数据.json"), b"{}").unwrap();

    let pages = collect_page_files(&dir).unwrap();
    let names = pages
        .iter()
        .map(|page| page.path.file_name().unwrap().to_string_lossy().to_string())
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["0001.webp", "0002.jpg", "0010.png"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 测试辅助：archive stem candidates cover id names and both chinese variants。
#[test]
fn archive_stem_candidates_cover_id_names_and_both_chinese_variants() {
    let stems = archive_stem_candidates(
        6001,
        "第1話 歸檔",
        Some("第1話 歸檔"),
        None,
        jmcomic_core::config::DirNameNormalization::Disabled,
    );
    assert!(stems.contains(&"6001".to_string()));
    assert!(stems.contains(&"第1話 歸檔".to_string()));
    // 用户切换过简繁后，旧归档仍是另一种字形，也要能匹配。
    assert!(stems.contains(&"第1话 归档".to_string()));
    // 同一名字只保留一份。
    assert_eq!(stems.iter().filter(|stem| *stem == "第1話 歸檔").count(), 1);
}

/// 测试辅助：archive scan finds archive after dir format changed。
#[test]
fn archive_scan_finds_archive_after_dir_format_changed() {
    let root = std::env::temp_dir().join(format!(
        "jmcomic-reader-scan-{}-{}",
        std::process::id(),
        line!()
    ));
    let export_dir = root.join("exports").join("漫画").join("cbz");
    std::fs::create_dir_all(export_dir.join("旧格式")).unwrap();
    let archive_path = export_dir.join("旧格式").join("第1话 归档.cbz");
    std::fs::write(&archive_path, b"pk").unwrap();
    // 当前配置算出来的是另一个名字，直接反推找不到，只能靠扫描。
    let stems = archive_stem_candidates(
        6001,
        "第1话 归档",
        None,
        Some("第1话 归档 [6001]"),
        jmcomic_core::config::DirNameNormalization::Disabled,
    );
    let comic_export_dir = root.join("exports").join("漫画");
    let root_canonical = root.canonicalize().unwrap();
    let found = find_archive_by_stem(&comic_export_dir, &stems, &[root_canonical.as_path()])
        .expect("扫描应找到旧归档");
    assert_eq!(found, archive_path.canonicalize().unwrap());

    // 目录之外的归档仍然不能被扫描出来。
    let outside = root.parent().unwrap().join(format!(
        "jmcomic-reader-scan-outside-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::write(&outside, b"pk").unwrap();
    let outside_dir = root.join("exports").join("另一个漫画");
    std::fs::create_dir_all(&outside_dir).unwrap();
    assert!(find_archive_by_stem(&outside_dir, &stems, &[root_canonical.as_path()]).is_none());
    std::fs::remove_file(&outside).unwrap();

    std::fs::remove_dir_all(&root).unwrap();
}

/// 测试辅助：page files use natural order for unpadded names。
#[test]
fn page_files_use_natural_order_for_unpadded_names() {
    let dir = std::env::temp_dir().join(format!(
        "jmcomic-reader-natural-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["10.jpg", "2.jpg", "1.jpg", "20.jpg"] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }

    let pages = collect_page_files(&dir).unwrap();
    let names = pages
        .iter()
        .map(|page| page.path.file_name().unwrap().to_string_lossy().to_string())
        .collect::<Vec<_>>();
    // 非定宽命名时，字典序会把 10 排到 2 前面。
    assert_eq!(names, vec!["1.jpg", "2.jpg", "10.jpg", "20.jpg"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 测试辅助：archive volumes are sorted naturally。
#[test]
fn archive_volumes_are_sorted_naturally() {
    use zip::{write::SimpleFileOptions, ZipWriter};

    let root = std::env::temp_dir().join(format!(
        "jmcomic-reader-archive-volumes-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let archive_path = root.join("chapter.cbz");
    {
        let file = std::fs::File::create(&archive_path).unwrap();
        let mut writer = ZipWriter::new(file);
        for name in ["第10卷/001.jpg", "第2卷/002.jpg", "第2卷/001.jpg"] {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"page").unwrap();
        }
        writer.finish().unwrap();
    }

    let pages = collect_archive_pages(&archive_path).unwrap();
    let names = pages
        .iter()
        .map(|page| page.filename.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        vec!["第2卷/001.jpg", "第2卷/002.jpg", "第10卷/001.jpg"]
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// 测试辅助：archive pages are sorted and non images ignored。
#[test]
fn archive_pages_are_sorted_and_non_images_ignored() {
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

    let root = std::env::temp_dir().join(format!(
        "jmcomic-reader-archive-pages-{}-{}",
        std::process::id(),
        line!()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let archive_path = root.join("chapter.cbz");
    let file = std::fs::File::create(&archive_path).unwrap();
    let mut writer = ZipWriter::new(file);
    writer
        .start_file("ComicInfo.xml", SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"<ComicInfo />").unwrap();
    writer
        .start_file(
            "0002.jpg",
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
    writer.write_all(b"deflated-jpeg").unwrap();
    writer
        .start_file("0001.png", SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"stored-png").unwrap();
    writer
        .start_file("sub/0003.webp", SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"nested-webp").unwrap();
    writer.finish().unwrap();

    let pages = collect_archive_pages(&archive_path).unwrap();
    let names = pages
        .iter()
        .map(|page| page.filename.clone())
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["0001.png", "0002.jpg", "sub/0003.webp"]);
    assert!(pages.iter().all(|page| page.archive_index.is_some()));
    assert_ne!(pages[0].version, pages[1].version);

    let root = root.canonicalize().unwrap();
    let archive_path = archive_path.canonicalize().unwrap();
    insert_chapter_cache(
        root.clone(),
        1,
        2,
        ChapterSource::Archive(archive_path.clone()),
    );
    assert_eq!(
        cached_chapter_source(&root, &root, 1, 2),
        Some(ChapterSource::Archive(archive_path))
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// 测试辅助：archive entry is extracted to stable cache key。
#[test]
fn archive_entry_is_extracted_to_stable_cache_key() {
    use zip::{write::SimpleFileOptions, ZipWriter};

    let root = std::env::temp_dir().join(format!(
        "jmcomic-reader-archive-extract-{}-{}",
        std::process::id(),
        line!()
    ));
    let cache_dir = root.join("cache");
    std::fs::create_dir_all(&cache_dir).unwrap();
    let archive_path = root.join("chapter.zip");
    let mut png = Vec::new();
    let image = image::RgbImage::from_pixel(8, 12, image::Rgb([220, 80, 40]));
    image
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    {
        let file = std::fs::File::create(&archive_path).unwrap();
        let mut writer = ZipWriter::new(file);
        writer
            .start_file("0001.png", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&png).unwrap();
        writer.finish().unwrap();
    }

    let pages = collect_archive_pages(&archive_path).unwrap();
    let page = pages.first().unwrap();
    let cache_path = archive_entry_cache_path(&cache_dir, page, "png");
    assert_eq!(
        cache_path,
        archive_entry_cache_path(&cache_dir, page, "png")
    );
    extract_archive_entry(page, &cache_path).unwrap();
    assert_eq!(std::fs::read(&cache_path).unwrap(), png);
    std::fs::remove_dir_all(&root).unwrap();
}
