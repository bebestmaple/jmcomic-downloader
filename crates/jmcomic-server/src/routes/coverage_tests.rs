use super::*;
use crate::test_support::TestServer;
use axum::{body::Body, http::Request};
use jmcomic_core::{config::ApiDomainMode, types::Comic};

/// 创建一个上游地址不可达的服务端，确保所有 JM 请求快速失败。
fn offline_server() -> TestServer {
    TestServer::with_config(|config| {
        config.api_domain_mode = ApiDomainMode::Custom;
        config.custom_api_domain = "127.0.0.1:1".to_string();
    })
}

/// 发送带登录 Cookie 的 JSON 请求。
async fn json_request(
    server: &TestServer,
    method: &str,
    path: &str,
    cookie: &str,
    body: serde_json::Value,
) -> crate::test_support::TestResponse {
    server
        .send(
            Request::builder()
                .method(method)
                .uri(path)
                .header("cookie", cookie)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
}

/// 测试用例：JM 代理接口在离线时返回统一错误。
#[tokio::test]
async fn jm_代理接口在离线时返回统一错误() {
    let server = offline_server();
    let cookie = server.login_cookie().await;

    for path in [
        "/api/v1/search?keyword=test",
        "/api/v1/recommend",
        "/api/v1/ranking?period=Day",
        "/api/v1/comics/1",
        "/api/v1/favorites/0",
        "/api/v1/weekly/info",
        "/api/v1/weekly?categoryId=0&typeId=0",
        "/api/v1/user/profile",
        "/api/v1/comics/1/download",
        "/api/v1/download/all-favorites",
        "/api/v1/sync/favorite-folder",
    ] {
        let response = server.get(path, &cookie).await;
        assert!(
            response.status.is_client_error() || response.status.is_server_error(),
            "{path} 应失败，实际 {}",
            response.status
        );
    }

    let response = json_request(
        &server,
        "POST",
        "/api/v1/jm/login",
        &cookie,
        serde_json::json!({"username": "u", "password": "p", "rememberCredentials": false}),
    )
    .await;
    assert!(response.status.is_client_error());

    let response = json_request(
        &server,
        "POST",
        "/api/v1/jm/login",
        &cookie,
        serde_json::json!({"username": "u".repeat(129), "password": "p"}),
    )
    .await;
    assert_eq!(response.status, StatusCode::BAD_REQUEST);
}

/// 测试用例：下载任务接口对空任务与离线请求保持幂等。
#[tokio::test]
async fn 下载任务接口对空任务与离线请求保持幂等() {
    let server = offline_server();
    let cookie = server.login_cookie().await;

    let response = server.get("/api/v1/download-tasks", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    assert!(response.json().as_array().unwrap().is_empty());

    for (method, path) in [
        ("POST", "/api/v1/download-tasks/999/pause"),
        ("POST", "/api/v1/download-tasks/999/resume"),
        ("DELETE", "/api/v1/download-tasks/999"),
    ] {
        let response = server
            .send(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("cookie", &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert!(
            response.status == StatusCode::NO_CONTENT || response.status == StatusCode::BAD_REQUEST,
            "{method} {path} 返回 {}",
            response.status
        );
    }

    let comic = Comic {
        id: 1,
        name: "离线漫画".to_string(),
        ..Default::default()
    };
    let response = json_request(
        &server,
        "POST",
        "/api/v1/download-tasks",
        &cookie,
        serde_json::json!({"comic": comic, "chapterId": 1}),
    )
    .await;
    assert!(response.status.is_client_error() || response.status.is_server_error());
}

/// 测试用例：库存扫描与导出辅助函数覆盖异常文件。
#[tokio::test]
async fn 库存扫描与导出辅助函数覆盖异常文件() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;

    let response = server.get("/api/v1/downloaded", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);

    // 写一份损坏的元数据，扫描时应跳过而不是整体失败。
    let broken = server.download_dir().join("损坏漫画");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("元数据.json"), "{not json").unwrap();
    let response = server.get("/api/v1/downloaded", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json().as_array().unwrap().len(), 0);

    // 同一漫画两个版本时只保留最近修改的一份。
    let comic = crate::test_support::seed_comic_for_routes(&server, 901);
    let duplicate = server.download_dir().join("重复漫画");
    std::fs::create_dir_all(&duplicate).unwrap();
    std::fs::write(
        duplicate.join("元数据.json"),
        serde_json::to_string(&comic).unwrap(),
    )
    .unwrap();
    let response = server.get("/api/v1/downloaded", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.json().as_array().unwrap().len(), 1);
}

/// 测试用例：日志与导出下载接口校验路径。
#[tokio::test]
async fn 日志与导出下载接口校验路径() {
    let server = TestServer::new();
    let cookie = server.login_cookie().await;

    let response = server.get("/api/v1/logs/size", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);
    let response = server.get("/api/v1/logs/files", &cookie).await;
    assert_eq!(response.status, StatusCode::OK);

    for path in [
        "/api/v1/logs/content?path=relative.log",
        "/api/v1/logs/download?path=relative.log",
        "/api/v1/exports/download?path=relative.zip",
    ] {
        let response = server.get(path, &cookie).await;
        assert_eq!(response.status, StatusCode::NOT_FOUND, "{path}");
    }
}

/// 测试用例：目录打包与已下载扫描可直接调用。
#[test]
fn 目录打包与已下载扫描可直接调用() {
    let server = TestServer::new();
    let source = server.download_dir().join("待打包");
    std::fs::create_dir_all(source.join("子目录")).unwrap();
    std::fs::write(source.join("a.txt"), b"a").unwrap();
    std::fs::write(source.join("子目录/b.txt"), b"b").unwrap();
    let output = server.download_dir().join("打包结果.zip");
    zip_directory(&source, &output).unwrap();
    assert!(output.is_file());
    assert!(std::fs::metadata(&output).unwrap().len() > 0);

    assert!(get_downloaded_comics_inner(&server.app).is_empty());
    crate::test_support::seed_comic_for_routes(&server, 902);
    let comics = get_downloaded_comics_inner(&server.app);
    assert_eq!(comics.len(), 1);
    assert_eq!(comics[0].id, 902);
}

/// 上游缓存禁用时每次请求都重新构造响应，不读写缓存。
#[tokio::test]
async fn 缓存禁用时只读接口直接构造新响应() {
    use std::{
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        },
        time::Duration,
    };

    let server = TestServer::new();
    let mut state = server.state.clone();
    state.upstream_cache = Arc::new(crate::cache::ResponseCache::new(Duration::ZERO));
    let calls = Arc::new(AtomicUsize::new(0));
    for expected in 1..=2 {
        let build_calls = Arc::clone(&calls);
        let response = cached_json(&state, "disabled".to_string(), async move {
            build_calls.fetch_add(1, Ordering::SeqCst);
            Ok(serde_json::json!({"ok": true}))
        })
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(calls.load(Ordering::SeqCst), expected);
    }
}
