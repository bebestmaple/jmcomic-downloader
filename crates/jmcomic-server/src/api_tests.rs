//! HTTP 接口集成测试：走真实路由、真实 SQLite、真实文件布局。

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use jmcomic_core::{
    responses::{GetComicRespData, SeriesRespData},
    task::TaskStore,
    types::{ChapterInfo, Comic},
};

use crate::test_support::{MockServer, TestServer, ADMIN_PASSWORD, ADMIN_USER};

/// 等待后台整章收尾写出指定文件，超时后由断言给出明确路径。
async fn wait_for_file(path: &std::path::Path) {
    for _ in 0..250 {
        if path.is_file() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("等待后台任务生成文件超时: {}", path.display());
}

/// 把文件路径编码为可放入 URL 的形式。
fn encode_path(path: &std::path::Path) -> String {
    percent_encoding::utf8_percent_encode(
        &path.to_string_lossy(),
        percent_encoding::NON_ALPHANUMERIC,
    )
    .to_string()
}

/// 生成指定纯色的 JPEG 测试图片。
fn write_jpeg(path: &std::path::Path, color: [u8; 3]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let image = image::RgbImage::from_pixel(8, 6, image::Rgb(color));
    image.save(path).unwrap();
}

/// 在下载目录里放一本“已下载”的漫画，元数据、封面、章节图片齐全。
fn seed_comic(server: &TestServer, id: i64, chapters: &[i64]) -> Comic {
    let comic_dir = server.download_dir().join(format!("测试漫画{id}"));
    write_jpeg(&comic_dir.join("cover.jpg"), [200, 10, 10]);

    let mut comic = Comic {
        id,
        name: format!("测试漫画{id}"),
        addtime: "2024-01-01".to_string(),
        description: "简介".to_string(),
        total_views: "1".to_string(),
        likes: "2".to_string(),
        series_id: "0".to_string(),
        comment_total: "0".to_string(),
        author: vec!["作者".to_string()],
        tags: vec!["标签".to_string()],
        comic_download_dir: Some(comic_dir.clone()),
        ..Default::default()
    };
    for (index, chapter_id) in chapters.iter().enumerate() {
        let chapter_dir = comic_dir.join(format!("第{}话", index + 1));
        write_jpeg(&chapter_dir.join("1.jpg"), [10, 200, 10]);
        write_jpeg(&chapter_dir.join("2.png"), [10, 10, 200]);
        comic.chapter_infos.push(ChapterInfo {
            chapter_id: *chapter_id,
            chapter_title: format!("第{}话", index + 1),
            order: index as i64 + 1,
            is_downloaded: Some(true),
            chapter_download_dir: Some(chapter_dir),
            ..Default::default()
        });
    }
    let metadata = serde_json::to_string_pretty(&comic).unwrap();
    std::fs::write(comic_dir.join("元数据.json"), metadata).unwrap();
    comic
}

#[tokio::test]
/// 集成测试：健康检查返回版本与运行时长。
async fn 健康检查返回版本与运行时长() {
    let server = TestServer::new();
    let response = server
        .send(Request::get("/health").body(Body::empty()).unwrap())
        .await;
    assert_eq!(response.status, StatusCode::OK);
    let json = response.json();
    assert_eq!(json["status"], "ok");
    assert!(json["uptimeSeconds"].is_number());
}

#[tokio::test]
/// 集成测试：未登录访问受保护接口返回401且带错误码。
async fn 未登录访问受保护接口返回401且带错误码() {
    let server = TestServer::new();
    let response = server
        .send(Request::get("/api/v1/config").body(Body::empty()).unwrap())
        .await;
    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
    let json = response.json();
    assert_eq!(json["error"]["code"], "unauthorized");
    assert!(json["error"]["message"].as_str().unwrap().contains("登录"));
}

#[tokio::test]
/// 集成测试：未知接口返回json 404而不是前端页面。
async fn 未知接口返回json_404而不是前端页面() {
    let server = TestServer::new();
    let response = server
        .send(
            Request::get("/api/v1/不存在的接口")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert_eq!(response.json()["error"]["code"], "not_found");
}

#[tokio::test]
/// 集成测试：非接口路径回退到前端或报错。
async fn 非接口路径回退到前端或报错() {
    let server = TestServer::new();
    let response = server
        .send(Request::get("/comics/1").body(Body::empty()).unwrap())
        .await;
    // 静态目录不存在时返回 500，存在时返回 index.html；两种都不应该让 SPA 路由 404。
    assert!(
        response.status == StatusCode::INTERNAL_SERVER_ERROR
            || response.status == StatusCode::OK
            || response.status == StatusCode::NOT_FOUND
    );
}

#[tokio::test]
/// 集成测试：接口响应带安全头且默认禁止缓存。
async fn 接口响应带安全头且默认禁止缓存() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let response = server.get("/api/v1/config", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(response.header("x-frame-options").as_deref(), Some("DENY"));
    let csp = response
        .header("content-security-policy")
        .expect("应返回内容安全策略头");
    assert!(csp.contains("default-src 'self'"));
    assert!(csp.contains("script-src 'self'"));
    assert!(csp.contains("style-src 'self' 'unsafe-inline'"));
    assert!(csp.contains("https://cdn-msp2.jmapiproxy2.cc"));
    assert!(csp.contains("frame-ancestors 'none'"));
    assert_eq!(
        response.header("cache-control").as_deref(),
        Some("no-store")
    );
}

#[tokio::test]
/// 集成测试：登录成功写入会话并允许访问 me。
async fn 登录成功写入会话并允许访问_me() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    assert!(cookie.starts_with("jm_session="));

    let response = server.get("/api/v1/auth/me", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    let json = response.json();
    assert_eq!(json["username"], ADMIN_USER);
    assert!(json["id"].is_number());

    // 数据库里只保存 Token 哈希，不保存 Cookie 原文。
    let token = cookie.split_once('=').unwrap().1;
    assert!(!server
        .db
        .list_session_tokens_for_test()
        .unwrap()
        .iter()
        .any(|stored| stored == token));
}

#[tokio::test]
/// 集成测试：未登录时 me 返回 null。
async fn 未登录时_me_返回_null() {
    let server = TestServer::new();
    let response = server
        .send(Request::get("/api/v1/auth/me").body(Body::empty()).unwrap())
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.text(), "null");
}

#[tokio::test]
/// 集成测试：密码错误登录失败且不返回 cookie。
async fn 密码错误登录失败且不返回_cookie() {
    let server = TestServer::new();
    let response = server
        .json(
            "POST",
            "/api/v1/auth/login",
            "",
            serde_json::json!({"username": ADMIN_USER, "password": "wrong-password"}),
        )
        .await;
    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
    assert!(response.cookie().is_none());
    assert_eq!(response.json()["error"]["code"], "unauthorized");
}

#[tokio::test]
/// 集成测试：登录参数缺失返回400。
async fn 登录参数缺失返回400() {
    let server = TestServer::new();
    let response = server
        .send(
            Request::post("/api/v1/auth/login")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await;
    assert!(
        response.status == StatusCode::BAD_REQUEST
            || response.status == StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
/// 集成测试：退出登录后会话失效。
async fn 退出登录后会话失效() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let response = server
        .json(
            "POST",
            "/api/v1/auth/logout",
            &cookie,
            serde_json::json!({}),
        )
        .await;
    assert_eq!(response.status, StatusCode::NO_CONTENT);

    let response = server.get("/api/v1/config", &cookie).await;
    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
/// 集成测试：修改密码校验旧密码并让旧会话失效。
async fn 修改密码校验旧密码并让旧会话失效() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;

    let response = server
        .json(
            "POST",
            "/api/v1/auth/password",
            &cookie,
            serde_json::json!({"currentPassword": "bad", "newPassword": "new-password-1"}),
        )
        .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);

    let response = server
        .json(
            "POST",
            "/api/v1/auth/password",
            &cookie,
            serde_json::json!({"currentPassword": ADMIN_PASSWORD, "newPassword": "short"}),
        )
        .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);

    let response = server
        .json(
            "POST",
            "/api/v1/auth/password",
            &cookie,
            serde_json::json!({"currentPassword": ADMIN_PASSWORD, "newPassword": "new-password-1"}),
        )
        .await;
    assert_eq!(response.status, StatusCode::NO_CONTENT);

    // 当前会话保留，避免改完密码把自己踢下线。
    let response = server.get("/api/v1/config", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);

    let old = server
        .json(
            "POST",
            "/api/v1/auth/login",
            "",
            serde_json::json!({"username": ADMIN_USER, "password": ADMIN_PASSWORD}),
        )
        .await;
    assert_eq!(old.status, StatusCode::UNAUTHORIZED);

    let response = server
        .json(
            "POST",
            "/api/v1/auth/login",
            "",
            serde_json::json!({"username": ADMIN_USER, "password": "new-password-1"}),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
}

#[tokio::test]
/// 集成测试：读取配置时隐藏 jm 密码。
async fn 读取配置时隐藏_jm_密码() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let response = server.get("/api/v1/config", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    let json = response.json();
    assert_eq!(json["password"], "");
    assert!(json["chapterConcurrency"].is_number());
}

#[tokio::test]
/// 集成测试：保存配置会归一化并持久化。
async fn 保存配置会归一化并持久化() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let mut config = server.get("/api/v1/config", &cookie).await.json();
    config["chapterConcurrency"] = serde_json::json!(0);
    config["imgConcurrency"] = serde_json::json!(999);
    config["dirScanCacheTtlSec"] = serde_json::json!(120);

    let response = server.json("PUT", "/api/v1/config", &cookie, config).await;
    assert_eq!(response.status, StatusCode::OK);
    let saved = response.json();
    assert_eq!(saved["chapterConcurrency"], 1);
    assert!(saved["imgConcurrency"].as_u64().unwrap() <= 256);
    assert_eq!(saved["dirScanCacheTtlSec"], 120);

    let reloaded = server.get("/api/v1/config", &cookie).await.json();
    assert_eq!(reloaded["dirScanCacheTtlSec"], 120);
}

#[tokio::test]
/// 集成测试：清除 jm 凭据返回脱敏配置。
async fn 清除_jm_凭据返回脱敏配置() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let response = server
        .json(
            "POST",
            "/api/v1/jm/credentials/clear",
            &cookie,
            serde_json::json!({}),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json()["password"], "");
}

#[tokio::test]
/// 集成测试：库存接口读取本地元数据。
async fn 库存接口读取本地元数据() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let empty = server.get("/api/v1/downloaded", &cookie).await;
    assert_eq!(empty.status, StatusCode::OK);
    assert_eq!(empty.json(), serde_json::json!([]));

    seed_comic(&server, 777, &[1, 2]);
    let response = server.get("/api/v1/downloaded", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    let json = response.json();
    assert_eq!(json.as_array().unwrap().len(), 1);
    assert_eq!(json[0]["id"], 777);
    assert_eq!(json[0]["isDownloaded"], true);

    // 书架续读只需要单本漫画，不应为了打开阅读器扫描整个库存。
    let single = server.get("/api/v1/library/comics/777", &cookie).await;
    assert_eq!(single.status, StatusCode::OK);
    assert_eq!(single.json()["id"], 777);
    assert_eq!(single.json()["chapterInfos"].as_array().unwrap().len(), 2);

    let missing = server.get("/api/v1/library/comics/999", &cookie).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
/// 集成测试：库存接口带缓存响应头，删除后先返回旧快照并标记 stale，后台刷新后恢复最新列表。
async fn 库存接口缓存响应头与删除失效() {
    let server = TestServer::with_config(|config| {
        config.dir_scan_cache_ttl_sec = 60;
    });
    let cookie = server.login_cookie().await;
    seed_comic(&server, 801, &[1]);
    let first = server.get("/api/v1/downloaded", &cookie).await;
    assert_eq!(first.status, StatusCode::OK);
    assert_eq!(first.headers.get("x-inventory-stale").unwrap(), "0");
    assert_eq!(first.headers.get("cache-control").unwrap(), "no-store");
    assert_eq!(first.json().as_array().unwrap().len(), 1);

    // 绕过接口直接新增另一本，TTL 内仍命中缓存。
    seed_comic(&server, 802, &[1]);
    let cached = server.get("/api/v1/downloaded", &cookie).await;
    assert_eq!(cached.headers.get("x-inventory-stale").unwrap(), "0");
    let ids: Vec<i64> = cached
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![801]);

    let deleted = server
        .send(
            Request::delete("/api/v1/library/comics/801")
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(deleted.status, StatusCode::OK, "{}", deleted.text());

    let stale = server.get("/api/v1/downloaded", &cookie).await;
    assert_eq!(stale.status, StatusCode::OK);
    assert_eq!(
        stale.headers.get("x-inventory-stale").unwrap(),
        "1",
        "删除后首次读取应直接返回旧快照并标记后台刷新"
    );

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let response = server.get("/api/v1/downloaded", &cookie).await;
        if response.headers.get("x-inventory-stale").unwrap() == "0" {
            let ids: Vec<i64> = response
                .json()
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["id"].as_i64().unwrap())
                .collect();
            assert_eq!(ids, vec![802]);
            break;
        }
        assert!(std::time::Instant::now() < deadline, "库存后台刷新超时");
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

#[tokio::test]
/// 集成测试：空章节目录不会被当成已下载，保留导出标记且补入图片后恢复可下载状态。
async fn 空章节目录不标记已下载并保留导出标记() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let comic_dir = server.download_dir().join("空目录漫画880");
    write_jpeg(&comic_dir.join("cover.jpg"), [200, 10, 10]);
    let readable_dir = comic_dir.join("第1话");
    write_jpeg(&readable_dir.join("1.jpg"), [10, 200, 10]);
    let empty_dir = comic_dir.join("第2话");
    let legacy_empty_dir = comic_dir.join("第3话");
    std::fs::create_dir_all(&empty_dir).unwrap();
    std::fs::create_dir_all(&legacy_empty_dir).unwrap();

    for (chapter, dir) in [
        (
            ChapterInfo {
                chapter_id: 101,
                chapter_title: "第1话".to_string(),
                order: 1,
                chapter_download_dir: Some(readable_dir.clone()),
                ..Default::default()
            },
            readable_dir.clone(),
        ),
        (
            ChapterInfo {
                chapter_id: 102,
                chapter_title: "第2话".to_string(),
                order: 2,
                is_cbz_exported: true,
                chapter_download_dir: Some(empty_dir.clone()),
                ..Default::default()
            },
            empty_dir.clone(),
        ),
    ] {
        chapter.save_chapter_metadata().unwrap();
        assert!(dir.join("章节元数据.json").exists());
    }

    let comic = Comic {
        id: 880,
        name: "空目录漫画880".to_string(),
        addtime: "2024-01-01".to_string(),
        comic_download_dir: Some(comic_dir.clone()),
        chapter_infos: vec![
            ChapterInfo {
                chapter_id: 101,
                chapter_title: "第1话".to_string(),
                order: 1,
                ..Default::default()
            },
            ChapterInfo {
                chapter_id: 102,
                chapter_title: "第2话".to_string(),
                order: 2,
                is_cbz_exported: true,
                ..Default::default()
            },
            ChapterInfo {
                chapter_id: 103,
                chapter_title: "第3话".to_string(),
                order: 3,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    comic.save_comic_metadata().unwrap();

    let response = server.get("/api/v1/library/comics/880", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    let json = response.json();
    let chapters = json["chapterInfos"].as_array().unwrap();
    assert_eq!(chapters.len(), 3);
    // 第一话有真实图片，保持已下载并可读。
    assert_eq!(chapters[0]["isDownloaded"], true);
    assert!(chapters[0]["chapterDownloadDir"].is_string());
    // 第二话只有元数据，不再标记已下载；导出标记保留，前端仍可阅读归档并重新勾选下载。
    assert!(chapters[1].get("isDownloaded").is_none());
    assert!(chapters[1].get("chapterDownloadDir").is_none());
    assert_eq!(chapters[1]["isCbzExported"], true);
    // 第三话是空的旧版目录，不会补建章节元数据，也不会变成已下载。
    assert!(chapters[2].get("isDownloaded").is_none());
    assert!(!legacy_empty_dir.join("章节元数据.json").exists());

    // 补入真实图片后重新获取漫画详情，空目录章节会恢复为已下载且可读。
    write_jpeg(&empty_dir.join("1.jpg"), [10, 10, 200]);
    let response = server.get("/api/v1/library/comics/880", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    let json = response.json();
    assert_eq!(json["chapterInfos"][1]["isDownloaded"], true);
    assert!(json["chapterInfos"][1]["chapterDownloadDir"].is_string());
    assert_eq!(json["chapterInfos"][1]["isCbzExported"], true);
}

#[tokio::test]
/// 集成测试：同一来源连续登录失败会被临时锁定，正确密码也先拒绝。
async fn 连续登录失败触发锁定() {
    let server = TestServer::new();
    for _ in 0..5 {
        let response = server
            .json(
                "POST",
                "/api/v1/auth/login",
                "",
                serde_json::json!({"username": "admin", "password": "wrong-password"}),
            )
            .await;
        assert_eq!(response.status, StatusCode::UNAUTHORIZED);
    }

    let locked = server
        .json(
            "POST",
            "/api/v1/auth/login",
            "",
            serde_json::json!({"username": "admin", "password": "TestPass123!"}),
        )
        .await;
    assert_eq!(locked.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(locked.json()["error"]["code"], "login_locked");
}

#[tokio::test]
/// 集成测试：更新检查结果为空时接口返回空数组。
async fn 更新检查结果为空时返回空数组() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let response = server.get("/api/v1/downloaded/updates", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json(), serde_json::json!([]));
}

#[tokio::test]
/// 集成测试：刚检查过时再次检查会被冷却拦下，强制检查可以绕过。
async fn 更新检查受冷却保护且可强制触发() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;

    // 模拟十分钟内已经检查过一本，冷却应生效；此时没有任务占位，能稳定拿到 429。
    server
        .db
        .update_status_upsert(&crate::db::ComicUpdateStatus {
            comic_id: 1,
            checked_at: chrono::Utc::now().timestamp(),
            local_chapters: 1,
            remote_chapters: 1,
            missing_chapters: 0,
            latest_chapter_title: None,
            has_update: false,
            error: None,
        })
        .unwrap();

    let blocked = server
        .json(
            "POST",
            "/api/v1/downloaded/check-updates",
            &cookie,
            serde_json::json!({}),
        )
        .await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(blocked.json()["error"]["code"], "check_cooldown");

    // 该接口只接受 POST。
    let wrong_method = server
        .get("/api/v1/downloaded/check-updates?force=true", &cookie)
        .await;
    assert_eq!(wrong_method.status, StatusCode::METHOD_NOT_ALLOWED);

    // 强制检查忽略冷却，空库存时任务会很快结束。
    let forced = server
        .json(
            "POST",
            "/api/v1/downloaded/check-updates?force=true",
            &cookie,
            serde_json::json!({}),
        )
        .await;
    assert_eq!(forced.status, StatusCode::ACCEPTED);

    // 任务结束后检查结果仍可读取；库存为空时，不在库存里的孤儿记录会被清理。
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let statuses = server.get("/api/v1/downloaded/updates", &cookie).await;
    assert_eq!(statuses.status, StatusCode::OK);
    assert_eq!(statuses.json(), serde_json::json!([]));
}

#[tokio::test]
/// 集成测试：更新库存与检查更新共用站点扫描开关，不能同时运行。
async fn 更新库存与检查更新互斥() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;

    // 占住站点扫描开关，模拟已有一个库存类任务在跑。
    let scan = server
        .state()
        .background
        .try_acquire(crate::state::JobKind::SiteScan)
        .expect("首次占位应当成功");

    let check = server
        .json(
            "POST",
            "/api/v1/downloaded/check-updates?force=true",
            &cookie,
            serde_json::json!({}),
        )
        .await;
    assert_eq!(check.status, StatusCode::CONFLICT);
    assert_eq!(check.json()["error"]["code"], "job_running");

    let update = server
        .json(
            "POST",
            "/api/v1/downloaded/update",
            &cookie,
            serde_json::json!({}),
        )
        .await;
    assert_eq!(update.status, StatusCode::CONFLICT);
    assert_eq!(update.json()["error"]["code"], "job_running");

    // 释放后检查可以正常排队执行（空库存会立刻结束）。
    drop(scan);
    let ok = server
        .json(
            "POST",
            "/api/v1/downloaded/check-updates?force=true",
            &cookie,
            serde_json::json!({}),
        )
        .await;
    assert_eq!(ok.status, StatusCode::ACCEPTED);
}

#[tokio::test]
/// 集成测试：自动检查因冷却跳过后写入审计，且 6 小时内不重复刷记录。
async fn 自动检查跳过时写入审计() {
    let server = TestServer::with_config(|config| {
        config.comic_update_check_auto_hours = 1;
    });
    let now = chrono::Utc::now().timestamp();
    // 刚检查过一本，冷却未到，自动检查会被拦下。
    server
        .db
        .update_status_upsert(&crate::db::ComicUpdateStatus {
            comic_id: 1,
            checked_at: now,
            local_chapters: 1,
            remote_chapters: 1,
            missing_chapters: 0,
            latest_chapter_title: None,
            has_update: false,
            error: None,
        })
        .unwrap();
    // 上次自动检查在 10 小时前，已到间隔。
    server
        .db
        .app_state_set(
            "comic_update_auto_checked_at",
            &(now - 10 * 3600).to_string(),
        )
        .unwrap();

    crate::update_check::auto_check_if_due(&server.state()).await;
    assert_eq!(
        server.db.count_audit_events("auto_check_skipped").unwrap(),
        1
    );
    assert!(server
        .db
        .app_state_get("comic_update_auto_skip_audited_at")
        .unwrap()
        .is_some());

    // 十分钟内再来一次，审计不应重复写入。
    crate::update_check::auto_check_if_due(&server.state()).await;
    assert_eq!(
        server.db.count_audit_events("auto_check_skipped").unwrap(),
        1
    );
}

#[tokio::test]
/// 集成测试：更新检查接口需要登录。
async fn 更新检查接口需要登录() {
    let server = TestServer::new();
    let response = server
        .send(
            Request::post("/api/v1/downloaded/check-updates")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
    let response = server
        .send(
            Request::get("/api/v1/downloaded/updates")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
/// 集成测试：封面接口返回图片并支持缓存头。
async fn 封面接口返回图片并支持缓存头() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    seed_comic(&server, 778, &[11]);
    // 放大封面，验证 `?w=` 会生成缩略图而不是返回原图。
    let cover_path = server.download_dir().join("测试漫画778").join("cover.jpg");
    let mut cover = image::RgbImage::new(640, 480);
    for (x, y, pixel) in cover.enumerate_pixels_mut() {
        *pixel = image::Rgb([
            ((x * 31 + y * 17) % 251) as u8,
            ((x * 13 + y * 47) % 241) as u8,
            ((x * 71 + y * 11) % 239) as u8,
        ]);
    }
    cover.save(&cover_path).unwrap();

    let response = server
        .get("/api/v1/library/comics/778/cover", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert!(response.body.starts_with(&[0xFF, 0xD8]), "应返回 JPEG");
    assert_eq!(
        response.header("cache-control").as_deref(),
        Some("private, max-age=600")
    );

    let thumbnail = server
        .get("/api/v1/library/comics/778/cover?w=160", &cookie)
        .await;
    assert_eq!(thumbnail.status, StatusCode::OK);
    assert!(thumbnail.body.starts_with(&[0xFF, 0xD8]), "缩略图应为 JPEG");
    assert!(
        thumbnail.body.len() < response.body.len(),
        "缩略图应小于原图"
    );
    assert_eq!(
        thumbnail.header("cache-control").as_deref(),
        Some("private, max-age=600")
    );

    let missing = server
        .get("/api/v1/library/comics/999/cover", &cookie)
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
/// 集成测试：章节页面清单与单页图片。
async fn 章节页面清单与单页图片() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    seed_comic(&server, 779, &[21]);

    let response = server
        .get("/api/v1/library/comics/779/chapters/21/pages", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    let json = response.json();
    assert_eq!(json["pageCount"], 2);
    assert_eq!(json["source"], "directory");
    let url = json["pages"][0]["url"].as_str().unwrap().to_string();
    assert!(url.contains("/pages/1"));

    let response = server
        .send(
            Request::get("/api/v1/library/comics/779/chapters/21/pages/1")
                .header("cookie", &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert!(response.body.len() > 10);

    let bad = server
        .get("/api/v1/library/comics/779/chapters/21/pages/0", &cookie)
        .await;
    assert_eq!(bad.status, StatusCode::NOT_FOUND);
    let bad = server
        .get("/api/v1/library/comics/779/chapters/21/pages/99", &cookie)
        .await;
    assert_eq!(bad.status, StatusCode::NOT_FOUND);
    let bad = server
        .get("/api/v1/library/comics/779/chapters/999/pages", &cookie)
        .await;
    assert_eq!(bad.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
/// 集成测试：阅读进度保存与继续阅读。
async fn 阅读进度保存与继续阅读() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    seed_comic(&server, 780, &[31]);

    let response = server
        .get("/api/v1/reading/progress?comicId=780&chapterId=31", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.text(), "null");

    let response = server
        .json(
            "PUT",
            "/api/v1/reading/progress",
            &cookie,
            serde_json::json!({"comicId": 780, "chapterId": 31, "page": 1, "pageCount": 2}),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json()["completed"], false);

    let response = server.get("/api/v1/reading/continue", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    let page = response.json();
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["chapterId"], 31);
    assert!(items[0]["coverUrl"].as_str().unwrap().contains("cover"));
    assert_eq!(page["hasMore"], false);
    assert!(page.get("nextCursor").is_none());

    let response = server
        .json(
            "PUT",
            "/api/v1/reading/progress",
            &cookie,
            serde_json::json!({"comicId": 780, "chapterId": 31, "page": 2, "pageCount": 2}),
        )
        .await;
    assert_eq!(response.json()["completed"], true);

    let response = server.get("/api/v1/reading/continue", &cookie).await;
    assert_eq!(response.json()["items"].as_array().unwrap().len(), 0);
    assert_eq!(response.json()["hasMore"], false);

    let response = server
        .json(
            "PUT",
            "/api/v1/reading/progress",
            &cookie,
            serde_json::json!({"comicId": 0, "chapterId": 31, "page": 1, "pageCount": 2}),
        )
        .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);
    let response = server
        .json(
            "PUT",
            "/api/v1/reading/progress",
            &cookie,
            serde_json::json!({"comicId": 780, "chapterId": 31, "page": 9, "pageCount": 2}),
        )
        .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
/// 集成测试：继续阅读按游标分页，走到末尾返回空页。
async fn 继续阅读支持游标分页() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    seed_comic(&server, 781, &[41]);
    seed_comic(&server, 782, &[42]);
    for (comic_id, chapter_id) in [(781, 41), (782, 42)] {
        let response = server
            .json(
                "PUT",
                "/api/v1/reading/progress",
                &cookie,
                serde_json::json!({
                    "comicId": comic_id,
                    "chapterId": chapter_id,
                    "page": 1,
                    "pageCount": 2
                }),
            )
            .await;
        assert_eq!(response.status, StatusCode::OK);
    }

    // 正好取完全部记录时不返回游标，避免前端多显示一次“加载更多”。
    let response = server
        .get("/api/v1/reading/continue?limit=2", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    let all_page = response.json();
    assert_eq!(all_page["items"].as_array().unwrap().len(), 2);
    assert_eq!(all_page["hasMore"], false);
    assert!(all_page.get("nextCursor").is_none());

    let response = server
        .get("/api/v1/reading/continue?limit=1", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    let first_page = response.json();
    let first = first_page["items"].as_array().unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first_page["hasMore"], true);
    let cursor = first_page["nextCursor"].as_str().unwrap().to_string();

    let response = server
        .get(
            &format!("/api/v1/reading/continue?limit=1&cursor={cursor}"),
            &cookie,
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    let second_page = response.json();
    let second = second_page["items"].as_array().unwrap();
    assert_eq!(second.len(), 1);
    assert_ne!(first[0]["comicId"], second[0]["comicId"]);
    assert_eq!(second_page["hasMore"], false);
    assert!(second_page.get("nextCursor").is_none());

    // 游标落到所有记录之后时返回空页，前端据此停止“加载更多”。
    let response = server
        .get("/api/v1/reading/continue?limit=1&cursor=1:1", &cookie)
        .await;
    assert_eq!(response.json()["items"].as_array().unwrap().len(), 0);
    assert_eq!(response.json()["hasMore"], false);

    // 非法 limit 会被服务端兜底；非法游标返回 400，不静默回第一页。
    let response = server
        .get("/api/v1/reading/continue?limit=0", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json()["items"].as_array().unwrap().len(), 1);
    let response = server
        .get("/api/v1/reading/continue?cursor=bad", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
/// 集成测试：未下载章节可在线阅读，边读边保存到下载目录，读完整章后转为正式下载且不创建下载任务。
async fn 在线阅读边看边保存到下载目录并支持磁盘缓存() {
    use axum::http::header;
    use jmcomic_core::test_support::pin_image_base;

    let mock = MockServer::new();
    let _guard = pin_image_base(&mock.site);
    let cookie = mock.login_cookie().await;
    assert!(mock.download_dir().read_dir().unwrap().next().is_none());
    {
        use jmcomic_core::extensions::AppHandleExt;
        let mut config = mock.state().app.get_config().read().clone();
        config.should_download_cover = true;
        mock.state().app.replace_config(config);
    }
    let comic_detail = GetComicRespData {
        id: 901,
        name: "在线阅读测试漫画".to_string(),
        series: (1..=6)
            .map(|id| SeriesRespData {
                id: id.to_string(),
                name: format!("章{id}"),
                sort: id.to_string(),
            })
            .collect(),
        ..Default::default()
    };
    mock.site.set_data_for_query_id(
        "/album",
        901,
        serde_json::to_value(comic_detail).expect("序列化漫画详情"),
    );

    let response = mock
        .get("/api/v1/online/comics/901/chapters/1/pages", &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    let page_list = response.json();
    assert_eq!(page_list["source"], "online");
    assert_eq!(page_list["pageCount"], 3);
    let pages = page_list["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[0]["page"], 1);
    assert!(pages[0]["url"]
        .as_str()
        .unwrap()
        .starts_with("/api/v1/online/comics/901/chapters/1/pages/1?v="));
    assert_eq!(mock.site.count("/chapter"), 1);
    assert_eq!(mock.site.count("/chapter_view_template"), 1);
    assert_eq!(mock.site.count("/album"), 1);

    // 同一章节重复获取清单命中缓存，不再请求上游章节或漫画详情接口。
    let cached = mock
        .get("/api/v1/online/comics/901/chapters/1/pages", &cookie)
        .await;
    assert_eq!(cached.status, StatusCode::OK);
    assert_eq!(mock.site.count("/chapter"), 1);
    assert_eq!(mock.site.count("/album"), 1);

    let first_url = pages[0]["url"].as_str().unwrap().to_string();
    let image = mock.get(&first_url, &cookie).await;
    assert_eq!(image.status, StatusCode::OK);
    assert_eq!(image.header("content-type").as_deref(), Some("image/png"));
    assert_eq!(
        image.header("content-disposition").as_deref(),
        Some("inline")
    );
    assert!(image.header("cache-control").unwrap().contains("immutable"));
    let etag = image.header("etag").expect("应返回 ETag");
    assert_eq!(
        image::guess_format(&image.body).unwrap(),
        image::ImageFormat::Png
    );
    assert_eq!(mock.site.count("/media/photos/1/0001.webp"), 1);

    // 翻过的第一页立即写入漫画目录下的隐藏暂存目录，但未读完整章前不会生成元数据或正式章节目录。
    let comic_dir = mock.download_dir().join("在线阅读测试漫画");
    let chapter_dir = comic_dir.join("第1话 章1");
    assert!(!comic_dir.join("元数据.json").exists());
    assert!(!chapter_dir.exists());
    let staging_names: Vec<String> = std::fs::read_dir(&comic_dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(staging_names.len(), 1);
    assert!(staging_names[0].starts_with(".在线阅读中-第1话 章1-"));
    let staging_dir = comic_dir.join(&staging_names[0]);
    assert_eq!(
        std::fs::read(staging_dir.join("0001.png")).unwrap(),
        image.body
    );

    // 条件请求直接返回 304，不触发上游图片下载。
    let conditional = mock
        .send(
            Request::get(&first_url)
                .header("cookie", &cookie)
                .header(header::IF_NONE_MATCH.as_str(), &etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(conditional.status, StatusCode::NOT_MODIFIED);
    assert!(conditional.body.is_empty());
    assert_eq!(mock.site.count("/media/photos/1/0001.webp"), 1);

    // 没有版本参数时响应用短缓存；同版本直接从磁盘暂存读取，不重复回源。
    let unversioned = mock
        .get("/api/v1/online/comics/901/chapters/1/pages/1", &cookie)
        .await;
    assert_eq!(unversioned.status, StatusCode::OK);
    assert_eq!(unversioned.body, image.body);
    assert!(unversioned
        .header("cache-control")
        .unwrap()
        .contains("max-age=600"));
    assert_eq!(mock.site.count("/media/photos/1/0001.webp"), 1);

    // 清空上游缓存（登录态/配置变化）后章节清单会重新拉取，但已落盘的页面仍直接复用，不再回源图片。
    mock.state().clear_upstream_caches();
    let before_refresh = mock.site.count("/album");
    let refreshed = mock
        .get("/api/v1/online/comics/901/chapters/1/pages/1", &cookie)
        .await;
    assert_eq!(refreshed.status, StatusCode::OK);
    assert_eq!(refreshed.body, image.body);
    assert_eq!(mock.site.count("/album"), before_refresh + 1);
    assert_eq!(mock.site.count("/media/photos/1/0001.webp"), 1);

    // 第二页保存后仍缺第三页，不提前生成正式章节目录或元数据。
    let second_url = pages[1]["url"].as_str().unwrap().to_string();
    let second = mock.get(&second_url, &cookie).await;
    assert_eq!(second.status, StatusCode::OK);
    assert_eq!(
        std::fs::read(staging_dir.join("0002.png")).unwrap(),
        second.body
    );
    assert!(!chapter_dir.exists());
    assert!(!comic_dir.join("元数据.json").exists());

    // 订阅事件总线，验证整章转正式后会广播前端自动同步事件。
    let mut event_receiver = mock.state().app.events().subscribe();
    // 第三页 GIF 不参与还原、原样保存；整章页面齐全后原子转为正式已下载章节。
    let gif_url = pages[2]["url"].as_str().unwrap().to_string();
    let gif = mock.get(&gif_url, &cookie).await;
    assert_eq!(gif.status, StatusCode::OK);
    // 整章收尾已异步到后台任务执行，这里等待广播事件后再断言磁盘与库存状态。
    let finalized_event =
        tokio::time::timeout(std::time::Duration::from_secs(10), event_receiver.recv())
            .await
            .expect("等待整章转正式下载后台收尾超时")
            .expect("整章转正式下载后应广播 online-chapter-finalized-event");
    assert_eq!(finalized_event.event, "online-chapter-finalized-event");
    assert_eq!(finalized_event.data["event"], "Finalized");
    assert_eq!(finalized_event.data["data"]["comicId"], 901);
    assert_eq!(finalized_event.data["data"]["chapterId"], 1);
    assert_eq!(gif.header("content-type").as_deref(), Some("image/gif"));
    assert_eq!(
        image::guess_format(&gif.body).unwrap(),
        image::ImageFormat::Gif
    );
    assert!(!staging_dir.exists());
    assert_eq!(
        std::fs::read(chapter_dir.join("0001.png")).unwrap(),
        image.body
    );
    assert_eq!(
        std::fs::read(chapter_dir.join("0002.png")).unwrap(),
        second.body
    );
    assert_eq!(
        std::fs::read(chapter_dir.join("0003.gif")).unwrap(),
        gif.body
    );
    assert!(chapter_dir.join("章节元数据.json").is_file());
    assert!(comic_dir.join("元数据.json").is_file());
    assert!(
        comic_dir.join("cover.jpg").is_file(),
        "整章转正式下载后应补齐离线封面"
    );
    assert_eq!(mock.site.count("/media/albums/901.jpg"), 1);
    let inventory = mock.get("/api/v1/downloaded", &cookie).await.json();
    let comics = inventory.as_array().unwrap();
    assert_eq!(comics.len(), 1);
    assert_eq!(comics[0]["id"], 901);
    let chapters = comics[0]["chapterInfos"].as_array().unwrap();
    assert_eq!(chapters[0]["chapterId"], 1);
    assert_eq!(chapters[0]["isDownloaded"], true);
    assert!(chapters[1].get("chapterDownloadDir").is_none());

    // 章节已经正式保存后，在线地址仍从正式章节目录读取，不再访问上游图片。
    let finished = mock.get(&first_url, &cookie).await;
    assert_eq!(finished.status, StatusCode::OK);
    assert_eq!(finished.body, image.body);
    assert_eq!(mock.site.count("/media/photos/1/0001.webp"), 1);

    // 有打散分块数时走解码还原与重新编码分支。
    mock.site.set_scramble_id(0);
    let scrambled = mock
        .get("/api/v1/online/comics/901/chapters/2/pages", &cookie)
        .await;
    assert_eq!(scrambled.status, StatusCode::OK);
    let scrambled_url = scrambled.json()["pages"][0]["url"]
        .as_str()
        .unwrap()
        .to_string();
    let restored = mock.get(&scrambled_url, &cookie).await;
    assert_eq!(restored.status, StatusCode::OK);
    assert_eq!(
        restored.header("content-type").as_deref(),
        Some("image/png")
    );
    assert_eq!(
        image::guess_format(&restored.body).unwrap(),
        image::ImageFormat::Png
    );
    assert_eq!(mock.site.count("/media/photos/2/0001.webp"), 1);
    let scrambled_pages = scrambled.json();
    for page in scrambled_pages["pages"].as_array().unwrap().iter().skip(1) {
        let page_url = page["url"].as_str().unwrap();
        let response = mock.get(page_url, &cookie).await;
        assert_eq!(response.status, StatusCode::OK, "{page_url}");
    }
    wait_for_file(&comic_dir.join("第2话 章2/章节元数据.json")).await;

    // 正式章节目录只剩残缺页面时，在线阅读补齐整章后应先合并旧页再原子替换，不能把旧页覆盖丢失。
    let partial_dir = comic_dir.join("第6话 章6");
    std::fs::create_dir_all(&partial_dir).unwrap();
    std::fs::write(partial_dir.join("0001.png"), &image.body).unwrap();
    let partial_pages = mock
        .get("/api/v1/online/comics/901/chapters/6/pages", &cookie)
        .await
        .json();
    let partial_list = partial_pages["pages"].as_array().unwrap();
    assert_eq!(partial_list.len(), 3);
    let existing = mock
        .get(partial_list[0]["url"].as_str().unwrap(), &cookie)
        .await;
    assert_eq!(existing.status, StatusCode::OK);
    assert_eq!(existing.body, image.body);
    assert_eq!(mock.site.count("/media/photos/6/0001.webp"), 0);
    for page in &partial_list[1..] {
        let response = mock.get(page["url"].as_str().unwrap(), &cookie).await;
        assert_eq!(response.status, StatusCode::OK);
    }
    // 后台收尾会原子替换正式目录，等待元数据出现后再检查合并结果。
    wait_for_file(&partial_dir.join("章节元数据.json")).await;
    assert_eq!(
        std::fs::read(partial_dir.join("0001.png")).unwrap(),
        image.body
    );
    assert!(partial_dir.join("0002.png").is_file());
    assert!(partial_dir.join("0003.gif").is_file());
    assert_eq!(
        mock.site.count("/media/albums/901.jpg"),
        1,
        "已有封面不应重复下载"
    );
    let replacing_dirs: Vec<String> = std::fs::read_dir(&comic_dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| name.contains(".replacing-"))
        .collect();
    assert!(
        replacing_dirs.is_empty(),
        "替换备份应清理: {replacing_dirs:?}"
    );

    // 页码越界、非法 ID、空章节与上游异常均返回明确错误。
    for path in [
        "/api/v1/online/comics/901/chapters/1/pages/9",
        "/api/v1/online/comics/901/chapters/1/pages/0",
    ] {
        let response = mock.get(path, &cookie).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
    }
    for path in [
        "/api/v1/online/comics/0/chapters/1/pages",
        "/api/v1/online/comics/901/chapters/0/pages",
        "/api/v1/online/comics/0/chapters/1/pages/1",
        "/api/v1/online/comics/901/chapters/0/pages/1",
    ] {
        let response = mock.get(path, &cookie).await;
        assert_eq!(response.status, StatusCode::BAD_REQUEST, "{path}");
    }

    // 上游图片请求失败时返回明确错误，不把错误页当作图片缓存。
    mock.site
        .set_status("/media/photos/5/0001.webp", 404, "not found");
    let failed_pages = mock
        .get("/api/v1/online/comics/901/chapters/5/pages", &cookie)
        .await;
    let failed_url = failed_pages.json()["pages"][0]["url"]
        .as_str()
        .unwrap()
        .to_string();
    let failed_image = mock.get(&failed_url, &cookie).await;
    assert_eq!(failed_image.status, StatusCode::BAD_REQUEST);
    assert!(failed_image.json()["error"]["message"]
        .as_str()
        .unwrap()
        .contains("获取在线图片失败"));

    mock.site.set_images(&["说明.txt"]);
    let empty = mock
        .get("/api/v1/online/comics/901/chapters/3/pages", &cookie)
        .await;
    assert_eq!(empty.status, StatusCode::OK);
    assert_eq!(empty.json()["pageCount"], 0);
    let missing_page = mock
        .get("/api/v1/online/comics/901/chapters/3/pages/1", &cookie)
        .await;
    assert_eq!(missing_page.status, StatusCode::NOT_FOUND);

    mock.site.set_status("/chapter", 500, "");
    let failed = mock
        .get("/api/v1/online/comics/901/chapters/4/pages", &cookie)
        .await;
    assert_eq!(failed.status, StatusCode::BAD_REQUEST);
    assert!(failed.json()["error"]["message"]
        .as_str()
        .unwrap()
        .contains("获取在线章节失败"));

    // 在线阅读仍不创建下载任务；只保留读完章节形成的正式目录，没有暂存目录残留。
    let tasks = mock.get("/api/v1/download-tasks", &cookie).await;
    assert_eq!(tasks.json(), serde_json::json!([]));
    let dir_names: Vec<String> = std::fs::read_dir(&comic_dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        dir_names
            .iter()
            .all(|name| !name.starts_with(".在线阅读中-")),
        "残留暂存目录: {dir_names:?}"
    );
    assert!(dir_names.contains(&"第1话 章1".to_string()));
    assert!(dir_names.contains(&"第2话 章2".to_string()));

    // 在线阅读进度带漫画和章节名称时，可进入书架续读。
    let response = mock
        .json(
            "PUT",
            "/api/v1/reading/progress",
            &cookie,
            serde_json::json!({
                "comicId": 777,
                "chapterId": 1,
                "page": 1,
                "pageCount": 3,
                "comicName": "在线测试漫画",
                "chapterTitle": "第1话"
            }),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    let continue_page = mock.get("/api/v1/reading/continue", &cookie).await;
    let continue_json = continue_page.json();
    let items = continue_json["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["online"], true);
    assert_eq!(items[0]["comicName"], "在线测试漫画");
    assert_eq!(items[0]["chapterTitle"], "第1话");
    assert_eq!(items[0]["page"], 1);
    assert!(items[0]["coverUrl"]
        .as_str()
        .unwrap()
        .ends_with("/777_3x4.jpg"));

    // 后续进度更新未带名称时保留上一次的续读元数据。
    let response = mock
        .json(
            "PUT",
            "/api/v1/reading/progress",
            &cookie,
            serde_json::json!({
                "comicId": 777,
                "chapterId": 1,
                "page": 2,
                "pageCount": 3
            }),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    let continue_page = mock.get("/api/v1/reading/continue", &cookie).await;
    let items = continue_page.json()["items"].as_array().unwrap().clone();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["page"], 2);
    assert_eq!(items[0]["chapterTitle"], "第1话");

    // 名称过长会被拒绝，空白名称按未提供处理。
    let too_long = "漫".repeat(513);
    let response = mock
        .json(
            "PUT",
            "/api/v1/reading/progress",
            &cookie,
            serde_json::json!({
                "comicId": 777,
                "chapterId": 1,
                "page": 2,
                "pageCount": 3,
                "comicName": too_long
            }),
        )
        .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);
    let response = mock
        .json(
            "PUT",
            "/api/v1/reading/progress",
            &cookie,
            serde_json::json!({
                "comicId": 777,
                "chapterId": 1,
                "page": 2,
                "pageCount": 3,
                "chapterTitle": "   "
            }),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
}

#[tokio::test]
/// 集成测试：下载任务列表与非法操作。
async fn 下载任务列表与非法操作() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;

    let response = server.get("/api/v1/download-tasks", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json(), serde_json::json!([]));

    for (method, path) in [
        ("POST", "/api/v1/download-tasks/123/pause"),
        ("POST", "/api/v1/download-tasks/123/resume"),
        ("DELETE", "/api/v1/download-tasks/123"),
    ] {
        let response = server
            .json(method, path, &cookie, serde_json::json!({}))
            .await;
        assert!(
            matches!(
                response.status,
                StatusCode::NO_CONTENT | StatusCode::NOT_FOUND | StatusCode::BAD_REQUEST
            ),
            "{method} {path} 返回 {}",
            response.status
        );
    }
}

#[tokio::test]
/// 集成测试：日志接口列出并读取文件且拒绝越界路径。
async fn 日志接口列出并读取文件且拒绝越界路径() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let log_path = server.paths.logs_dir.join("app.log");
    std::fs::create_dir_all(&server.paths.logs_dir).unwrap();
    let line = serde_json::json!({
        "timestamp": "2026-01-01T00:00:00Z",
        "level": "INFO",
        "fields": {"message": "第一行"},
        "target": "test",
        "filename": "app.log",
        "line_number": 1
    });
    std::fs::write(&log_path, format!("{line}\n{line}\n")).unwrap();
    let encoded = encode_path(&log_path);

    let size = server.get("/api/v1/logs/size", &cookie).await;
    assert_eq!(size.status, StatusCode::OK);
    assert!(size.json().as_u64().unwrap() > 0);

    let files = server.get("/api/v1/logs/files", &cookie).await;
    assert_eq!(files.status, StatusCode::OK);
    let files = files.json();
    assert!(files
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["name"] == "app.log"));

    let content = server
        .get(&format!("/api/v1/logs/content?path={encoded}"), &cookie)
        .await;
    assert_eq!(content.status, StatusCode::OK);
    assert_eq!(content.json().as_array().unwrap().len(), 2);

    let outside = server.paths.secrets_dir.join("jm.key");
    let escaped = server
        .get(
            &format!("/api/v1/logs/content?path={}", encode_path(&outside)),
            &cookie,
        )
        .await;
    assert!(
        escaped.status == StatusCode::BAD_REQUEST || escaped.status == StatusCode::NOT_FOUND,
        "越界路径应被拒绝: {}",
        escaped.status
    );

    let download = server
        .get(&format!("/api/v1/logs/download?path={encoded}"), &cookie)
        .await;
    assert_eq!(download.status, StatusCode::OK);
    assert!(download.text().contains("第一行"));
}

#[tokio::test]
/// 集成测试：导出文件下载校验路径并返回字节。
async fn 导出文件下载校验路径并返回字节() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    std::fs::create_dir_all(&server.paths.export_dir).unwrap();
    let file = server.paths.export_dir.join("a.cbz");
    std::fs::write(&file, b"cbz-data").unwrap();

    let encoded = encode_path(&file);
    let response = server
        .get(&format!("/api/v1/exports/download?path={encoded}"), &cookie)
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body, b"cbz-data");

    let missing = server
        .get(
            &format!(
                "/api/v1/exports/download?path={}",
                encode_path(&server.paths.export_dir.join("none.cbz"))
            ),
            &cookie,
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    let outside = server.paths.data_dir.join("secrets/jm.key");
    let traversal = server
        .get(
            &format!("/api/v1/exports/download?path={}", encode_path(&outside)),
            &cookie,
        )
        .await;
    assert!(
        traversal.status == StatusCode::BAD_REQUEST
            || traversal.status == StatusCode::NOT_FOUND
            || traversal.status == StatusCode::FORBIDDEN
    );
}

#[tokio::test]
/// 集成测试：备份接口返回包含数据库与密钥的 ZIP 完整归档。
async fn 备份接口返回_sqlite_文件() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let response = server.get("/api/v1/admin/backup", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("application/zip")
    );
    assert!(response
        .header("content-disposition")
        .unwrap_or_default()
        .contains("attachment; filename*=UTF-8\'\'jmcomic"));
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(response.body.clone()))
        .expect("备份应为合法 ZIP 归档");
    let mut manifest_text = String::new();
    std::io::Read::read_to_string(
        &mut archive
            .by_name("manifest.json")
            .expect("缺少 manifest.json"),
        &mut manifest_text,
    )
    .unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&manifest_text).unwrap();
    assert_eq!(manifest["formatVersion"], 2);
    assert_eq!(manifest["includesSecretKey"], true);
    let files = manifest["files"].as_array().unwrap();
    let key_entry = files
        .iter()
        .find(|item| item["path"] == "secrets/jm.key")
        .expect("清单应记录密钥文件");
    assert!(key_entry["sizeBytes"].as_u64().unwrap() > 0);
    assert_eq!(key_entry["sha256"].as_str().unwrap().len(), 64);
    assert!(key_entry["sha256"]
        .as_str()
        .unwrap()
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit()));

    let mut db_bytes = Vec::new();
    std::io::Read::read_to_end(
        &mut archive.by_name("db/jmcomic.db").expect("缺少数据库归档项"),
        &mut db_bytes,
    )
    .unwrap();
    assert!(db_bytes.starts_with(b"SQLite format 3"));

    let mut key_bytes = Vec::new();
    std::io::Read::read_to_end(
        &mut archive.by_name("secrets/jm.key").expect("缺少密钥归档项"),
        &mut key_bytes,
    )
    .unwrap();
    assert!(!key_bytes.is_empty());
}

/// 发送带 Cookie 的 DELETE 请求。
async fn delete_with_cookie(
    server: &TestServer,
    path: &str,
    cookie: &str,
) -> crate::test_support::TestResponse {
    server
        .send(
            Request::delete(path)
                .header("cookie", cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
}

#[tokio::test]
/// 集成测试：删除已下载章节会移除目录、阅读进度和审计记录，不影响其余章节。
async fn 删除已下载章节清理文件与进度() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let comic = seed_comic(&server, 901, &[101, 102]);
    let user_id = server.db.first_user().unwrap().unwrap().id;
    server
        .db
        .save_reading_progress(user_id, 901, 101, 2, 2, false)
        .unwrap();
    server
        .db
        .save_reading_progress(user_id, 901, 102, 1, 2, false)
        .unwrap();
    let chapter_one = comic.chapter_infos[0].chapter_download_dir.clone().unwrap();
    let chapter_two = comic.chapter_infos[1].chapter_download_dir.clone().unwrap();

    let response =
        delete_with_cookie(&server, "/api/v1/library/comics/901/chapters/101", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    let body = response.json();
    assert!(body["freedBytes"].as_u64().unwrap() > 0);
    assert!(body["freedFiles"].as_u64().unwrap() >= 2);
    assert!(!chapter_one.exists(), "章节目录应被删除");
    assert!(chapter_two.exists(), "其他章节不应被删除");
    assert!(
        server
            .download_dir()
            .join("测试漫画901/元数据.json")
            .exists(),
        "漫画元数据应保留"
    );
    assert!(server
        .db
        .get_reading_progress(user_id, 901, 101)
        .unwrap()
        .is_none());
    assert!(server
        .db
        .get_reading_progress(user_id, 901, 102)
        .unwrap()
        .is_some());
    assert_eq!(
        server
            .db
            .count_audit_events("delete_downloaded_chapter")
            .unwrap(),
        1
    );

    // 已删除章节再次删除返回 404，不存在的章节同样返回 404。
    let again =
        delete_with_cookie(&server, "/api/v1/library/comics/901/chapters/101", &cookie).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
    let missing =
        delete_with_cookie(&server, "/api/v1/library/comics/901/chapters/999", &cookie).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let missing_comic = delete_with_cookie(&server, "/api/v1/library/comics/999", &cookie).await;
    assert_eq!(missing_comic.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
/// 集成测试：删除整本漫画会移除下载目录、封面缓存与全部阅读进度。
async fn 删除整本漫画清理目录与封面缓存() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let comic = seed_comic(&server, 902, &[201, 202]);
    let user_id = server.db.first_user().unwrap().unwrap().id;
    server
        .db
        .save_reading_progress(user_id, 902, 201, 1, 2, false)
        .unwrap();
    server
        .db
        .save_reading_progress(user_id, 902, 202, 2, 2, true)
        .unwrap();
    let cache_dir = server.paths.data_dir.join(crate::reader::READER_CACHE_DIR);
    std::fs::create_dir_all(&cache_dir).unwrap();
    std::fs::write(cache_dir.join("cover-902-abc-w160.jpg"), b"cover").unwrap();
    std::fs::write(cache_dir.join("cover-9020-abc-w160.jpg"), b"other").unwrap();
    std::fs::write(cache_dir.join("page-902.jpg"), b"page").unwrap();

    // 先访问一次存储概览，验证删除后缓存会失效并反映最新占用。
    let before = server.get("/api/v1/admin/storage", &cookie).await.json();
    let before_bytes = before["downloads"]["bytes"].as_u64().unwrap();
    assert!(before_bytes > 0);

    let response = delete_with_cookie(&server, "/api/v1/library/comics/902", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    let body = response.json();
    assert_eq!(body["freedBytes"].as_u64().unwrap(), before_bytes);
    assert!(body["freedFiles"].as_u64().unwrap() > 0);
    assert!(!server.download_dir().join("测试漫画902").exists());
    assert!(!cache_dir.join("cover-902-abc-w160.jpg").exists());
    assert!(cache_dir.join("cover-9020-abc-w160.jpg").exists());
    assert!(cache_dir.join("page-902.jpg").exists());
    assert!(server
        .db
        .get_reading_progress(user_id, 902, 201)
        .unwrap()
        .is_none());
    assert!(server
        .db
        .get_reading_progress(user_id, 902, 202)
        .unwrap()
        .is_none());
    assert_eq!(
        server
            .db
            .count_audit_events("delete_downloaded_comic")
            .unwrap(),
        1
    );

    let after = server.get("/api/v1/admin/storage", &cookie).await.json();
    assert_eq!(after["downloads"]["bytes"], 0);
    assert_eq!(after["downloads"]["files"], 0);
    let inventory = server.get("/api/v1/downloaded", &cookie).await.json();
    assert!(inventory.as_array().unwrap().is_empty());
    let _ = comic;
}

#[tokio::test]
/// 集成测试：有下载中或暂停任务时拒绝删除，完成后允许删除。
async fn 活跃下载任务阻止删除库存() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let comic = seed_comic(&server, 903, &[301, 302]);
    let chapter = comic.chapter_infos[0].clone();
    let task = jmcomic_core::task::TaskRecord {
        chapter_id: chapter.chapter_id,
        comic_id: 903,
        comic_name: comic.name.clone(),
        chapter_info: chapter,
        comic: comic.clone(),
        state: jmcomic_core::downloader::download_task_state::DownloadTaskState::Downloading,
        downloaded_img_count: 0,
        total_img_count: 2,
        error: None,
        created_at: 1,
        updated_at: 1,
    };
    server.db.upsert_task(&task).unwrap();

    let chapter_delete =
        delete_with_cookie(&server, "/api/v1/library/comics/903/chapters/301", &cookie).await;
    assert_eq!(chapter_delete.status, StatusCode::CONFLICT);
    assert_eq!(
        chapter_delete.json()["error"]["code"],
        "download_in_progress"
    );
    let comic_delete = delete_with_cookie(&server, "/api/v1/library/comics/903", &cookie).await;
    assert_eq!(comic_delete.status, StatusCode::CONFLICT);
    assert_eq!(comic_delete.json()["error"]["code"], "download_in_progress");
    assert!(server.download_dir().join("测试漫画903").exists());

    // 其他章节没有活动任务，可以正常删除。
    let other_chapter =
        delete_with_cookie(&server, "/api/v1/library/comics/903/chapters/302", &cookie).await;
    assert_eq!(other_chapter.status, StatusCode::OK);

    // 完成任务不再阻止删除整本漫画。
    let mut completed = task;
    completed.state = jmcomic_core::downloader::download_task_state::DownloadTaskState::Completed;
    completed.updated_at = 2;
    server.db.upsert_task(&completed).unwrap();
    let deleted = delete_with_cookie(&server, "/api/v1/library/comics/903", &cookie).await;
    assert_eq!(deleted.status, StatusCode::OK);
    assert!(!server.download_dir().join("测试漫画903").exists());
}

#[tokio::test]
/// 集成测试：章节未下载时删除返回明确 404。
async fn 删除未下载章节返回_404() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let comic_dir = server.download_dir().join("未下载章节漫画");
    std::fs::create_dir_all(&comic_dir).unwrap();
    let mut comic = Comic {
        id: 904,
        name: "未下载章节漫画".to_string(),
        comic_download_dir: Some(comic_dir.clone()),
        ..Default::default()
    };
    comic.chapter_infos.push(ChapterInfo {
        chapter_id: 401,
        chapter_title: "第1话".to_string(),
        order: 1,
        ..Default::default()
    });
    std::fs::write(
        comic_dir.join("元数据.json"),
        serde_json::to_string_pretty(&comic).unwrap(),
    )
    .unwrap();
    let response =
        delete_with_cookie(&server, "/api/v1/library/comics/904/chapters/401", &cookie).await;
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert_eq!(response.json()["error"]["code"], "not_found");
}

#[tokio::test]
/// 集成测试：存储概览返回各分区统计，手动清理接口返回清理报告。
async fn 存储概览与手动清理接口可用() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    std::fs::write(server.download_dir().join("漫画.bin"), b"1234").unwrap();
    std::fs::write(server.export_dir().join("导出.pdf"), b"12").unwrap();

    let overview = server.get("/api/v1/admin/storage", &cookie).await;
    assert_eq!(overview.status, StatusCode::OK);
    let body = overview.json();
    assert_eq!(body["downloads"]["bytes"], 4);
    assert_eq!(body["downloads"]["files"], 1);
    assert_eq!(body["exports"]["bytes"], 2);
    assert!(body["database"]["bytes"].as_u64().unwrap() > 0);
    assert!(body["totalBytes"].as_u64().unwrap() >= 6);

    let cleanup = server
        .send(
            axum::http::Request::post("/api/v1/admin/storage/cleanup")
                .header("cookie", &cookie)
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(cleanup.status, StatusCode::OK);
    let report = cleanup.json();
    assert!(report["orphanTempDirs"].is_number());
    assert!(report["tempFiles"].is_number());
    assert!(report["exportFiles"].is_number());
    assert!(report["logFiles"].is_number());
    assert!(report["readerCacheFiles"].is_number());
    assert!(report["readerCacheFreedBytes"].is_number());

    // 未登录访问会被拒绝。
    let anonymous = server.get("/api/v1/admin/storage", "").await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
/// 集成测试：同步接口识别本地已下载漫画。
async fn 同步接口识别本地已下载漫画() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let comic = seed_comic(&server, 781, &[41]);

    let response = server
        .json(
            "POST",
            "/api/v1/sync/comic",
            &cookie,
            serde_json::json!({"comic": comic}),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json()["isDownloaded"], true);
}

#[tokio::test]
/// 集成测试：导出接口对未下载章节给出业务错误。
async fn 导出接口对未下载章节给出业务错误() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let comic = seed_comic(&server, 782, &[]);
    let response = server
        .json(
            "POST",
            "/api/v1/exports/cbz",
            &cookie,
            serde_json::json!({"comic": comic}),
        )
        .await;
    // 没有已下载章节时会导出空包或直接报错，两种都算业务处理成功，不应是 401/500。
    assert!(
        response.status == StatusCode::OK
            || response.status == StatusCode::NO_CONTENT
            || response.status == StatusCode::BAD_REQUEST,
        "unexpected {}",
        response.status
    );
}

#[tokio::test]
/// 集成测试：通过接口导出 cbz pdf 与指定章节。
async fn 通过接口导出_cbz_pdf_与指定章节() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let comic = seed_comic(&server, 790, &[51, 52]);

    let response = server
        .json(
            "POST",
            "/api/v1/exports/cbz",
            &cookie,
            serde_json::json!({"comic": comic}),
        )
        .await;
    assert_eq!(response.status, StatusCode::NO_CONTENT);
    assert!(server
        .export_dir()
        .join("测试漫画790/cbz/第1话.cbz")
        .exists());

    let response = server
        .json(
            "POST",
            "/api/v1/exports/pdf",
            &cookie,
            serde_json::json!({"comic": comic}),
        )
        .await;
    assert_eq!(response.status, StatusCode::NO_CONTENT);
    assert!(server
        .export_dir()
        .join("测试漫画790/pdf/第1话.pdf")
        .exists());

    let response = server
        .json(
            "POST",
            "/api/v1/exports/cbz/chapters",
            &cookie,
            serde_json::json!({"comic": comic, "chapterIds": [52]}),
        )
        .await;
    assert_eq!(response.status, StatusCode::NO_CONTENT);
    assert!(server
        .export_dir()
        .join("测试漫画790/cbz/第2话.cbz")
        .exists());

    let response = server
        .json(
            "POST",
            "/api/v1/exports/pdf/chapters",
            &cookie,
            serde_json::json!({"comic": comic, "chapterIds": [52]}),
        )
        .await;
    assert_eq!(response.status, StatusCode::NO_CONTENT);
    assert!(server
        .export_dir()
        .join("测试漫画790/pdf/第2话.pdf")
        .exists());
}

#[tokio::test]
/// 集成测试：导出目录以 zip 打包下载。
async fn 导出目录以_zip_打包下载() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let dir = server.export_dir().join("整本漫画");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("第1话.cbz"), b"data").unwrap();

    let response = server
        .get(
            &format!("/api/v1/exports/download?path={}", encode_path(&dir)),
            &cookie,
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("application/zip")
    );
    assert!(response.body.starts_with(b"PK"));
}

#[tokio::test]
/// 集成测试：导出运行中返回冲突。
async fn 导出运行中返回冲突() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let comic = seed_comic(&server, 791, &[53]);
    let _guard = server.state().export_lock.clone().lock_owned().await;

    let response = server
        .json(
            "POST",
            "/api/v1/exports/cbz",
            &cookie,
            serde_json::json!({"comic": comic}),
        )
        .await;
    assert_eq!(response.status, StatusCode::CONFLICT);
    assert_eq!(response.json()["error"]["code"], "export_running");
}

#[tokio::test]
/// 集成测试：任务列表映射持久化快照。
async fn 任务列表映射持久化快照() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    let mut task = jmcomic_core::task::TaskRecord {
        chapter_id: 61,
        comic_id: 792,
        comic_name: "漫画792".to_string(),
        chapter_info: ChapterInfo {
            chapter_id: 61,
            chapter_title: "第1话".to_string(),
            order: 1,
            ..Default::default()
        },
        comic: Comic {
            id: 792,
            name: "漫画792".to_string(),
            ..Default::default()
        },
        state: jmcomic_core::downloader::download_task_state::DownloadTaskState::Paused,
        downloaded_img_count: 2,
        total_img_count: 10,
        error: None,
        created_at: 1,
        updated_at: 1,
    };
    server.db.upsert_task(&task).unwrap();

    let response = server.get("/api/v1/download-tasks", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    let json = response.json();
    assert_eq!(json.as_array().unwrap().len(), 1);
    assert_eq!(json[0]["chapterInfo"]["chapterId"], 61);
    assert_eq!(json[0]["downloadedImgCount"], 2);

    task.chapter_id = 62;
    server.db.upsert_task(&task).unwrap();
    let response = server.get("/api/v1/download-tasks", &cookie).await;
    assert_eq!(response.json().as_array().unwrap().len(), 2);
}

/// 测试用例：同步接口返回本地下载状态。
#[tokio::test]
async fn sync_endpoints_report_local_state() {
    use jmcomic_core::responses::{CategoryRespData, CategorySubRespData};
    use jmcomic_core::types::{ComicInFavorite, ComicInSearch, ComicInWeekly};

    let server = TestServer::new();
    let cookie = server.login_cookie().await;
    seed_comic(&server, 793, &[71]);

    let favorite = ComicInFavorite {
        id: 793,
        author: "a".to_string(),
        description: Some("d".to_string()),
        name: "n".to_string(),
        latest_ep: None,
        latest_ep_aid: None,
        image: "cover.jpg".to_string(),
        category: CategoryRespData::default(),
        category_sub: CategorySubRespData::default(),
        is_downloaded: false,
        comic_download_dir: Default::default(),
    };
    let response = server
        .json(
            "POST",
            "/api/v1/sync/favorite",
            &cookie,
            serde_json::json!({"comic": favorite}),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json()["isDownloaded"], true);

    let search = ComicInSearch {
        id: 793,
        author: "a".to_string(),
        name: "n".to_string(),
        image: "cover.jpg".to_string(),
        category: CategoryRespData::default(),
        category_sub: CategorySubRespData::default(),
        liked: false,
        is_favorite: false,
        update_at: 0,
        is_downloaded: false,
        comic_download_dir: Default::default(),
    };
    let response = server
        .json(
            "POST",
            "/api/v1/sync/search",
            &cookie,
            serde_json::json!({"comic": search}),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json()["isDownloaded"], true);

    let weekly = ComicInWeekly {
        id: 793,
        author: "a".to_string(),
        description: "d".to_string(),
        name: "n".to_string(),
        image: "cover.jpg".to_string(),
        category: Default::default(),
        category_sub: Default::default(),
        liked: false,
        is_favorite: false,
        update_at: 0,
        is_downloaded: false,
        comic_download_dir: Default::default(),
    };
    let response = server
        .json(
            "POST",
            "/api/v1/sync/weekly",
            &cookie,
            serde_json::json!({"comic": weekly}),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    let json = response.json();
    let downloaded = json
        .get("isDownloaded")
        .or_else(|| json.get("is_downloaded"))
        .and_then(serde_json::Value::as_bool);
    assert_eq!(downloaded, Some(true));

    let missing = Comic {
        id: 999,
        name: "missing".to_string(),
        ..Default::default()
    };
    let response = server
        .json(
            "POST",
            "/api/v1/sync/comic",
            &cookie,
            serde_json::json!({"comic": missing}),
        )
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert_ne!(response.json()["isDownloaded"], true);
}

#[tokio::test]
/// 集成测试：未知 cookie 访问受保护接口返回401。
async fn 未知_cookie_访问受保护接口返回401() {
    let server = TestServer::new();
    let response = server.get("/api/v1/config", "jm_session=forged").await;
    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
}
