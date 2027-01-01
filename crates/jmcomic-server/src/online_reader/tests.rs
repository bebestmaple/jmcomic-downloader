use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use image::{Rgb, RgbImage};
use tokio::sync::Notify;

use super::*;

/// 构造一份不含真实上游依赖的章节清单。
fn chapter(tag: &str) -> OnlineChapter {
    OnlineChapter {
        specs: vec![ChapterImageSpec {
            url: format!("https://img.test/{tag}.webp"),
            filename: format!("{tag}.webp"),
            block_num: 0,
        }],
        target: None,
    }
}

/// 缓存命中、过期、容量淘汰与清空行为。
#[tokio::test]
async fn cache_handles_ttl_eviction_and_clear() {
    let cache = OnlineChapterCache::new(Duration::from_secs(60), 1);
    let loaded = cache
        .get_or_load(1, || async { Ok(chapter("1")) })
        .await
        .expect("首次加载");
    assert_eq!(loaded.specs[0].filename, "1.webp");
    let cached = cache
        .get_or_load(1, || async { panic!("命中缓存时不应重新加载") })
        .await
        .expect("命中缓存");
    assert!(Arc::ptr_eq(&loaded, &cached));

    // 容量为 1 时加载第二章会淘汰第一章。
    cache
        .get_or_load(2, || async { Ok(chapter("2")) })
        .await
        .expect("加载第二章");
    assert!(cache.get(1).is_none());
    assert!(cache.get(2).is_some());

    cache.clear();
    assert!(cache.get(2).is_none());

    let zero_ttl = OnlineChapterCache::new(Duration::ZERO, 4);
    zero_ttl
        .get_or_load(3, || async { Ok(chapter("3")) })
        .await
        .expect("TTL 为零也能加载");
    assert!(zero_ttl.get(3).is_none());
}

/// 同一章节并发加载只触发一次上游请求，失败结果不会写入缓存。
#[tokio::test]
async fn cache_single_flights_concurrent_loads() {
    let cache = Arc::new(OnlineChapterCache::new(Duration::from_secs(60), 4));
    let count = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(Notify::new());
    let started = Arc::new(Notify::new());

    let first = {
        let cache = Arc::clone(&cache);
        let count = Arc::clone(&count);
        let gate = Arc::clone(&gate);
        let started = Arc::clone(&started);
        tokio::spawn(async move {
            cache
                .get_or_load(7, || async move {
                    count.fetch_add(1, Ordering::SeqCst);
                    started.notify_one();
                    gate.notified().await;
                    Ok(chapter("7"))
                })
                .await
        })
    };
    started.notified().await;
    let second = {
        let cache = Arc::clone(&cache);
        let count = Arc::clone(&count);
        tokio::spawn(async move {
            cache
                .get_or_load(7, || async move {
                    count.fetch_add(1, Ordering::SeqCst);
                    Ok(chapter("7"))
                })
                .await
        })
    };
    gate.notify_one();
    let first = first.await.expect("等待首个任务").expect("首个任务成功");
    let second = second
        .await
        .expect("等待第二个任务")
        .expect("第二个任务成功");
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert!(Arc::ptr_eq(&first, &second));

    let failure = cache
        .get_or_load(9, || async { Err(eyre!("上游失败")) })
        .await
        .expect_err("加载失败应透传");
    assert!(failure.to_string().contains("上游失败"));
    assert!(cache.get(9).is_none());
}

/// 缓存锁中毒后仍能继续读写，不让单次 panic 永久拖垮在线阅读。
#[test]
fn cache_recovers_from_poisoned_lock() {
    let cache = OnlineChapterCache::new(Duration::from_secs(60), 4);
    let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = cache.inner.entries.write().expect("获取写锁");
        panic!("模拟持有缓存锁时 panic");
    }));
    assert!(poisoned.is_err());
    assert!(cache.get(1).is_none());
    cache.insert(1, Arc::new(chapter("1")));
    assert!(cache.get(1).is_some());
    cache.clear();
    assert!(cache.get(1).is_none());
    let _ = OnlineChapterCache::default();
}

/// 不同章节的回源可以并行，不会因为全局加载锁互相阻塞。
#[tokio::test]
async fn cache_loads_different_chapters_concurrently() {
    let cache = Arc::new(OnlineChapterCache::new(Duration::from_secs(60), 4));
    let first_started = Arc::new(Notify::new());
    let release_first = Arc::new(Notify::new());
    let first = {
        let cache = Arc::clone(&cache);
        let started = Arc::clone(&first_started);
        let release = Arc::clone(&release_first);
        tokio::spawn(async move {
            cache
                .get_or_load(11, || async move {
                    started.notify_one();
                    release.notified().await;
                    Ok(chapter("11"))
                })
                .await
        })
    };
    first_started.notified().await;

    let second_started = Arc::new(Notify::new());
    let second = {
        let cache = Arc::clone(&cache);
        let started = Arc::clone(&second_started);
        tokio::spawn(async move {
            cache
                .get_or_load(12, || async move {
                    started.notify_one();
                    Ok(chapter("12"))
                })
                .await
        })
    };
    tokio::time::timeout(Duration::from_secs(2), second_started.notified())
        .await
        .expect("不同章节应能并行加载");
    release_first.notify_one();
    let first = first.await.expect("等待第一章").expect("第一章成功");
    let second = second.await.expect("等待第二章").expect("第二章成功");
    assert_eq!(first.specs[0].filename, "11.webp");
    assert_eq!(second.specs[0].filename, "12.webp");
}

/// 清空缓存时仍在进行的加载完成后不会写回过期条目，后续可重新加载。
#[tokio::test]
async fn cache_clear_during_load_does_not_repopulate() {
    let cache = Arc::new(OnlineChapterCache::new(Duration::from_secs(60), 4));
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let loading = {
        let cache = Arc::clone(&cache);
        let started = Arc::clone(&started);
        let release = Arc::clone(&release);
        tokio::spawn(async move {
            cache
                .get_or_load(13, || async move {
                    started.notify_one();
                    release.notified().await;
                    Ok(chapter("13"))
                })
                .await
        })
    };
    started.notified().await;
    cache.clear();
    release.notify_one();
    let loaded = loading
        .await
        .expect("等待加载任务")
        .expect("加载本身仍返回结果");
    assert_eq!(loaded.specs[0].filename, "13.webp");
    assert!(cache.get(13).is_none());

    let count = Arc::new(AtomicUsize::new(0));
    let reloaded = cache
        .get_or_load(13, || {
            let count = Arc::clone(&count);
            async move {
                count.fetch_add(1, Ordering::SeqCst);
                Ok(chapter("13"))
            }
        })
        .await
        .expect("清空后可重新加载");
    assert_eq!(reloaded.specs[0].filename, "13.webp");
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

/// 单飞期间已有其他调用写入缓存时，优先返回缓存中的最新条目。
#[tokio::test]
async fn cache_prefers_existing_entry_after_flight() {
    let cache = Arc::new(OnlineChapterCache::new(Duration::from_secs(60), 4));
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let loading = {
        let cache = Arc::clone(&cache);
        let started = Arc::clone(&started);
        let release = Arc::clone(&release);
        tokio::spawn(async move {
            cache
                .get_or_load(14, || async move {
                    started.notify_one();
                    release.notified().await;
                    Ok(chapter("new"))
                })
                .await
        })
    };
    started.notified().await;
    cache.insert(14, Arc::new(chapter("old")));
    release.notify_one();
    let loaded = loading.await.expect("等待加载任务").expect("加载成功");
    assert_eq!(loaded.specs[0].filename, "old.webp");
}

/// 漫画详情缓存命中、清空、失败不缓存与重试行为。
#[tokio::test]
async fn comic_cache_hits_clears_and_retries() {
    let cache = OnlineComicCache::new(Duration::from_secs(60), 1);
    let first = cache
        .get_or_load(21, || async {
            let comic = Comic {
                id: 21,
                ..Default::default()
            };
            Ok(comic)
        })
        .await
        .expect("首次加载漫画详情");
    assert_eq!(first.id, 21);
    let hit = cache
        .get_or_load(21, || async { panic!("命中缓存时不应重新加载") })
        .await
        .expect("命中漫画详情缓存");
    assert!(Arc::ptr_eq(&first, &hit));

    // 容量为 1 时加载第二本会淘汰第一本。
    cache
        .get_or_load(22, || async {
            let comic = Comic {
                id: 22,
                ..Default::default()
            };
            Ok(comic)
        })
        .await
        .expect("加载第二本漫画详情");
    let reloaded_first = cache
        .get_or_load(21, || async {
            let comic = Comic {
                id: 21,
                ..Default::default()
            };
            Ok(comic)
        })
        .await
        .expect("淘汰后重新加载");
    assert_eq!(reloaded_first.id, 21);

    cache.clear();
    let failure = cache
        .get_or_load(21, || async { Err(eyre!("详情接口失败")) })
        .await
        .expect_err("失败应透传");
    assert!(failure.to_string().contains("详情接口失败"));
    let retried = cache
        .get_or_load(21, || async {
            let comic = Comic {
                id: 21,
                ..Default::default()
            };
            Ok(comic)
        })
        .await
        .expect("失败后可重试");
    assert_eq!(retried.id, 21);
}

/// 版本号对章节、页码、文件名和分块数敏感。
#[test]
fn page_version_changes_with_inputs() {
    let spec = ChapterImageSpec {
        url: "https://img.test/1.webp".to_string(),
        filename: "1.webp".to_string(),
        block_num: 0,
    };
    let base = online_page_version(1, 1, &spec);
    assert!(base.starts_with(ONLINE_PAGE_VERSION_PREFIX));
    assert_eq!(base, online_page_version(1, 1, &spec));
    assert_ne!(base, online_page_version(1, 2, &spec));
    let mut moved = spec.clone();
    moved.block_num = 2;
    assert_ne!(base, online_page_version(1, 1, &moved));
    assert_eq!(
        online_page_url(9, 8, 3, "on1-x"),
        "/api/v1/online/comics/9/chapters/8/pages/3?v=on1-x"
    );
    assert_eq!(
        online_cover_url(5),
        format!("{ONLINE_COVER_BASE}/5_3x4.jpg")
    );
    // 整章暂存指纹对章节 ID 和图片清单敏感，相同清单保持稳定。
    let specs = vec![spec.clone()];
    let fingerprint = online_chapter_fingerprint(1, &specs);
    assert_eq!(fingerprint, online_chapter_fingerprint(1, &specs));
    assert_ne!(fingerprint, online_chapter_fingerprint(2, &specs));
    let changed = vec![ChapterImageSpec {
        block_num: 2,
        ..spec
    }];
    assert_ne!(fingerprint, online_chapter_fingerprint(1, &changed));
}

/// 还原编码覆盖 PNG/JPEG/WebP 及不支持的格式。
#[test]
fn encode_restored_image_handles_supported_formats() {
    let mut source = RgbImage::new(2, 4);
    for (x, y, pixel) in source.enumerate_pixels_mut() {
        *pixel = Rgb([x as u8, y as u8, 9]);
    }
    let mut png = Vec::new();
    source
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .expect("编码源图");
    let restored_png =
        restore_and_encode_online_image(Bytes::from(png), ImageFormat::Png, 2).expect("还原 PNG");
    assert_eq!(
        image::guess_format(&restored_png).unwrap(),
        ImageFormat::Png
    );

    let mut jpeg = Vec::new();
    source
        .write_to(&mut Cursor::new(&mut jpeg), ImageFormat::Jpeg)
        .expect("编码 JPEG");
    let restored_jpeg = restore_and_encode_online_image(Bytes::from(jpeg), ImageFormat::Jpeg, 0)
        .expect("还原 JPEG");
    assert_eq!(
        image::guess_format(&restored_jpeg).unwrap(),
        ImageFormat::Jpeg
    );

    let webp = encode_restored_image(source.clone(), ImageFormat::WebP).expect("编码 WebP");
    assert_eq!(image::guess_format(&webp).unwrap(), ImageFormat::WebP);
    assert!(encode_restored_image(source, ImageFormat::Bmp).is_err());
}

/// 构造指定字节内容的在线图片测试对象。
fn cached_image(bytes: &'static [u8]) -> OnlineImage {
    OnlineImage {
        bytes: Bytes::from_static(bytes),
        format: ImageFormat::Png,
    }
}

/// 同一图片并发请求只回源一次，完成后不常驻内存，失败与取消后会清理单飞状态。
#[tokio::test]
async fn image_flights_single_flight_without_retaining_finished_images() {
    let flights = Arc::new(OnlineImageFlights::new());
    let count = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(Notify::new());
    let started = Arc::new(Notify::new());

    let first = {
        let flights = Arc::clone(&flights);
        let count = Arc::clone(&count);
        let gate = Arc::clone(&gate);
        let started = Arc::clone(&started);
        tokio::spawn(async move {
            flights
                .get_or_load("same", || async move {
                    count.fetch_add(1, Ordering::SeqCst);
                    started.notify_one();
                    gate.notified().await;
                    Ok(cached_image(b"abcd"))
                })
                .await
        })
    };
    started.notified().await;
    let second = {
        let flights = Arc::clone(&flights);
        let count = Arc::clone(&count);
        tokio::spawn(async move {
            flights
                .get_or_load("same", || async move {
                    count.fetch_add(1, Ordering::SeqCst);
                    Err(eyre!("不应重复回源"))
                })
                .await
        })
    };
    tokio::task::yield_now().await;
    gate.notify_one();
    let first = first.await.expect("等待首个请求").expect("首个请求成功");
    let second = second
        .await
        .expect("等待第二个请求")
        .expect("第二个请求复用结果");
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(count.load(Ordering::SeqCst), 1);

    // 已完成的图片不会留在内存中，下一次请求会重新执行加载器（由磁盘缓存负责命中）。
    let again = flights
        .get_or_load("same", || {
            let count = Arc::clone(&count);
            async move {
                count.fetch_add(1, Ordering::SeqCst);
                Ok(cached_image(b"next"))
            }
        })
        .await
        .expect("再次加载");
    assert_eq!(again.bytes.as_ref(), b"next");
    assert_eq!(count.load(Ordering::SeqCst), 2);

    let failure = flights
        .get_or_load("bad", || async { Err(eyre!("上游失败")) })
        .await
        .expect_err("加载失败应透传");
    assert!(failure.to_string().contains("上游失败"));
    let recovered = flights
        .get_or_load("bad", || async { Ok(cached_image(b"ok")) })
        .await
        .expect("失败后仍可重试");
    assert_eq!(recovered.bytes.as_ref(), b"ok");

    // 领队请求被取消时应唤醒等待者并移除单飞条目，后续仍可重新发起。
    let cancelled = tokio::time::timeout(
        Duration::from_millis(10),
        flights.get_or_load("slow", || async {
            std::future::pending::<()>().await;
            Ok(cached_image(b"slow"))
        }),
    )
    .await;
    assert!(cancelled.is_err());
    let retried = flights
        .get_or_load("slow", || async { Ok(cached_image(b"slow")) })
        .await
        .expect("取消后可重试");
    assert_eq!(retried.bytes.as_ref(), b"slow");
}

/// 单页图片原子保存、查找、格式识别、完整页判断及失败清理。
#[tokio::test]
async fn online_page_files_save_find_and_validate_completion() {
    let dir = std::env::temp_dir().join(format!(
        "jmcomic-online-pages-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    assert!(find_online_page_file(&dir, 1).is_none());
    assert!(!online_chapter_pages_complete(&dir, 0));
    assert!(!online_chapter_pages_complete(&dir, 1));
    assert!(!online_chapter_pages_available(&dir, &dir, 0));
    assert!(!online_chapter_pages_available(&dir, &dir, 1));

    write_online_page_file(&dir, 1, ImageFormat::Png, b"page-one")
        .await
        .expect("保存第一页");
    let (path, format) = find_online_page_file(&dir, 1).expect("应找到第一页");
    assert_eq!(format, ImageFormat::Png);
    assert_eq!(std::fs::read(&path).unwrap(), b"page-one");
    assert!(find_online_page_file(&dir, 0).is_none());
    assert!(!online_chapter_pages_complete(&dir, 2));
    assert!(online_chapter_pages_complete(&dir, 1));
    assert!(online_chapter_pages_available(&dir, &dir, 1));
    assert!(!online_chapter_pages_available(&dir, &dir, 2));

    // 空文件不算已保存，避免中断留下的残图被当作完整页面。
    std::fs::write(dir.join("0002.jpg"), b"").unwrap();
    assert!(find_online_page_file(&dir, 2).is_none());
    write_online_page_file(&dir, 2, ImageFormat::Jpeg, b"page-two")
        .await
        .expect("保存第二页");
    assert!(online_chapter_pages_complete(&dir, 2));
    assert!(!online_chapter_pages_complete(&dir, 3));
    let partial = std::env::temp_dir().join(format!(
        "jmcomic-online-partial-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&partial).unwrap();
    std::fs::write(partial.join("0001.png"), b"partial-one").unwrap();
    std::fs::write(partial.join("0003.gif"), b"partial-three").unwrap();
    assert!(online_chapter_pages_available(&dir, &partial, 3));
    assert!(!online_chapter_pages_available(&dir, &partial, 4));
    let _ = std::fs::remove_dir_all(&partial);

    // 磁盘命中响应按流式 Body 返回完整页面内容与缓存头。
    let stream_response =
        online_disk_image_response(&path, ImageFormat::Png, "\"etag-1\"", CACHE_CONTROL_SHORT)
            .await
            .expect("构造磁盘响应")
            .expect("非空页面应命中");
    assert_eq!(
        stream_response
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok()),
        Some("8")
    );
    assert_eq!(
        stream_response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        Some("image/png")
    );
    let body = axum::body::to_bytes(stream_response.into_body(), usize::MAX)
        .await
        .expect("读取流式响应");
    assert_eq!(body.as_ref(), b"page-one");

    let empty_path = dir.join("9999.png");
    std::fs::write(&empty_path, b"").unwrap();
    assert!(online_disk_image_response(
        &empty_path,
        ImageFormat::Png,
        "\"empty\"",
        CACHE_CONTROL_SHORT
    )
    .await
    .expect("空文件不应报错")
    .is_none());
    assert!(online_disk_image_response(
        &dir.join("missing.png"),
        ImageFormat::Png,
        "\"missing\"",
        CACHE_CONTROL_SHORT
    )
    .await
    .expect("缺失文件不应报错")
    .is_none());

    // 其余在线阅读可产出的格式及扩展名识别。
    for (extension, format) in [
        ("jpg", ImageFormat::Jpeg),
        ("jpeg", ImageFormat::Jpeg),
        ("png", ImageFormat::Png),
        ("webp", ImageFormat::WebP),
        ("gif", ImageFormat::Gif),
    ] {
        assert_eq!(online_image_format_from_extension(extension), Some(format));
    }
    assert!(online_image_format_from_extension("bmp").is_none());
    assert_eq!(online_image_extension(ImageFormat::WebP), Some("webp"));
    assert_eq!(online_image_extension(ImageFormat::Gif), Some("gif"));
    assert!(online_image_extension(ImageFormat::Bmp).is_none());

    // 不支持保存的图片格式直接报错。
    let unsupported = write_online_page_file(&dir, 3, ImageFormat::Bmp, b"bad").await;
    assert!(unsupported.is_err());

    // 目标路径被同名目录占用时重命名失败，应清理 `.part` 临时文件并返回错误。
    let blocked = std::env::temp_dir().join(format!(
        "jmcomic-online-blocked-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(blocked.join("0001.png")).unwrap();
    let failed = write_online_page_file(&blocked, 1, ImageFormat::Png, b"blocked").await;
    assert!(failed.is_err());
    assert!(!blocked.join("0001.png.part").exists());

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&blocked);
}

/// 在线保存路径加载漫画详情失败时返回 None 且不缓存失败结果。
#[tokio::test]
async fn load_online_comic_returns_none_on_upstream_failure() {
    use crate::test_support::TestServer;
    use jmcomic_core::config::ApiDomainMode;

    let server = TestServer::with_config(|config| {
        config.api_domain_mode = ApiDomainMode::Custom;
        config.custom_api_domain = "127.0.0.1:1".to_string();
    });
    assert!(load_online_comic(&server.state, 12345).await.is_none());
    assert!(load_online_comic(&server.state, 12345).await.is_none());
}
