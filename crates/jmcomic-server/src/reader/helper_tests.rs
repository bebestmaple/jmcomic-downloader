
use std::{
    fs,
    time::{Duration, SystemTime},
};

use axum::http::{header, HeaderValue};

use super::*;

/// 书架游标：合法值可解析，任何非法格式都必须报 400。
#[test]
fn continue_cursor_parses_and_rejects_invalid_values() {
    assert_eq!(parse_continue_cursor("12:34").expect("合法游标"), (12, 34));
    for raw in ["12", "a:1", "1:b", "0:1", "1:0", "1:2:3"] {
        let err = parse_continue_cursor(raw).expect_err("非法游标应报错");
        assert_eq!(err.status, StatusCode::BAD_REQUEST);
    }
}

/// 归档文件名候选去空白、去重且保留小写。
#[test]
fn push_stem_deduplicates_and_skips_blank() {
    let mut stems = Vec::new();
    push_stem(&mut stems, "  ");
    push_stem(&mut stems, "Chapter-1");
    push_stem(&mut stems, " chapter-1 ");
    assert_eq!(stems, vec!["chapter-1".to_string()]);
}

/// 归档候选包含章节 ID、目录名与标题的简繁两种写法。
#[test]
fn archive_stem_candidates_contains_id_and_normalized_titles() {
    let stems = archive_stem_candidates(
        7,
        "第1话",
        Some("目录名"),
        Some("父目录/目录名"),
        DirNameNormalization::Disabled,
    );
    assert!(stems.contains(&"7".to_string()));
    assert!(stems.contains(&"目录名".to_string()));
    assert!(stems.contains(&"第1话".to_string()));
    assert!(stems.len() >= 4);
}

/// Accept 头需要同时匹配 MIME 与 q 值。
#[test]
fn accepts_image_respects_mime_and_quality() {
    assert!(accepts_image("*/*", "image/jpeg"));
    assert!(accepts_image("image/*", "image/webp"));
    assert!(accepts_image("text/html, image/webp;q=0.8", "image/webp"));
    assert!(!accepts_image("image/webp;q=0", "image/webp"));
    assert!(!accepts_image("image/png", "image/webp"));
    assert!(!accepts_image("image/webp;q=abc", "image/webp"));
    assert!(!accepts_image("", "image/webp"));
}

/// 自动格式选择：透明来源优先 WebP，否则按客户端支持降级。
#[test]
fn auto_target_prefers_lossless_and_falls_back() {
    let path = |name: &str| std::path::PathBuf::from(name);
    assert_eq!(
        auto_target(&path("a.PNG"), "image/webp,image/jpeg"),
        ImageTarget::Webp
    );
    assert_eq!(auto_target(&path("a.gif"), "image/jpeg"), ImageTarget::Jpeg);
    assert_eq!(auto_target(&path("a.jpg"), "image/webp"), ImageTarget::Webp);
    assert_eq!(auto_target(&path("a.jpg"), "image/png"), ImageTarget::Png);
    assert_eq!(auto_target(&path("a.jpg"), "text/html"), ImageTarget::Png);
    assert_eq!(
        auto_target(&path("a.webp"), "image/webp,image/jpeg"),
        ImageTarget::Jpeg
    );
}

/// 显式格式、同格式跳过与 Accept 不匹配的裁剪逻辑。
#[test]
fn choose_target_handles_disabled_explicit_and_same_extension() {
    let source = std::path::Path::new("page.png");
    let mut config = Config::default_for_dir(std::path::Path::new("/tmp"));
    config.reader_image_transcode_enabled = false;
    assert!(choose_target(&config, &HeaderMap::new(), source).is_none());

    config.reader_image_transcode_enabled = true;
    config.reader_image_transcode_format = ReaderImageTranscodeFormat::Jpeg;
    let mut headers = HeaderMap::new();
    headers.insert(header::ACCEPT, HeaderValue::from_static("image/jpeg"));
    assert_eq!(
        choose_target(&config, &headers, source),
        Some(ImageTarget::Jpeg)
    );
    assert!(choose_target(&config, &headers, std::path::Path::new("page.jpg")).is_none());

    headers.insert(header::ACCEPT, HeaderValue::from_static("image/webp"));
    assert!(choose_target(&config, &headers, source).is_none());

    // 非法 Accept 头按 `*/*` 处理。
    config.reader_image_transcode_format = ReaderImageTranscodeFormat::Auto;
    headers.insert(header::ACCEPT, HeaderValue::from_bytes(b"\xff").unwrap());
    assert_eq!(
        choose_target(&config, &headers, source),
        Some(ImageTarget::Webp)
    );
}

/// 扩展名统一小写，无扩展名返回空串。
#[test]
fn source_extension_is_lowercase() {
    assert_eq!(source_extension(std::path::Path::new("A.WEBP")), "webp");
    assert_eq!(source_extension(std::path::Path::new("noext")), "");
}

/// 缓存图片判定覆盖大小写与常见格式。
#[test]
fn cache_image_detection_matches_known_formats() {
    for name in [
        "a.jpg", "b.JPEG", "c.webp", "d.png", "e.gif", "f.avif", "g.bmp",
    ] {
        assert!(is_cache_image(std::path::Path::new(name)), "{name}");
    }
    for name in ["a.txt", "b", "c.jpg.part"] {
        assert!(!is_cache_image(std::path::Path::new(name)), "{name}");
    }
}

/// 单段 Range 解析的正常、边界与非法输入。
#[test]
fn parse_range_covers_all_branches() {
    assert_eq!(parse_range("bytes=0-9", 10), Some((0, 9)));
    assert_eq!(parse_range("bytes=5-", 10), Some((5, 9)));
    assert_eq!(parse_range("bytes=-3", 10), Some((7, 9)));
    assert_eq!(parse_range("bytes=-20", 10), Some((0, 9)));
    assert_eq!(parse_range("bytes=0-9", 0), None);
    assert_eq!(parse_range("items=0-9", 10), None);
    assert_eq!(parse_range("bytes=0-1,3-4", 10), None);
    assert_eq!(parse_range("bytes=-0", 10), None);
    assert_eq!(parse_range("bytes=10-", 10), None);
    assert_eq!(parse_range("bytes=0-10", 10), None);
    assert_eq!(parse_range("bytes=9-2", 10), None);
    assert_eq!(parse_range("bytes=a-b", 10), None);
    assert_eq!(parse_range("bytes=5-a", 10), None);
}

/// 416 响应带正确的 Content-Range。
#[test]
fn range_not_satisfiable_sets_content_range() {
    let response = range_not_satisfiable(123).expect("构造响应");
    assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        response.headers().get(header::CONTENT_RANGE).unwrap(),
        "bytes */123"
    );
}

/// 转码缓存路径稳定且带目标格式后缀。
#[test]
fn transcode_cache_path_is_deterministic() {
    let dir = std::path::Path::new("/tmp/cache");
    let source = std::path::Path::new("/comics/1/2/0001.png");
    let first = transcode_cache_path(dir, source, "v1", ImageTarget::Webp, 80, "m1");
    let second = transcode_cache_path(dir, source, "v1", ImageTarget::Webp, 80, "m1");
    assert_eq!(first, second);
    assert_eq!(first.extension().and_then(|ext| ext.to_str()), Some("webp"));
    assert_ne!(
        first,
        transcode_cache_path(dir, source, "v2", ImageTarget::Webp, 80, "m1")
    );
}

/// 缓存新鲜度：缺失、目录、空文件均视为过期；touch 可刷新时间。
#[test]
fn cache_freshness_and_touch_cover_edge_cases() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("运行时");
    let dir =
        std::env::temp_dir().join(format!("jmcomic-reader-cache-fresh-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.jpg");
    fs::write(&file, b"x").unwrap();
    assert!(runtime.block_on(cache_is_fresh(&file, 1)));
    assert!(!runtime.block_on(cache_is_fresh(&dir, 1)));
    assert!(!runtime.block_on(cache_is_fresh(&dir.join("missing.jpg"), 1)));
    let empty = dir.join("empty.jpg");
    fs::write(&empty, b"").unwrap();
    assert!(!runtime.block_on(cache_is_fresh(&empty, 1)));
    touch_cache(&file);
    touch_cache(&dir.join("missing.jpg"));
    fs::remove_dir_all(&dir).unwrap();
}

/// 缓存清理：TTL 过期、临时文件、超限淘汰与非图片文件。
#[test]
fn cleanup_cache_removes_expired_temporary_and_oversized_files() {
    let dir = std::env::temp_dir().join(format!("jmcomic-reader-cleanup-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    assert!(
        cleanup_reader_image_cache(&dir.join("missing"), Duration::from_secs(1), 0)
            .expect("缺失目录")
            .expired
            == 0
    );

    let old = dir.join("old.jpg");
    fs::write(&old, b"old").unwrap();
    let old_time = SystemTime::now() - Duration::from_secs(10 * 24 * 3600);
    fs::OpenOptions::new()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(old_time)
        .unwrap();

    let temp = dir.join(".upload.tmp-1");
    fs::write(&temp, b"tmp").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&temp)
        .unwrap()
        .set_modified(old_time)
        .unwrap();

    fs::write(dir.join("note.txt"), b"keep").unwrap();
    fs::create_dir(dir.join("sub")).unwrap();

    let fresh_a = dir.join("a.jpg");
    let fresh_b = dir.join("b.webp");
    fs::write(&fresh_a, vec![1u8; 8]).unwrap();
    fs::write(&fresh_b, vec![2u8; 8]).unwrap();

    let stats = cleanup_reader_image_cache(&dir, Duration::from_secs(3600), 10).expect("清理");
    assert_eq!(stats.expired, 1);
    assert_eq!(stats.temporary, 1);
    assert!(stats.oversize >= 1);
    assert!(!old.exists());
    assert!(!temp.exists());
    assert!(dir.join("note.txt").exists());
    assert!(dir.join("sub").exists());
    fs::remove_dir_all(&dir).unwrap();
}

/// 目录页判定：普通文件图片为真，子目录与文本为假。
#[test]
fn directory_pages_require_regular_image_files() {
    let dir = std::env::temp_dir().join(format!("jmcomic-reader-pages-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("nested")).unwrap();
    assert!(!directory_has_pages(&dir));
    fs::write(dir.join("nested/0001.jpg"), b"x").unwrap();
    assert!(!directory_has_pages(&dir));
    fs::write(dir.join("0001.jpg"), b"").unwrap();
    assert!(!directory_has_pages(&dir));
    fs::write(dir.join("0001.JPG"), b"x").unwrap();
    assert!(directory_has_pages(&dir));
    fs::remove_dir_all(&dir).unwrap();
}

/// 路径校验拒绝越界、缺失与类型不符。
#[test]
fn path_guards_reject_outside_and_missing_paths() {
    let root = std::env::temp_dir().join(format!("jmcomic-reader-root-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("chapter")).unwrap();
    fs::write(root.join("chapter/0001.jpg"), b"x").unwrap();
    fs::write(root.join("file.txt"), b"x").unwrap();

    let root_canon = root.canonicalize().unwrap();
    assert!(check_file_under_root(&root_canon, &root.join("chapter/0001.jpg")).is_ok());
    assert!(check_dir_under_root(&root_canon, &root.join("chapter")).is_ok());
    assert!(check_file_under_root(&root_canon, &root.join("chapter")).is_err());
    assert!(check_dir_under_root(&root_canon, &root.join("file.txt")).is_err());
    assert!(check_file_under_root(&root_canon, &root.join("missing.jpg")).is_err());
    assert!(check_dir_under_root(&root_canon, &root.join("missing")).is_err());
    assert!(check_file_under_root(&root.join("chapter"), &root.join("file.txt")).is_err());
    fs::remove_dir_all(&root).unwrap();
}

/// 测试用例：章节缓存超过 TTL 后不再命中。
#[test]
fn 章节缓存过期后不再命中() {
    let root = std::env::temp_dir().join(format!("jmcomic-ttl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let key = ChapterCacheKey {
        download_root: root.clone(),
        comic_id: 1,
        chapter_id: 2,
    };
    let cache = CHAPTER_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    cache.write().unwrap().insert(
        key,
        ChapterCacheEntry {
            source: ChapterSource::Directory(root.clone()),
            created_at: Instant::now() - CHAPTER_CACHE_TTL - Duration::from_secs(1),
        },
    );
    assert!(cached_chapter_source(&root, &root, 1, 2).is_none());
    std::fs::remove_dir_all(&root).unwrap();
}

/// 测试用例：导出扫描缓存与页面缓存超限时淘汰最旧条目。
#[test]
fn 导出扫描与页面缓存超限淘汰() {
    let export_dir =
        std::env::temp_dir().join(format!("jmcomic-scan-evict-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&export_dir);
    std::fs::create_dir_all(&export_dir).unwrap();
    let scan = EXPORT_SCAN_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    {
        let mut guard = scan.write().unwrap();
        for index in 0..CHAPTER_CACHE_MAX_ENTRIES {
            guard.insert(
                PathBuf::from(format!("/tmp/scan-{index}")),
                ExportScanEntry {
                    created_at: Instant::now(),
                    archives: Arc::new(Vec::new()),
                },
            );
        }
    }
    let archives = scan_export_archives(&export_dir);
    assert!(archives.is_empty());
    assert!(scan.read().unwrap().contains_key(&export_dir));

    let page_dir = std::env::temp_dir().join(format!("jmcomic-page-evict-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&page_dir);
    std::fs::create_dir_all(&page_dir).unwrap();
    std::fs::write(page_dir.join("0001.jpg"), b"x").unwrap();
    let pages = PAGE_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    {
        let mut guard = pages.write().unwrap();
        for index in 0..PAGE_CACHE_MAX_ENTRIES {
            guard.insert(
                ChapterSource::Directory(PathBuf::from(format!("/tmp/page-{index}"))),
                PageCacheEntry {
                    modified: None,
                    created_at: Instant::now(),
                    pages: Arc::new(Vec::new()),
                },
            );
        }
    }
    let collected = get_pages(&ChapterSource::Directory(page_dir.clone())).unwrap();
    assert_eq!(collected.len(), 1);
    assert!(pages
        .read()
        .unwrap()
        .contains_key(&ChapterSource::Directory(page_dir.clone())));

    std::fs::remove_dir_all(&export_dir).unwrap();
    std::fs::remove_dir_all(&page_dir).unwrap();
}

/// 测试用例：图片支持格式与 Accept 多段解析。
#[test]
fn 图片格式与接受头多段解析() {
    for name in ["a.jpg", "b.PNG", "c.webp", "d.gif", "e.avif", "f.bmp"] {
        assert!(is_supported_image(std::path::Path::new(name)), "{name}");
    }
    for name in ["a.txt", "b.json", "c"] {
        assert!(!is_supported_image(std::path::Path::new(name)), "{name}");
    }
    assert!(accepts_image("text/html, image/webp;q=0.9", "image/webp"));
    assert!(!accepts_image("text/html,image/webp;q=0", "image/webp"));
}
/// 阅读页 URL 同时携带版本与媒体指纹。
#[test]
fn page_url_contains_version_and_token() {
    let url = page_url(1, 2, 3, "v9", "orig");
    assert_eq!(
        url,
        "/api/v1/library/comics/1/chapters/2/pages/3?v=v9&m=orig"
    );
}
