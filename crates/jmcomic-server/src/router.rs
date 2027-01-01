//! HTTP 路由装配：公开路由、需鉴权路由、安全响应头与 SPA 回退。

use axum::{
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderName, HeaderValue},
    middleware,
    response::Response,
    routing::{delete, get, post},
    Router,
};
use eyre::{eyre, WrapErr};
use tower::ServiceBuilder;
use tower_http::{
    compression::CompressionLayer,
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
use tracing::warn;

use crate::{
    auth::{self, require_auth},
    library, online_reader, reader, routes,
    state::ServerState,
};

/// 构建完整路由：公开接口、鉴权接口、静态 SPA 和统一中间件。
pub fn build_router(state: ServerState) -> Router {
    let public = Router::new()
        .route("/api/v1/auth/login", post(auth::login_handler))
        .route("/api/v1/auth/me", get(auth::me_handler))
        .route("/health", get(health));

    let protected = Router::new()
        .route("/api/v1/auth/logout", post(auth::logout_handler))
        .route("/api/v1/auth/password", post(auth::change_password_handler))
        .route(
            "/api/v1/config",
            get(routes::get_config).put(routes::save_config),
        )
        .route("/api/v1/jm/login", post(routes::jm_login))
        .route(
            "/api/v1/jm/credentials/clear",
            post(routes::clear_jm_credentials),
        )
        .route("/api/v1/jm/search", get(routes::search))
        .route("/api/v1/jm/recommend", get(routes::get_recommend))
        .route("/api/v1/jm/rankings", get(routes::get_ranking))
        .route("/api/v1/jm/comics/:aid", get(routes::get_comic))
        .route(
            "/api/v1/jm/favorites/:folder_id",
            get(routes::get_favorite_folder),
        )
        .route("/api/v1/jm/weekly-info", get(routes::get_weekly_info))
        .route("/api/v1/jm/weekly", get(routes::get_weekly))
        .route("/api/v1/jm/profile", get(routes::get_user_profile))
        .route(
            "/api/v1/jm/favorites/sync",
            post(routes::sync_favorite_folder),
        )
        .route(
            "/api/v1/download-tasks",
            get(routes::list_download_tasks).post(routes::create_download_task),
        )
        .route(
            "/api/v1/download-tasks/batch",
            post(routes::create_download_tasks),
        )
        .route(
            "/api/v1/download-tasks/:chapter_id/pause",
            post(routes::pause_download_task),
        )
        .route(
            "/api/v1/download-tasks/:chapter_id/resume",
            post(routes::resume_download_task),
        )
        .route(
            "/api/v1/download-tasks/:chapter_id",
            delete(routes::delete_download_task),
        )
        .route(
            "/api/v1/jm/comics/:aid/download",
            post(routes::download_comic),
        )
        .route(
            "/api/v1/downloads/favorites",
            post(routes::download_all_favorites),
        )
        .route(
            "/api/v1/downloaded/update",
            post(routes::update_downloaded_comics),
        )
        .route(
            "/api/v1/downloaded/check-updates",
            post(routes::check_downloaded_updates),
        )
        .route(
            "/api/v1/downloaded/updates",
            get(routes::downloaded_update_status),
        )
        .route("/api/v1/downloaded", get(routes::downloaded_comics))
        .route(
            "/api/v1/library/comics/:comic_id",
            get(reader::comic).delete(library::delete_downloaded_comic),
        )
        .route(
            "/api/v1/library/comics/:comic_id/chapters/:chapter_id",
            delete(library::delete_downloaded_chapter),
        )
        .route(
            "/api/v1/library/comics/:comic_id/integrity",
            get(library::check_comic_integrity),
        )
        .route("/api/v1/library/comics/:comic_id/cover", get(reader::cover))
        .route(
            "/api/v1/library/comics/:comic_id/chapters/:chapter_id/pages",
            get(reader::pages),
        )
        .route(
            "/api/v1/library/comics/:comic_id/chapters/:chapter_id/pages/:page",
            get(reader::page_image),
        )
        .route(
            "/api/v1/online/comics/:comic_id/chapters/:chapter_id/pages",
            get(online_reader::pages),
        )
        .route(
            "/api/v1/online/comics/:comic_id/chapters/:chapter_id/pages/:page",
            get(online_reader::page_image),
        )
        .route(
            "/api/v1/reading/progress",
            get(reader::get_progress).put(reader::save_progress),
        )
        .route(
            "/api/v1/reading/progress/comic",
            get(reader::get_comic_progress),
        )
        .route("/api/v1/reading/continue", get(reader::continue_reading))
        .route("/api/v1/exports", get(routes::list_exports))
        .route("/api/v1/exports/:export_id", delete(routes::delete_export))
        .route("/api/v1/exports/cbz", post(routes::export_cbz))
        .route("/api/v1/exports/pdf", post(routes::export_pdf))
        .route(
            "/api/v1/exports/cbz/chapters",
            post(routes::export_cbz_chapters),
        )
        .route(
            "/api/v1/exports/pdf/chapters",
            post(routes::export_pdf_chapters),
        )
        .route("/api/v1/exports/download", get(routes::download_export))
        .route("/api/v1/logs/size", get(routes::get_logs_dir_size))
        .route("/api/v1/logs/files", get(routes::list_log_files))
        .route("/api/v1/logs/content", get(routes::read_log_file))
        .route("/api/v1/logs/download", get(routes::download_log_file))
        .route(
            "/api/v1/admin/backup",
            get(routes::download_database_backup),
        )
        .route("/api/v1/admin/backups", get(routes::list_stored_backups))
        .route(
            "/api/v1/admin/backups/:name",
            get(routes::download_stored_backup),
        )
        .route("/api/v1/admin/storage", get(routes::storage_overview))
        .route(
            "/api/v1/admin/storage/cleanup",
            post(routes::cleanup_storage),
        )
        .route("/api/v1/sync/comic", post(routes::get_synced_comic))
        .route(
            "/api/v1/sync/favorite",
            post(routes::get_synced_comic_in_favorite),
        )
        .route(
            "/api/v1/sync/search",
            post(routes::get_synced_comic_in_search),
        )
        .route(
            "/api/v1/sync/weekly",
            post(routes::get_synced_comic_in_weekly),
        )
        .route("/api/v1/events", get(routes::events))
        .layer(middleware::from_fn_with_state(state.clone(), require_auth));

    public
        .merge(protected)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::attach_login_source,
        ))
        .layer(DefaultBodyLimit::max(32 * 1024 * 1024))
        .layer(TraceLayer::new_for_http())
        // 漫画库、任务列表等 JSON 可能很大；默认谓词会跳过 SSE 和已压缩内容。
        .layer(CompressionLayer::new())
        .layer(middleware::from_fn(security_headers))
        .fallback(spa_or_api_not_found)
        .with_state(state)
}

/// 未匹配的路径：`/api` 之下返回 JSON 404，其余交给 SPA 处理。
///
/// 如果直接用 `fallback_service(ServeDir)`，访问不存在的接口会拿到 200 的
/// `index.html`，前端会把 HTML 当成 JSON 解析，错误信息完全失真。
/// 内容安全策略：脚本只允许同源加载；Vue/Naive UI 使用内联样式因此放行 style 内联；
/// 封面兜底图来自上游 CDN，仅放行这两个域名；连接只允许同源（含 SSE）。
const CONTENT_SECURITY_POLICY: &str = concat!(
    "default-src 'self'; ",
    "script-src 'self'; ",
    "style-src 'self' 'unsafe-inline'; ",
    "img-src 'self' data: blob: https://cdn-msp2.jmapiproxy2.cc https://cdn-msp.18comic.vip; ",
    "connect-src 'self'; ",
    "font-src 'self' data:; ",
    "media-src 'self' blob:; ",
    "worker-src 'self' blob:; ",
    "object-src 'none'; ",
    "base-uri 'self'; ",
    "form-action 'self'; ",
    "frame-ancestors 'none'"
);

/// 给所有响应补上基础安全头；接口响应默认禁止缓存，避免代理或浏览器保存账号、任务等敏感数据。
/// 阅读器图片会显式设置长缓存，这里必须保留端点自己的 Cache-Control。
fn apply_security_headers<B>(response: &mut axum::response::Response<B>, is_api: bool) {
    let headers = response.headers_mut();
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        HeaderName::from_static("x-frame-options"),
        HeaderValue::from_static("DENY"),
    );
    headers.insert(
        HeaderName::from_static("referrer-policy"),
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("geolocation=(), microphone=(), camera=()"),
    );
    headers.insert(
        HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static(CONTENT_SECURITY_POLICY),
    );
    if is_api && !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
}

/// 为所有响应追加安全响应头。
async fn security_headers(request: axum::extract::Request, next: middleware::Next) -> Response {
    let is_api = request.uri().path().starts_with("/api/");
    let mut response = next.run(request).await;
    apply_security_headers(&mut response, is_api);
    response
}

/// API 路径返回 JSON 404，其余路径回退到前端入口。
async fn spa_or_api_not_found(
    State(state): State<ServerState>,
    request: axum::extract::Request,
) -> axum::response::Response {
    use axum::response::IntoResponse;

    let path = request.uri().path().to_string();
    if path == "/api" || path.starts_with("/api/") {
        let mut response = crate::error::AppError::not_found("接口不存在").into_response();
        apply_security_headers(&mut response, true);
        return response;
    }

    // 带哈希的静态资源可以长期缓存；入口 HTML 必须每次校验，否则升级后可能加载到已删除的旧资源。
    let is_html = path == "/" || path.ends_with(".html");
    let is_asset = path.starts_with("/assets/");
    // 只对静态资源启用压缩；SSE 走独立路由，不会被压缩层缓冲。
    let static_service = ServiceBuilder::new()
        .layer(CompressionLayer::new())
        .service(
            ServeDir::new(&state.paths.static_dir)
                .fallback(ServeFile::new(state.paths.static_dir.join("index.html"))),
        );
    match tower::ServiceExt::oneshot(static_service, request).await {
        // ServeDir 的响应体类型和 axum 的 Body 不同，这里做一次包装。
        Ok(mut response) => {
            // SPA 回退也会把 index.html 返回给 `/comics/123` 之类的路径，
            // 因此不能只看请求路径，还要看实际响应类型。
            let response_is_html = response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.starts_with("text/html"));
            if is_html || response_is_html {
                response
                    .headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
            } else if is_asset {
                response.headers_mut().insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("public, max-age=31536000, immutable"),
                );
            }
            apply_security_headers(&mut response, false);
            response.map(axum::body::Body::new)
        }
        Err(_) => crate::error::AppError::internal("读取前端静态文件失败").into_response(), // coverage-exclude: 静态文件读取失败的 IO 防御分支
    }
}

/// 服务端默认监听端口。
pub const DEFAULT_PORT: u16 = 9063;

/// 根据 `SERVER_ADDR` / `PORT` 环境变量解析监听地址。
pub fn resolve_listen_addr() -> eyre::Result<String> {
    let server_addr = std::env::var("SERVER_ADDR").ok();
    let port = std::env::var("PORT").ok();
    listen_addr(server_addr.as_deref(), port.as_deref())
}

/// 校验并组合监听地址；未指定时回退到默认端口。
pub fn listen_addr(server_addr: Option<&str>, port: Option<&str>) -> eyre::Result<String> {
    if let Some(addr) = server_addr.map(str::trim).filter(|value| !value.is_empty()) {
        return Ok(addr.to_string());
    }

    let port = match port.map(str::trim).filter(|value| !value.is_empty()) {
        Some(raw) => raw
            .parse::<u16>()
            .wrap_err_with(|| format!("PORT `{raw}` 不是有效端口"))?,
        None => DEFAULT_PORT,
    };
    if port == 0 {
        return Err(eyre!("PORT 必须在 1-65535 之间"));
    }
    Ok(format!("0.0.0.0:{port}"))
}

/// 健康检查接口。
async fn health(State(state): State<ServerState>) -> Response {
    use axum::response::IntoResponse;

    if let Err(err) = state.db.run_blocking(|db| db.ping()).await {
        warn!(error = ?err, "健康检查失败"); // coverage-exclude: 健康检查数据库失败的防御日志
        return (
            // coverage-exclude: 健康检查失败的 503 响应对应分支
            axum::http::StatusCode::SERVICE_UNAVAILABLE, // coverage-exclude: 健康检查失败的 503 响应对应分支
            axum::Json(serde_json::json!({"status": "unhealthy"})), // coverage-exclude: 健康检查失败的 503 响应对应分支
        ) // coverage-exclude: 健康检查失败的 503 响应对应分支
            .into_response(); // coverage-exclude: 健康检查失败的 503 响应对应分支
    }
    axum::Json(routes::health_response(&state)).into_response()
}

#[cfg(test)]
mod tests {
    use axum::{body::Body, http::header, http::HeaderValue, response::Response};

    use super::{apply_security_headers, listen_addr, DEFAULT_PORT};
    use crate::test_support::TestServer;

    /// 测试用例：SPA 回退、静态资源缓存策略与 API 404 各自生效。
    #[tokio::test]
    async fn 静态资源缓存策略与接口_404() {
        let server = TestServer::new();
        let static_dir = &server.paths.static_dir;
        std::fs::create_dir_all(static_dir.join("assets")).unwrap();
        std::fs::write(static_dir.join("index.html"), "<html>spa</html>").unwrap();
        std::fs::write(static_dir.join("assets/app.js"), "console.log(1)").unwrap();

        let index = server.get("/", "").await;
        assert_eq!(index.status, axum::http::StatusCode::OK);
        assert_eq!(index.header("cache-control").as_deref(), Some("no-cache"));
        assert!(index.text().contains("spa"));

        let deep_link = server.get("/comics/123", "").await;
        assert_eq!(deep_link.status, axum::http::StatusCode::OK);
        assert_eq!(
            deep_link.header("cache-control").as_deref(),
            Some("no-cache")
        );

        let asset = server.get("/assets/app.js", "").await;
        assert_eq!(asset.status, axum::http::StatusCode::OK);
        assert_eq!(
            asset.header("cache-control").as_deref(),
            Some("public, max-age=31536000, immutable")
        );

        let missing_api = server.get("/api/v1/不存在", "").await;
        assert_eq!(missing_api.status, axum::http::StatusCode::NOT_FOUND);
        assert_eq!(missing_api.json()["error"]["code"], "not_found");
    }

    /// 测试用例：静态目录缺失时仍返回普通 404，而不是 panic 或 500。
    #[tokio::test]
    async fn 静态目录缺失返回_404() {
        let server = TestServer::new();
        std::fs::remove_dir_all(&server.paths.static_dir).unwrap();
        let response = server.get("/", "").await;
        assert_eq!(response.status, axum::http::StatusCode::NOT_FOUND);
    }

    /// 测试辅助：default port is uncommon。
    #[test]
    fn default_port_is_uncommon() {
        assert_eq!(
            listen_addr(None, None).unwrap(),
            format!("0.0.0.0:{DEFAULT_PORT}")
        );
    }

    /// 测试辅助：port env overrides default。
    #[test]
    fn port_env_overrides_default() {
        assert_eq!(listen_addr(None, Some("8080")).unwrap(), "0.0.0.0:8080");
    }

    /// 测试辅助：server addr wins over port。
    #[test]
    fn server_addr_wins_over_port() {
        assert_eq!(
            listen_addr(Some("127.0.0.1:8081"), Some("9063")).unwrap(),
            "127.0.0.1:8081"
        );
    }

    /// 测试辅助：empty values fall back to default。
    #[test]
    fn empty_values_fall_back_to_default() {
        assert_eq!(
            listen_addr(Some("   "), Some(" ")).unwrap(),
            format!("0.0.0.0:{DEFAULT_PORT}")
        );
    }

    /// 测试辅助：invalid port returns error。
    #[test]
    fn invalid_port_returns_error() {
        assert!(listen_addr(None, Some("abc")).is_err());
        assert!(listen_addr(None, Some("0")).is_err());
    }

    /// 测试辅助：api cache control keeps endpoint header and defaults to no store。
    #[test]
    fn api_cache_control_keeps_endpoint_header_and_defaults_to_no_store() {
        let mut response = Response::new(Body::empty());
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=31536000, immutable"),
        );
        apply_security_headers(&mut response, true);
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok()),
            Some("private, max-age=31536000, immutable")
        );

        let mut response = Response::new(Body::empty());
        apply_security_headers(&mut response, true);
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok()),
            Some("no-store")
        );
    }
    /// 测试用例：监听地址解析读取环境变量。
    #[test]
    fn resolve_listen_addr_reads_env() {
        static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _lock = ENV_LOCK.lock().unwrap();
        std::env::set_var("SERVER_ADDR", "127.0.0.1:1234");
        std::env::set_var("PORT", "9999");
        assert_eq!(super::resolve_listen_addr().unwrap(), "127.0.0.1:1234");
        std::env::remove_var("SERVER_ADDR");
        assert_eq!(super::resolve_listen_addr().unwrap(), "0.0.0.0:9999");
        std::env::remove_var("PORT");
    }
}
