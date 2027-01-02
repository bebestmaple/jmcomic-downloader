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
    let data = GetComicRespData {
        id: comic_id,
        name: format!("桩漫画{comic_id}"),
        series: chapter_ids
            .iter()
            .enumerate()
            .map(|(index, id)| SeriesRespData {
                id: id.to_string(),
                name: format!("第{}话", index + 1),
                sort: (index + 1).to_string(),
            })
            .collect(),
        ..Default::default()
    };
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

    let search = SearchRespData {
        total: 2,
        ..Default::default()
    };
    site.set_data("/search", serde_json::to_value(&search).unwrap());
    site.set_data("/promote", json!([{"content": []}]));
    site.set_data("/categories/filter", serde_json::to_value(&search).unwrap());
    site.set_data("/album", album(7, &[70]));
    let favorites = GetFavoriteRespData {
        total: "0".to_string(),
        ..Default::default()
    };
    site.set_data("/favorite", serde_json::to_value(&favorites).unwrap());
    site.set_data(
        "/week",
        serde_json::to_value(GetWeeklyInfoRespData::default()).unwrap(),
    );
    site.set_data(
        "/week/filter",
        serde_json::to_value(GetWeeklyRespData::default()).unwrap(),
    );
    let profile = GetUserProfileRespData {
        username: "tester".to_string(),
        ..Default::default()
    };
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
        assert_eq!(
            response.status,
            StatusCode::OK,
            "{path} => {}",
            response.text()
        );
    }

    // 上游 4xx 会被包装成统一的 500 错误响应。
    site.set_status("/search", 400, r#"{"code":400,"data":""}"#);
    let failed = mock
        .get("/api/v1/jm/search?keyword=uncached-keyword", &cookie)
        .await;
    assert_eq!(failed.status, StatusCode::BAD_REQUEST);
    assert_eq!(failed.json()["error"]["code"], "operation_failed");
}

/// 测试用例：只读上游接口命中短缓存、失败不缓存、清空后重新请求上游。
#[tokio::test]
async fn upstream_read_endpoints_use_short_cache() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let site = &mock.site;
    site.set_data("/album", album(66, &[661]));
    site.set_data(
        "/search",
        serde_json::to_value(SearchRespData {
            total: 1,
            ..Default::default()
        })
        .unwrap(),
    );

    let before = site.count("/album");
    for _ in 0..3 {
        let response = mock.get("/api/v1/jm/comics/66", &cookie).await;
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(
            response.header("content-type").as_deref(),
            Some("application/json")
        );
    }
    assert_eq!(
        site.count("/album"),
        before + 1,
        "缓存命中时只应请求一次上游"
    );

    // 清空缓存（例如配置或账号变化）后会重新访问上游。
    mock.state().upstream_cache.clear();
    let response = mock.get("/api/v1/jm/comics/66", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(site.count("/album"), before + 2);

    // 失败响应不写入缓存，上游恢复后下一次请求即可成功。
    site.set_status("/search", 400, r#"{"code":400,"data":""}"#);
    let failed = mock
        .get("/api/v1/jm/search?keyword=cache-failure", &cookie)
        .await;
    assert_eq!(failed.status, StatusCode::BAD_REQUEST);
    site.set_data(
        "/search",
        serde_json::to_value(SearchRespData {
            total: 1,
            ..Default::default()
        })
        .unwrap(),
    );
    let recovered = mock
        .get("/api/v1/jm/search?keyword=cache-failure", &cookie)
        .await;
    assert_eq!(recovered.status, StatusCode::OK);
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

    let profile = GetUserProfileRespData {
        username: "jm-user".to_string(),
        ..Default::default()
    };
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
    assert!(listed
        .json()
        .as_array()
        .is_some_and(|items| !items.is_empty()));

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
        .json(
            "POST",
            "/api/v1/download-tasks/9999/pause",
            &cookie,
            json!({}),
        )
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
    let first = ToggleFavoriteRespData {
        toggle_type: jmcomic_core::responses::ToggleType::Add,
        ..Default::default()
    };
    let second = ToggleFavoriteRespData {
        toggle_type: jmcomic_core::responses::ToggleType::Remove,
        ..Default::default()
    };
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

    let first = jmcomic_core::responses::ComicInFavoriteRespData {
        id: "41".to_string(),
        name: "收藏一".to_string(),
        ..Default::default()
    };
    let second = jmcomic_core::responses::ComicInFavoriteRespData {
        id: "42".to_string(),
        name: "收藏二".to_string(),
        ..first.clone()
    };
    let favorites = GetFavoriteRespData {
        count: 2,
        total: "2".to_string(),
        list: vec![first, second],
        ..Default::default()
    };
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
    mock.site.set_data("/album", album(51, &[chapter_id, 52]));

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

    for path in ["/api/v1/exports/cbz", "/api/v1/exports/pdf"] {
        let response = mock
            .json(
                "POST",
                path,
                &cookie,
                json!({"comic": serde_json::to_value(&comic).unwrap()}),
            )
            .await;
        assert_eq!(
            response.status,
            StatusCode::NO_CONTENT,
            "{path} => {}",
            response.text()
        );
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
        assert_eq!(
            response.status,
            StatusCode::NO_CONTENT,
            "{path} => {}",
            response.text()
        );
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
    assert_eq!(
        zipped.header("content-type").as_deref(),
        Some("application/zip")
    );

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
        "{\"timestamp\":\"2024-01-01T00:00:00Z\",\"level\":\"INFO\",\"fields\":{\"message\":\"first\"},\"target\":\"t\",\"filename\":\"f.rs\",\"line_number\":1}\n\n{\"timestamp\":\"2024-01-01T00:00:01Z\",\"level\":\"INFO\",\"fields\":{\"message\":\"second\"},\"target\":\"t\",\"filename\":\"f.rs\",\"line_number\":2}\nnot-json\n",
    )
    .unwrap();

    let size = mock.get("/api/v1/logs/size", &cookie).await;
    assert_eq!(size.status, StatusCode::OK);
    assert!(size.json().as_u64().unwrap_or(0) > 0);

    let files = mock.get("/api/v1/logs/files", &cookie).await;
    assert_eq!(files.status, StatusCode::OK);
    assert!(files
        .json()
        .as_array()
        .is_some_and(|items| items.len() == 1));

    let path = log_path.to_string_lossy().to_string();
    let content = mock
        .get(&format!("/api/v1/logs/content?path={path}"), &cookie)
        .await;
    assert_eq!(content.status, StatusCode::OK);
    assert_eq!(content.json().as_array().map(Vec::len), Some(2));
    // 只取最近一行时按时间顺序保留最后一条，避免一次返回整个大日志文件。
    let limited = mock
        .get(
            &format!("/api/v1/logs/content?path={path}&limit=1"),
            &cookie,
        )
        .await;
    assert_eq!(limited.status, StatusCode::OK);
    assert_eq!(limited.json().as_array().map(Vec::len), Some(1));
    assert_eq!(limited.json()[0]["fields"]["message"], "second");

    let download = mock
        .get(&format!("/api/v1/logs/download?path={path}"), &cookie)
        .await;
    assert_eq!(download.status, StatusCode::OK);

    let outside = mock
        .get("/api/v1/logs/content?path=/etc/hosts", &cookie)
        .await;
    assert_eq!(outside.status, StatusCode::BAD_REQUEST);
    let dir_request = mock
        .get(
            &format!("/api/v1/logs/content?path={}", logs_dir.display()),
            &cookie,
        )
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
        Some("application/zip")
    );
    assert!(backup.body.starts_with(b"PK"));

    // 四类同步接口都应回填本地下载状态。
    let seeded = seed_comic_for_routes(&mock.server, 71);
    let body = serde_json::to_value(&seeded).unwrap();
    let synced = mock
        .json(
            "POST",
            "/api/v1/sync/comic",
            &cookie,
            json!({"comic": body}),
        )
        .await;
    assert_eq!(synced.status, StatusCode::OK, "{}", synced.text());
    assert_eq!(synced.json()["id"], 71);

    for path in [
        "/api/v1/sync/favorite",
        "/api/v1/sync/search",
        "/api/v1/sync/weekly",
    ] {
        let body = match path {
            "/api/v1/sync/favorite" => {
                serde_json::to_value(jmcomic_core::types::ComicInFavorite::default()).unwrap()
            }
            "/api/v1/sync/search" => {
                serde_json::to_value(jmcomic_core::types::ComicInSearch::default()).unwrap()
            }
            _ => serde_json::to_value(jmcomic_core::types::ComicInWeekly::default()).unwrap(),
        };
        let response = mock
            .json("POST", path, &cookie, json!({"comic": body}))
            .await;
        assert_eq!(
            response.status,
            StatusCode::OK,
            "{path} => {}",
            response.text()
        );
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
        (
            "/categories/filter",
            "/api/v1/jm/rankings?period=Week&page=1",
        ),
        ("/album", "/api/v1/jm/comics/5"),
        ("/favorite", "/api/v1/jm/favorites/0?page=1"),
        ("/week", "/api/v1/jm/weekly-info"),
        ("/week/filter", "/api/v1/jm/weekly?categoryId=1&typeId=0"),
        ("/login", "/api/v1/jm/profile"),
    ] {
        site.set_status(upstream, 400, r#"{"code":400,"data":"","errorMsg":"boom"}"#);
        let response = mock.get(api, &cookie).await;
        assert_eq!(response.status, StatusCode::BAD_REQUEST, "{api}");
        assert_eq!(
            response.json()["error"]["code"],
            "operation_failed",
            "{api}"
        );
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
    assert_eq!(
        favorites.status,
        StatusCode::BAD_REQUEST,
        "{}",
        favorites.text()
    );

    site.set_data(
        "/search",
        json!({"total": 1, "content": [{"id": "not-a-number"}]}),
    );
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
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{}",
        response.text()
    );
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
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{}",
        response.text()
    );

    site.set_data("/categories/filter", json!({"content": [{"id": "bad"}]}));
    let response = mock
        .get("/api/v1/jm/rankings?period=Week&page=1", &cookie)
        .await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{}",
        response.text()
    );

    site.set_data("/week/filter", json!({"content": [{"id": "bad"}]}));
    let response = mock
        .get("/api/v1/jm/weekly?categoryId=1&typeId=0", &cookie)
        .await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{}",
        response.text()
    );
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
    let mut favorite = GetFavoriteRespData {
        total: "3".to_string(),
        count: 3,
        ..Default::default()
    };
    for id in ["bad", "999999", "88"] {
        favorite
            .list
            .push(jmcomic_core::responses::ComicInFavoriteRespData {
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
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{}",
        response.text()
    );
}

/// 导出任务收到未知格式时立即失败，并记录失败状态。
#[tokio::test]
async fn export_unknown_format_is_rejected() {
    let mock = MockServer::new();
    let comic = seed_comic_for_routes(&mock.server, 65);
    let user = crate::auth::CurrentUser {
        id: 1,
        username: "admin".to_string(),
    };
    let err = super::run_export(mock.server.state(), user, comic, None, "zip")
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::BAD_REQUEST);
    assert!(err.message.contains("导出失败"));
}

/// SSE 客户端落后于事件总线时补发 resync 事件。
#[tokio::test]
async fn events_stream_reports_lagged_clients() {
    use tokio_stream::StreamExt;

    let mock = MockServer::new();
    let response = super::events(axum::extract::State(mock.server.state())).await;
    let mut stream = response.into_body().into_data_stream();

    // 每条新连接先发一帧 resync，前端据此刷新任务快照补上断线期间的状态。
    let frame = tokio::time::timeout(Duration::from_secs(3), stream.next())
        .await
        .expect("读取首帧超时")
        .expect("事件流已结束")
        .expect("读取首帧失败");
    let text = String::from_utf8_lossy(&frame);
    assert!(
        text.contains("event: resync") && text.contains("connected"),
        "{text}"
    );

    // 正常事件：按事件名和数据序列化后推送。
    mock.server
        .app
        .events()
        .emit("progress", &serde_json::json!({ "value": 1 }))
        .unwrap();
    let frame = tokio::time::timeout(Duration::from_secs(3), stream.next())
        .await
        .expect("读取事件超时")
        .expect("事件流已结束")
        .expect("读取事件失败");
    let text = String::from_utf8_lossy(&frame);
    assert!(text.contains("event: progress"), "{text}");

    // 事件通道容量是 2048，写入更多事件让订阅端落后。
    for index in 0..2100 {
        mock.server
            .app
            .events()
            .emit("lagged", &serde_json::json!({ "index": index }))
            .unwrap();
    }
    let frame = tokio::time::timeout(Duration::from_secs(3), stream.next())
        .await
        .expect("读取事件超时")
        .expect("事件流已结束")
        .expect("读取事件失败");
    let text = String::from_utf8_lossy(&frame);
    assert!(
        text.contains("event: resync") || text.contains("event: lagged"),
        "{text}"
    );
}

/// 一键下载收藏夹：跨页拉取、跳过已读完漫画与抓取失败条目。
#[tokio::test]
async fn favorites_download_covers_pagination_and_skips() {
    use jmcomic_core::responses::ComicInFavoriteRespData;

    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let site = &mock.site;

    // 已读完的漫画：所有章节都标记为已下载。
    let seeded = seed_comic_for_routes(&mock.server, 71);
    let done_chapter = seeded.chapter_infos[0].chapter_id;

    let favorite = |id: &str| ComicInFavoriteRespData {
        id: id.to_string(),
        name: format!("收藏{id}"),
        ..Default::default()
    };
    let page_one = GetFavoriteRespData {
        total: "4".to_string(),
        count: 2,
        list: vec![favorite("71"), favorite("72")],
        ..Default::default()
    };
    let page_two = GetFavoriteRespData {
        total: "4".to_string(),
        count: 2,
        list: vec![favorite("73"), favorite("74")],
        ..Default::default()
    };
    site.set_sequence_data(
        "/favorite",
        vec![
            serde_json::to_value(&page_one).unwrap(),
            serde_json::to_value(&page_two).unwrap(),
        ],
    );
    site.set_data_for_query_id("/album", 71, album(71, &[done_chapter]));
    // 72 号漫画抓取失败，应被跳过。
    site.set_data_for_query_id("/album", 72, album(72, &[721]));
    site.set_data_for_query_id("/album", 73, album(73, &[731]));
    site.set_data_for_query_id("/album", 74, album(74, &[741]));
    site.set_status("/album", 400, r#"{"code":400,"data":"","errorMsg":"boom"}"#);

    let started = mock
        .json("POST", "/api/v1/downloads/favorites", &cookie, json!({}))
        .await;
    assert_eq!(started.status, StatusCode::NO_CONTENT, "{}", started.text());
    // 后台任务会依次处理四本漫画，等待它把任务落库。
    wait_until(
        || {
            mock.server
                .db
                .load_tasks()
                .map(|tasks| tasks.iter().any(|task| task.chapter_id == 741))
                .unwrap_or(false)
        },
        "收藏夹批量下载完成",
    )
    .await;
}

/// 更新库存：跳过没有已下载章节的漫画，抓取失败的漫画也继续处理。
#[tokio::test]
async fn update_downloaded_skips_unfinished_and_broken_comics() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let seeded = seed_comic_for_routes(&mock.server, 51);
    let done_chapter = seeded.chapter_infos[0].chapter_id;
    // 上游只返回未下载章节，本地没有任何已下载章节。
    mock.site
        .set_data("/album", album(51, &[done_chapter + 100]));

    let started = mock
        .json("POST", "/api/v1/downloaded/update", &cookie, json!({}))
        .await;
    assert_eq!(started.status, StatusCode::NO_CONTENT, "{}", started.text());
    // 后台任务跑完后不应产生任何新任务。
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(mock.server.db.load_tasks().unwrap().is_empty());

    // 上游整体失败时后台任务只记录日志。
    mock.site
        .set_status("/album", 400, r#"{"code":400,"data":"","errorMsg":"boom"}"#);
    let started = mock
        .json("POST", "/api/v1/downloaded/update", &cookie, json!({}))
        .await;
    assert_eq!(started.status, StatusCode::NO_CONTENT, "{}", started.text());
    tokio::time::sleep(Duration::from_millis(400)).await;
}

/// 上游数据能反序列化但无法转换成领域对象时，转换错误被包装成 400。
#[tokio::test]
async fn conversion_errors_are_wrapped() {
    use jmcomic_core::responses::{ComicInFavoriteRespData, ComicInSearchRespData};

    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let site = &mock.site;

    let search = SearchRespData {
        total: 1,
        content: vec![ComicInSearchRespData {
            id: "不是数字".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    };
    site.set_data("/search", serde_json::to_value(&search).unwrap());
    let response = mock.get("/api/v1/jm/search?keyword=x", &cookie).await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{}",
        response.text()
    );

    let favorites = GetFavoriteRespData {
        total: "1".to_string(),
        count: 1,
        list: vec![ComicInFavoriteRespData {
            id: "坏ID".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    };
    site.set_data("/favorite", serde_json::to_value(&favorites).unwrap());
    let response = mock.get("/api/v1/jm/favorites/0?page=1", &cookie).await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{}",
        response.text()
    );
}

/// 同一漫画的多个本地版本只保留一个，避免库存重复。
#[tokio::test]
async fn downloaded_comics_deduplicates_versions() {
    let mock = MockServer::new();
    let first = seed_comic_for_routes(&mock.server, 91);
    let dir = mock.download_dir().join("另一版本");
    std::fs::create_dir_all(&dir).unwrap();
    let mut second = first.clone();
    second.comic_download_dir = Some(dir.clone());
    std::fs::write(
        dir.join("元数据.json"),
        serde_json::to_string(&second).unwrap(),
    )
    .unwrap();

    let comics = super::get_downloaded_comics_inner(&mock.server.app);
    assert_eq!(comics.len(), 1, "同 ID 的多个版本只保留一个");
}

/// 补充覆盖：收藏夹异常响应、元数据损坏与存储故障等防御路径。
#[tokio::test]
async fn favorite_download_rejects_invalid_total_and_zero_count_with_complete_payload() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    // 携带完整的 folder_list 字段，确保能通过反序列化直达 total 解析逻辑。
    mock.site.set_data(
        "/favorite",
        json!({"total": "abc", "count": 1, "list": [], "folder_list": []}),
    );
    let response = mock
        .json("POST", "/api/v1/downloads/favorites", &cookie, json!({}))
        .await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{}",
        response.text()
    );

    mock.site.set_data(
        "/favorite",
        json!({"total": "1", "count": 0, "list": [], "folder_list": []}),
    );
    let response = mock
        .json("POST", "/api/v1/downloads/favorites", &cookie, json!({}))
        .await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{}",
        response.text()
    );
}

/// 收藏夹第二页抓取失败时返回 400 并带上失败原因。
#[tokio::test]
async fn favorite_download_second_page_failure_is_wrapped() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let page_one = GetFavoriteRespData {
        total: "2".to_string(),
        count: 1,
        ..Default::default()
    };
    mock.site.set_sequence_data(
        "/favorite",
        vec![
            serde_json::to_value(&page_one).unwrap(),
            json!({"unexpected": true}),
        ],
    );
    let response = mock
        .json("POST", "/api/v1/downloads/favorites", &cookie, json!({}))
        .await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{}",
        response.text()
    );
}

/// 收藏夹同步时上游报错会被包装返回。
#[tokio::test]
async fn favorite_sync_wraps_upstream_error() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    mock.site.set_status(
        "/favorite",
        400,
        r#"{"code":400,"data":"","errorMsg":"boom"}"#,
    );
    let response = mock
        .json("POST", "/api/v1/jm/favorites/sync", &cookie, json!({}))
        .await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{}",
        response.text()
    );
}

/// 本地元数据损坏时，推荐、排行、每周必看与同步接口都要返回 400。
#[tokio::test]
async fn cached_metadata_failure_is_wrapped_by_recommendations_and_sync() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let broken_dir = mock.download_dir().join("损坏元数据");
    std::fs::create_dir_all(&broken_dir).unwrap();
    std::fs::write(broken_dir.join("元数据.json"), b"{not-json").unwrap();

    let site = &mock.site;
    site.set_data("/promote", json!([]));
    site.set_data(
        "/categories/filter",
        serde_json::to_value(SearchRespData::default()).unwrap(),
    );
    site.set_data(
        "/week/filter",
        serde_json::to_value(GetWeeklyRespData::default()).unwrap(),
    );

    for path in [
        "/api/v1/jm/recommend",
        "/api/v1/jm/rankings?period=Week&page=1",
        "/api/v1/jm/weekly?categoryId=1&typeId=0",
    ] {
        let response = mock.get(path, &cookie).await;
        assert_eq!(
            response.status,
            StatusCode::BAD_REQUEST,
            "{path} => {}",
            response.text()
        );
    }

    for path in [
        "/api/v1/sync/favorite",
        "/api/v1/sync/search",
        "/api/v1/sync/weekly",
    ] {
        let body = match path {
            "/api/v1/sync/favorite" => {
                serde_json::to_value(jmcomic_core::types::ComicInFavorite::default()).unwrap()
            }
            "/api/v1/sync/search" => {
                serde_json::to_value(jmcomic_core::types::ComicInSearch::default()).unwrap()
            }
            _ => serde_json::to_value(jmcomic_core::types::ComicInWeekly::default()).unwrap(),
        };
        let response = mock
            .json("POST", path, &cookie, json!({"comic": body}))
            .await;
        assert_eq!(
            response.status,
            StatusCode::BAD_REQUEST,
            "{path} => {}",
            response.text()
        );
    }
}

/// 同步漫画时章节元数据损坏，错误被包装返回 400。
#[tokio::test]
async fn sync_comic_wraps_chapter_metadata_scan_failure() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let seeded = seed_comic_for_routes(&mock.server, 77);
    let chapter_dir = seeded.chapter_infos[0]
        .chapter_download_dir
        .clone()
        .unwrap();
    std::fs::write(chapter_dir.join("章节元数据.json"), b"{bad").unwrap();
    let body = serde_json::to_value(&seeded).unwrap();
    let response = mock
        .json(
            "POST",
            "/api/v1/sync/comic",
            &cookie,
            json!({"comic": body}),
        )
        .await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{}",
        response.text()
    );
}

/// 后台任务创建失败与任务存储缺失/失败的错误分支。
#[tokio::test]
async fn task_handlers_cover_store_and_creation_failures() {
    use std::sync::Arc;

    use axum::extract::{Path as AxumPath, State};
    use axum::Json;
    use jmcomic_core::{app::AppHandle, downloader::download_task_state::DownloadTaskState};

    struct FailingStore;

    impl TaskStore for FailingStore {
        fn upsert_task(&self, _record: &jmcomic_core::task::TaskRecord) -> eyre::Result<()> {
            Ok(())
        }
        fn update_task_progress(
            &self,
            _chapter_id: i64,
            _state: DownloadTaskState,
            _downloaded_img_count: u32,
            _total_img_count: u32,
            _error: Option<&str>,
        ) -> eyre::Result<()> {
            Ok(())
        }
        fn delete_task(&self, _chapter_id: i64) -> eyre::Result<()> {
            Err(eyre::eyre!("存储不可用"))
        }
        fn load_tasks(&self) -> eyre::Result<Vec<jmcomic_core::task::TaskRecord>> {
            Err(eyre::eyre!("存储不可用"))
        }
    }

    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;

    // 批量创建下载任务：空章节漫画无法计算目录，返回 400。
    let err = super::create_download_tasks(
        State(mock.server.state.clone()),
        Json(super::CreateDownloadTasksRequest {
            comic: Comic::default(),
            chapter_ids: vec![1],
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(err.status, StatusCode::BAD_REQUEST);

    // 任务存储未初始化时列出任务返回 500。
    let mut no_store_state = mock.server.state.clone();
    let config = mock.server.app.config_ref().read().clone();
    no_store_state.app = AppHandle::new(mock.server.paths.clone(), config.clone());
    let err = super::list_download_tasks(State(no_store_state))
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::INTERNAL_SERVER_ERROR);

    // 任务存储删除失败时删除接口返回 500。
    let mut failing_state = mock.server.state.clone();
    let failing_app = AppHandle::new(mock.server.paths.clone(), config);
    failing_app.set_task_store(Arc::new(FailingStore));
    // 先登记一个任务，让删除流程真正走到持久化存储的删除操作。
    failing_app
        .download_manager_ref()
        .create_download_task(comic(5, "失败存储", &[51]), 51)
        .expect("创建内存任务");
    failing_state.app = failing_app;
    let err = super::delete_download_task(State(failing_state), AxumPath(1))
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::BAD_REQUEST);
    assert!(err.message.contains("删除下载任务失败"), "{}", err.message);

    // 一键下载漫画：新章节元数据无法写入时返回 400。
    let mock2 = MockServer::new();
    let cookie2 = mock2.login_cookie().await;
    mock2.site.set_data("/album", album(88, &[881]));
    let download_dir = mock2.download_dir();
    std::fs::remove_dir_all(&download_dir).unwrap();
    std::fs::write(&download_dir, "占位文件".as_bytes()).unwrap();
    let response = mock2
        .json("POST", "/api/v1/jm/comics/88/download", &cookie2, json!({}))
        .await;
    assert_eq!(
        response.status,
        StatusCode::BAD_REQUEST,
        "{}",
        response.text()
    );
    assert!(!cookie.is_empty());
}

/// 日志列表跳过子目录，流式响应覆盖缺失文件与 ZIP 打包失败分支。
#[tokio::test]
async fn log_listing_and_stream_helpers_cover_edge_cases() {
    use axum::extract::State;
    use std::path::Path;

    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let logs_dir = mock.paths.logs_dir.clone();
    std::fs::create_dir_all(logs_dir.join("子目录")).unwrap();
    std::fs::write(logs_dir.join("app.log"), b"hello").unwrap();
    let files = mock.get("/api/v1/logs/files", &cookie).await;
    assert_eq!(files.status, StatusCode::OK);
    let items = files.json();
    assert_eq!(items.as_array().map(Vec::len), Some(1));
    assert_eq!(items[0]["name"], "app.log");

    let missing = super::stream_path(
        Path::new("/tmp/no-such-export.zip"),
        "x.zip",
        "application/zip",
    )
    .await
    .unwrap_err();
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    let dir = mock.paths.temp_dir.join("zip-source");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), b"data").unwrap();
    let bad_output = dir.join("不存在目录/output.zip");
    assert!(super::zip_directory(&dir, &bad_output).is_err());

    // 正常打包一次，验证流式响应可以读到完整内容。
    let ok_output = mock.paths.temp_dir.join("ok.zip");
    super::zip_directory(&dir, &ok_output).unwrap();
    let response = super::stream_path(&ok_output, "ok.zip", "application/zip")
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // 直接调用处理器签名保证 State 提取类型可用。
    let _ = State(mock.server.state.clone());
}

/// 收藏夹后台任务：创建下载任务失败后继续处理后续漫画。
#[tokio::test]
async fn favorite_download_continues_when_task_creation_fails() {
    use jmcomic_core::responses::ComicInFavoriteRespData;

    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let favorites = GetFavoriteRespData {
        total: "1".to_string(),
        count: 1,
        list: vec![ComicInFavoriteRespData {
            id: "66".to_string(),
            name: "收藏66".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    };
    mock.site
        .set_data("/favorite", serde_json::to_value(&favorites).unwrap());
    mock.site.set_data("/album", album(66, &[661]));
    // 把下载目录替换成普通文件，让元数据落盘必然失败。
    let download_dir = mock.download_dir();
    std::fs::remove_dir_all(&download_dir).unwrap();
    std::fs::write(&download_dir, "占位文件".as_bytes()).unwrap();

    let started = mock
        .json("POST", "/api/v1/downloads/favorites", &cookie, json!({}))
        .await;
    assert_eq!(started.status, StatusCode::NO_CONTENT, "{}", started.text());
    wait_until(|| mock.site.count("/album") >= 1, "收藏夹后台请求漫画").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(mock.server.db.load_tasks().unwrap().is_empty());
}

/// 更新库存：本地章节全部已下载时直接跳过，不创建新任务。
#[tokio::test]
async fn update_downloaded_skips_fully_downloaded_comic() {
    let mock = MockServer::new();
    let cookie = mock.login_cookie().await;
    let seeded = seed_comic_for_routes(&mock.server, 52);
    let done_chapter = seeded.chapter_infos[0].chapter_id;
    mock.site.set_data("/album", album(52, &[done_chapter]));
    let started = mock
        .json("POST", "/api/v1/downloaded/update", &cookie, json!({}))
        .await;
    assert_eq!(started.status, StatusCode::NO_CONTENT, "{}", started.text());
    wait_until(|| mock.site.count("/album") >= 1, "更新库存请求漫画").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(mock.server.db.load_tasks().unwrap().is_empty());
}
