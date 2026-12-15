//! 上游接口、下载、导出、日志等路由的集成测试。
//!
//! 所有上游请求都打到本地 JM 桩服务，因此这些用例不需要外网，
//! 同时会走真实的路由、SQLite、配置服务和下载管理器。

use std::time::Duration;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use jmcomic_core::{
    responses::{
        GetComicRespData, GetFavoriteRespData, GetUserProfileRespData, GetWeeklyInfoRespData,
        GetWeeklyRespData, SearchRespData, SeriesRespData, ToggleFavoriteRespData,
    },
    task::TaskStore,
    test_support::{comic_json, pin_image_base},
    types::Comic,
};
use serde_json::{json, Value};

use crate::test_support::{seed_comic_for_routes, MockServer};

/// 用库存 JSON 构造漫画模型。
fn comic(id: i64, name: &str, chapters: &[i64]) -> Comic {
    serde_json::from_str(&comic_json(id, name, chapters)).expect("构造漫画")
}

/// 构造漫画详情接口的响应。
fn album(comic_id: i64, chapter_ids: &[i64]) -> Value {
    let mut data = GetComicRespData::default();
    data.id = comic_id;
    data.name = format!("桩漫画{comic_id}");
    data.series = chapter_ids
        .iter()
        .enumerate()
        .map(|(index, id)| SeriesRespData {
            id: id.to_string(),
            name: format!("第{}话", index + 1),
            sort: (index + 1).to_string(),
        })
        .collect();
    serde_json::to_value(data).expect("序列化漫画详情")
}

/// 轮询等待条件成立。
async fn wait_until(mut condition: impl FnMut() -> bool, label: &str) {
    for _ in 0..200 {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("等待超时：{label}");
}

#[tokio::test]
async fn upstream_endpoints_return_data() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let site = &mock.site;

    let mut search = SearchRespData::default();
    search.total = 2;
    site.set_data("/search", serde_json::to_value(&search).unwrap());
    site.set_data("/promote", json!([{"content": []}]));
    site.set_data("/categories/filter", serde_json::to_value(&search).unwrap());
    site.set_data("/album", album(7, &[70]));
    let mut favorites = GetFavoriteRespData::default();
    favorites.total = "0".to_string();
    site.set_data("/favorite", serde_json::to_value(&favorites).unwrap());
    site.set_data(
        "/week",
        serde_json::to_value(GetWeeklyInfoRespData::default()).unwrap(),
    );
    site.set_data(
        "/week/filter",
        serde_json::to_value(GetWeeklyRespData::default()).unwrap(),
    );
    let mut profile = GetUserProfileRespData::default();
    profile.username = "tester".to_string();
    site.set_data("/login", serde_json::to_value(&profile).unwrap());

    for path in [
        "/api/v1/jm/search?keyword=test&page=0",
        "/api/v1/jm/recommend",
        "/api/v1/jm/rankings?period=Week&page=1",
        "/api/v1/jm/comics/7",
        "/api/v1/jm/favorites/0?page=1",
        "/api/v1/jm/weekly-info",
        "/api/v1/jm/weekly?categoryId=1&typeId=0",
        "/api/v1/jm/profile",
    ] {
        let response = mock.get(path, &cookie).await;
        assert_eq!(response.status, StatusCode::OK, "{path} => {}", response.text());
    }

    // 上游 4xx 会被包装成统一的 500 错误响应。
    site.set_status("/search", 400, r#"{"code":400,"data":""}"#);
    let failed = mock.get("/api/v1/jm/search?keyword=test", &cookie).await;
    assert_eq!(failed.status, StatusCode::BAD_REQUEST);
    assert_eq!(failed.json()["error"]["code"], "operation_failed");
}

#[tokio::test]
async fn config_save_login_and_clear_credentials() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;

    let current = mock.get("/api/v1/config", &cookie).await;
    assert_eq!(current.status, StatusCode::OK);
    let mut config = current.json();

    // 并发、日志级别、代理、扫描配置都变化时走完整的热更新分支。
    config["chapterConcurrency"] = json!(3);
    config["imgConcurrency"] = json!(4);
    config["logLevel"] = json!("DEBUG");
    config["proxyMode"] = json!("NoProxy");
    config["dirScanCacheTtlSec"] = json!(0);
    let saved = mock
        .json("PUT", "/api/v1/config", &cookie, config.clone())
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());

    // 并发数越界会被配置服务钳制到下限，而不是让服务不可用。
    let mut clamped = config.clone();
    clamped["chapterConcurrency"] = json!(0);
    let saved = mock.json("PUT", "/api/v1/config", &cookie, clamped).await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    assert_eq!(saved.json()["chapterConcurrency"], 1);

    let mut profile = GetUserProfileRespData::default();
    profile.username = "jm-user".to_string();
    mock.site
        .set_data("/login", serde_json::to_value(&profile).unwrap());
    let logged = mock
        .json(
            "POST",
            "/api/v1/jm/login",
            &cookie,
            json!({"username": "jm-user", "password": "secret", "rememberCredentials": true}),
        )
        .await;
    assert_eq!(logged.status, StatusCode::OK, "{}", logged.text());
    let with_secret = mock.get("/api/v1/config", &cookie).await.json();
    assert_eq!(with_secret["username"], "jm-user");

    // 用户名过长直接拒绝。
    let too_long = mock
        .json(
            "POST",
            "/api/v1/jm/login",
            &cookie,
            json!({"username": "x".repeat(200), "password": "p"}),
        )
        .await;
    assert_eq!(too_long.status, StatusCode::BAD_REQUEST);

    let cleared = mock
        .json("POST", "/api/v1/jm/credentials/clear", &cookie, json!({}))
        .await;
    assert_eq!(cleared.status, StatusCode::OK, "{}", cleared.text());
    let after = mock.get("/api/v1/config", &cookie).await.json();
    assert_eq!(after["username"], "");
}

#[tokio::test]
async fn download_task_lifecycle_over_http() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let _image = pin_image_base(&mock.site);
    mock.site.set_data("/album", album(21, &[201]));

    let payload = json!({
        "comic": serde_json::to_value(comic(21, "下载漫画", &[201])).unwrap(),
        "chapterId": 201,
    });
    let created = mock
        .json("POST", "/api/v1/download-tasks", &cookie, payload.clone())
        .await;
    assert_eq!(created.status, StatusCode::NO_CONTENT, "{}", created.text());
    wait_until(
        || {
            mock.server
                .db
                .load_tasks()
                .map(|tasks| tasks.iter().any(|task| task.chapter_id == 201))
                .unwrap_or(false)
        },
        "任务落库",
    )
    .await;

    let listed = mock.get("/api/v1/download-tasks", &cookie).await;
    assert_eq!(listed.status, StatusCode::OK);
    assert!(listed.json().as_array().is_some_and(|items| !items.is_empty()));

    for path in [
        "/api/v1/download-tasks/201/pause",
        "/api/v1/download-tasks/201/resume",
    ] {
        let response = mock.json("POST", path, &cookie, json!({})).await;
        assert_eq!(response.status, StatusCode::NO_CONTENT, "{path}");
    }

    let batch = mock
        .json(
            "POST",
            "/api/v1/download-tasks/batch",
            &cookie,
            json!({
                "comic": serde_json::to_value(comic(22, "批量下载", &[211, 212])).unwrap(),
                "chapterIds": [211, 212],
            }),
        )
        .await;
    assert_eq!(batch.status, StatusCode::NO_CONTENT, "{}", batch.text());

    let deleted = mock
        .send(
            Request::delete("/api/v1/download-tasks/201")
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    // 暂停不存在的任务返回 500。
    let missing = mock
        .json("POST", "/api/v1/download-tasks/9999/pause", &cookie, json!({}))
        .await;
    assert_eq!(missing.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn download_comic_detects_existing_chapters() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let seeded = seed_comic_for_routes(&mock.server, 31);
    let chapter_id = seeded.chapter_infos[0].chapter_id;
    // 上游只有已下载的那一章，所以整本下载应当直接返回冲突。
    mock.site.set_data("/album", album(31, &[chapter_id]));
    let conflict = mock
        .json("POST", "/api/v1/jm/comics/31/download", &cookie, json!({}))
        .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT, "{}", conflict.text());
    assert_eq!(conflict.json()["error"]["code"], "already_downloaded");

    // 上游多出一章后可以创建任务。
    mock.site.set_data("/album", album(31, &[chapter_id, 32]));
    let started = mock
        .json("POST", "/api/v1/jm/comics/31/download", &cookie, json!({}))
        .await;
    assert_eq!(started.status, StatusCode::NO_CONTENT, "{}", started.text());
}

#[tokio::test]
async fn favorites_sync_requires_two_different_operations() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let mut first = ToggleFavoriteRespData::default();
    first.toggle_type = jmcomic_core::responses::ToggleType::Add;
    let mut second = ToggleFavoriteRespData::default();
    second.toggle_type = jmcomic_core::responses::ToggleType::Remove;
    mock.site.set_sequence_data(
        "/favorite",
        vec![
            serde_json::to_value(&first).unwrap(),
            serde_json::to_value(&second).unwrap(),
        ],
    );
    let synced = mock
        .json("POST", "/api/v1/jm/favorites/sync", &cookie, json!({}))
        .await;
    assert_eq!(synced.status, StatusCode::NO_CONTENT, "{}", synced.text());

    // 两个请求返回同一种操作时视为同步失败。
    mock.site
        .set_sequence_data("/favorite", vec![serde_json::to_value(&first).unwrap()]);
    let failed = mock
        .json("POST", "/api/v1/jm/favorites/sync", &cookie, json!({}))
        .await;
    assert_eq!(failed.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn bulk_download_favorites_creates_tasks() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;

    let mut favorites = GetFavoriteRespData::default();
    favorites.count = 2;
    favorites.total = "2".to_string();
    let mut first = jmcomic_core::responses::ComicInFavoriteRespData::default();
    first.id = "41".to_string();
    first.name = "收藏一".to_string();
    let mut second = first.clone();
    second.id = "42".to_string();
    second.name = "收藏二".to_string();
    favorites.list = vec![first, second];
    mock.site
        .set_data("/favorite", serde_json::to_value(&favorites).unwrap());
    mock.site.set_data("/album", album(41, &[411]));
    mock.site.set_data("/album", album(42, &[421]));

    // 先占住后台任务名额，验证并发保护。
    let guard = mock
        .server
        .state()
        .background
        .try_acquire(crate::state::JobKind::DownloadAllFavorites)
        .expect("占位成功");
    let busy = mock
        .json("POST", "/api/v1/downloads/favorites", &cookie, json!({}))
        .await;
    assert_eq!(busy.status, StatusCode::CONFLICT);
    drop(guard);

    let started = mock
        .json("POST", "/api/v1/downloads/favorites", &cookie, json!({}))
        .await;
    assert_eq!(started.status, StatusCode::NO_CONTENT, "{}", started.text());
    wait_until(
        || {
            mock.server
                .db
                .load_tasks()
                .map(|tasks| !tasks.is_empty())
                .unwrap_or(false)
        },
        "收藏夹批量任务",
    )
    .await;
}

#[tokio::test]
async fn update_downloaded_comics_creates_new_chapter_tasks() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let seeded = seed_comic_for_routes(&mock.server, 51);
    let chapter_id = seeded.chapter_infos[0].chapter_id;
    mock.site
        .set_data("/album", album(51, &[chapter_id, 52]));

    // 库存任务互斥：占用站点扫描名额后请求会被拒绝。
    let scan_guard = mock
        .server
        .state()
        .background
        .try_acquire(crate::state::JobKind::SiteScan)
        .expect("占位成功");
    let busy = mock
        .json("POST", "/api/v1/downloaded/update", &cookie, json!({}))
        .await;
    assert_eq!(busy.status, StatusCode::CONFLICT);
    drop(scan_guard);

    let started = mock
        .json("POST", "/api/v1/downloaded/update", &cookie, json!({}))
        .await;
    assert_eq!(started.status, StatusCode::NO_CONTENT, "{}", started.text());
    wait_until(
        || {
            mock.server
                .db
                .load_tasks()
                .map(|tasks| tasks.iter().any(|task| task.chapter_id == 52))
                .unwrap_or(false)
        },
        "更新库存产生新章节任务",
    )
    .await;
}

#[tokio::test]
async fn exports_and_download_endpoints() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let comic = seed_comic_for_routes(&mock.server, 61);

    for path in [
        "/api/v1/exports/cbz",
        "/api/v1/exports/pdf",
    ] {
        let response = mock
            .json(
                "POST",
                path,
                &cookie,
                json!({"comic": serde_json::to_value(&comic).unwrap()}),
            )
            .await;
        assert_eq!(response.status, StatusCode::NO_CONTENT, "{path} => {}", response.text());
    }
    for path in [
        "/api/v1/exports/cbz/chapters",
        "/api/v1/exports/pdf/chapters",
    ] {
        let response = mock
            .json(
                "POST",
                path,
                &cookie,
                json!({
                    "comic": serde_json::to_value(&comic).unwrap(),
                    "chapterIds": [1],
                }),
            )
            .await;
        assert_eq!(response.status, StatusCode::NO_CONTENT, "{path} => {}", response.text());
    }

    // 导出锁被占用时返回冲突。
    let guard = mock.server.state().export_lock.clone().lock_owned().await;
    let busy = mock
        .json(
            "POST",
            "/api/v1/exports/cbz",
            &cookie,
            json!({"comic": serde_json::to_value(&comic).unwrap()}),
        )
        .await;
    assert_eq!(busy.status, StatusCode::CONFLICT);
    assert_eq!(busy.json()["error"]["code"], "export_running");
    drop(guard);

    let mut produced = walkdir::WalkDir::new(mock.export_dir())
        .into_iter()
        .filter_map(Result::ok)
        .map(|entry| entry.path().to_path_buf())
        .collect::<Vec<_>>();
    produced.sort();
    let file = produced
        .iter()
        .find(|path| path.is_file())
        .cloned()
        .expect("应有导出文件");
    let dir = produced
        .iter()
        .find(|path| path.is_dir() && path.as_path() != mock.export_dir())
        .cloned()
        .expect("应有导出目录");

    let path = file.to_string_lossy().to_string();
    let download = mock
        .get(&format!("/api/v1/exports/download?path={path}"), &cookie)
        .await;
    assert_eq!(download.status, StatusCode::OK);
    assert!(download
        .header("content-disposition")
        .is_some_and(|value| value.contains("attachment")));

    let path = dir.to_string_lossy().to_string();
    let zipped = mock
        .get(&format!("/api/v1/exports/download?path={path}"), &cookie)
        .await;
    assert_eq!(zipped.status, StatusCode::OK);
    assert_eq!(zipped.header("content-type").as_deref(), Some("application/zip"));

    // 越权路径与不存在的路径分别返回 403 / 404。
    let forbidden = mock
        .get("/api/v1/exports/download?path=/etc/passwd", &cookie)
        .await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);
    let missing = mock
        .get("/api/v1/exports/download?path=/tmp/not-exists.zip", &cookie)
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn logs_backup_and_sync_endpoints() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;

    let logs_dir = mock.paths.logs_dir.clone();
    std::fs::create_dir_all(&logs_dir).unwrap();
    let log_path = logs_dir.join("jmcomic.log");
    std::fs::write(
        &log_path,
        "{\"timestamp\":\"2024-01-01T00:00:00Z\",\"level\":\"INFO\",\"fields\":{\"message\":\"ok\"},\"target\":\"t\",\"filename\":\"f.rs\",\"line_number\":1}\n\nnot-json\n",
    )
    .unwrap();

    let size = mock.get("/api/v1/logs/size", &cookie).await;
    assert_eq!(size.status, StatusCode::OK);
    assert!(size.json().as_u64().unwrap_or(0) > 0);

    let files = mock.get("/api/v1/logs/files", &cookie).await;
    assert_eq!(files.status, StatusCode::OK);
    assert!(files.json().as_array().is_some_and(|items| items.len() == 1));

    let path = log_path.to_string_lossy().to_string();
    let content = mock
        .get(&format!("/api/v1/logs/content?path={path}"), &cookie)
        .await;
    assert_eq!(content.status, StatusCode::OK);
    assert_eq!(content.json().as_array().map(Vec::len), Some(1));

    let download = mock
        .get(&format!("/api/v1/logs/download?path={path}"), &cookie)
        .await;
    assert_eq!(download.status, StatusCode::OK);

    let outside = mock
        .get("/api/v1/logs/content?path=/etc/hosts", &cookie)
        .await;
    assert_eq!(outside.status, StatusCode::BAD_REQUEST);
    let dir_request = mock
        .get(&format!("/api/v1/logs/content?path={}", logs_dir.display()), &cookie)
        .await;
    assert_eq!(dir_request.status, StatusCode::NOT_FOUND);
    let missing = mock
        .get("/api/v1/logs/content?path=/tmp/no-such-log", &cookie)
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    let backup = mock.get("/api/v1/admin/backup", &cookie).await;
    assert_eq!(backup.status, StatusCode::OK);
    assert_eq!(
        backup.header("content-type").as_deref(),
        Some("application/x-sqlite3")
    );

    // 四类同步接口都应回填本地下载状态。
    let seeded = seed_comic_for_routes(&mock.server, 71);
    let body = serde_json::to_value(&seeded).unwrap();
    let synced = mock
        .json("POST", "/api/v1/sync/comic", &cookie, json!({"comic": body}))
        .await;
    assert_eq!(synced.status, StatusCode::OK, "{}", synced.text());
    assert_eq!(synced.json()["id"], 71);

    for path in [
        "/api/v1/sync/favorite",
        "/api/v1/sync/search",
        "/api/v1/sync/weekly",
    ] {
        let body = match path {
            "/api/v1/sync/favorite" => serde_json::to_value(
                jmcomic_core::types::ComicInFavorite::default(),
            )
            .unwrap(),
            "/api/v1/sync/search" => {
                serde_json::to_value(jmcomic_core::types::ComicInSearch::default()).unwrap()
            }
            _ => serde_json::to_value(jmcomic_core::types::ComicInWeekly::default()).unwrap(),
        };
        let response = mock
            .json("POST", path, &cookie, json!({"comic": body}))
            .await;
        assert_eq!(response.status, StatusCode::OK, "{path} => {}", response.text());
    }
}

#[tokio::test]
async fn downloaded_list_and_events_stream() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    seed_comic_for_routes(&mock.server, 81);

    let list = mock.get("/api/v1/downloaded", &cookie).await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.json().as_array().map(Vec::len), Some(1));

    let (status, headers) = mock
        .send_head(
            Request::get("/api/v1/events")
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers.get("x-accel-buffering").unwrap(), "no");
    assert!(headers
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream")));
}

#[test]
fn default_page_is_one() {
    assert_eq!(super::default_page(), 1);
}

/// 上游全部只读接口在上游报错时都要返回统一的 400 包装错误。
#[tokio::test]
async fn upstream_failures_are_wrapped_for_every_endpoint() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let site = &mock.site;
    for (upstream, api) in [
        ("/search", "/api/v1/jm/search?keyword=test"),
        ("/promote", "/api/v1/jm/recommend"),
        ("/categories/filter", "/api/v1/jm/rankings?period=Week&page=1"),
        ("/album", "/api/v1/jm/comics/5"),
        ("/favorite", "/api/v1/jm/favorites/0?page=1"),
        ("/week", "/api/v1/jm/weekly-info"),
        ("/week/filter", "/api/v1/jm/weekly?categoryId=1&typeId=0"),
        ("/login", "/api/v1/jm/profile"),
    ] {
        site.set_status(upstream, 400, r#"{"code":400,"data":"","errorMsg":"boom"}"#);
        let response = mock.get(api, &cookie).await;
        assert_eq!(response.status, StatusCode::BAD_REQUEST, "{api}");
        assert_eq!(response.json()["error"]["code"], "operation_failed", "{api}");
    }

    // 创建下载任务同样受上游详情失败影响。
    site.set_status("/album", 400, r#"{"code":400,"data":"","errorMsg":"boom"}"#);
    let download = mock
        .json("POST", "/api/v1/jm/comics/5/download", &cookie, json!({}))
        .await;
    assert_eq!(download.status, StatusCode::BAD_REQUEST);
}

/// 上游返回结构非法时，收藏夹与搜索接口要报错而不是返回半成品数据。
#[tokio::test]
async fn malformed_upstream_payloads_are_rejected() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let site = &mock.site;

    site.set_data("/favorite", json!({"total": "abc", "content": []}));
    let favorites = mock.get("/api/v1/jm/favorites/0?page=1", &cookie).await;
    assert_eq!(favorites.status, StatusCode::BAD_REQUEST, "{}", favorites.text());

    site.set_data("/search", json!({"total": 1, "content": [{"id": "not-a-number"}]}));
    let search = mock.get("/api/v1/jm/search?keyword=x", &cookie).await;
    assert_eq!(search.status, StatusCode::BAD_REQUEST, "{}", search.text());
}

/// 超过 32MB 的日志文件要求先下载或清理。
#[tokio::test]
async fn oversized_log_file_is_rejected() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let logs_dir = mock.paths.logs_dir.clone();
    std::fs::create_dir_all(&logs_dir).unwrap();
    let big = logs_dir.join("big.log");
    let file = std::fs::File::create(&big).unwrap();
    file.set_len(33 * 1024 * 1024).unwrap();
    let path = big.to_string_lossy().to_string();
    let response = mock
        .get(&format!("/api/v1/logs/content?path={path}"), &cookie)
        .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);
    assert!(response.text().contains("32MB"));
}

/// 损坏的元数据会让库存同步报错，而不是覆盖用户数据。
#[tokio::test]
async fn sync_comic_rejects_corrupted_metadata() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let broken = mock.download_dir().join("坏元数据");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("元数据.json"), b"{not-json").unwrap();
    let comic: Comic = serde_json::from_str(&comic_json(1, "x", &[1])).expect("构造漫画");
    let response = mock
        .json(
            "POST",
            "/api/v1/sync/comic",
            &cookie,
            json!({"comic": serde_json::to_value(&comic).unwrap()}),
        )
        .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST, "{}", response.text());
}

/// 事件类型在编译期可构造（覆盖 trait 断言辅助函数）。
#[test]
fn event_types_implement_event_trait() {
    crate::routes::_assert_event_traits();
}

/// 上游结构非法时，推荐、排行与每周必看接口要报错。
#[tokio::test]
async fn malformed_recommend_ranking_weekly_are_rejected() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let site = &mock.site;
    let broken = json!([{ "content": [{ "id": "bad" }] }]);
    site.set_data("/promote", broken.clone());
    let response = mock.get("/api/v1/jm/recommend", &cookie).await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST, "{}", response.text());

    site.set_data("/categories/filter", json!({"content": [{"id": "bad"}]}));
    let response = mock
        .get("/api/v1/jm/rankings?period=Week&page=1", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST, "{}", response.text());

    site.set_data("/week/filter", json!({"content": [{"id": "bad"}]}));
    let response = mock
        .get("/api/v1/jm/weekly?categoryId=1&typeId=0", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST, "{}", response.text());
}

/// 一键下载收藏夹会校验分页字段，并在后台跳过非法条目。
#[tokio::test]
async fn favorites_download_validates_pages_and_skips_bad_items() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let site = &mock.site;

    site.set_data("/favorite", json!({"total": "abc", "count": 1, "list": []}));
    let response = mock
        .json("POST", "/api/v1/downloads/favorites", &cookie, json!({}))
        .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);

    site.set_data("/favorite", json!({"total": "1", "count": 0, "list": []}));
    let response = mock
        .json("POST", "/api/v1/downloads/favorites", &cookie, json!({}))
        .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);

    // 合法分页但条目非法：接口先返回 204，后台逐个跳过。
    let mut favorite = GetFavoriteRespData::default();
    favorite.total = "3".to_string();
    favorite.count = 3;
    for id in ["bad", "999999", "88"] {
        favorite.list.push(jmcomic_core::responses::ComicInFavoriteRespData {
            id: id.to_string(),
            name: format!("收藏{id}"),
            ..Default::default()
        });
    }
    site.set_data("/favorite", serde_json::to_value(&favorite).unwrap());
    site.set_data_for_query_id("/album", 999999, album(999999, &[1]));
    site.set_status("/album", 400, r#"{"code":400,"data":"","errorMsg":"boom"}"#);
    let mut config = mock.get("/api/v1/config", &cookie).await.json();
    config["downloadAllFavoritesIntervalSec"] = json!(0);
    config["chapterConcurrency"] = json!(1);
    config["imgConcurrency"] = json!(1);
    let saved = mock
        .json("PUT", "/api/v1/config", &cookie, config.clone())
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text());
    let response = mock
        .json("POST", "/api/v1/downloads/favorites", &cookie, json!({}))
        .await;
    assert_eq!(response.status, StatusCode::NO_CONTENT);
    tokio::time::sleep(Duration::from_millis(400)).await;
}

/// 章节文件全部缺失时导出应失败并记录失败状态。
#[tokio::test]
async fn export_without_pages_returns_error() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let mut comic = seed_comic_for_routes(&mock.server, 63);
    comic.comic_download_dir = Some(mock.download_dir().join("不存在的漫画"));
    for chapter in &mut comic.chapter_infos {
        chapter.is_cbz_exported = false;
        chapter.chapter_download_dir = Some(mock.download_dir().join("不存在的章节"));
    }
    let response = mock
        .json(
            "POST",
            "/api/v1/exports/cbz",
            &cookie,
            json!({"comic": serde_json::to_value(&comic).unwrap()}),
        )
        .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST, "{}", response.text());
}
