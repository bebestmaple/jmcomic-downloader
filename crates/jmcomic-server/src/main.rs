mod auth;
mod config_service;
mod db;
mod error;
mod maintenance;
mod reader;
mod routes;
mod state;

use std::{fs::OpenOptions, sync::Arc};

use axum::{
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderName, HeaderValue},
    middleware,
    response::Response,
    routing::{delete, get, post},
    Router,
};
use eyre::{eyre, WrapErr};
use fs2::FileExt;
use jmcomic_core::{logger, paths::AppPaths, AppHandle};
use tokio::net::TcpListener;
use tower::ServiceBuilder;
use tower_http::{
    compression::CompressionLayer,
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};
use tracing::{info, warn};

use crate::{
    auth::{require_auth, AuthService},
    config_service::{ConfigCipher, ConfigService},
    db::Database,
    state::ServerState,
};

#[tokio::main]
async fn main() -> eyre::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("reset-admin-password") {
        return reset_admin_password();
    }

    let paths = AppPaths::from_env()?;
    // 先抢单实例锁，再做任何数据库写入，避免两个进程同时初始化管理员或恢复任务。
    let _lock = acquire_instance_lock(&paths)?;
    let db = Database::open(&paths.db_path, &paths)?;
    let cipher = ConfigCipher::load_or_create(&paths.secrets_dir)?;
    let config_service = Arc::new(ConfigService::new(db.clone(), paths.clone(), cipher));
    let config = config_service.load()?;

    let app = AppHandle::new(paths.clone(), config);
    app.set_task_store(Arc::new(db.clone()));
    logger::init(&app).wrap_err("初始化日志失败")?;

    let auth = Arc::new(AuthService::new(db.clone()));
    auth.bootstrap_admin()?;

    let state = ServerState {
        app: app.clone(),
        db: db.clone(),
        config: config_service,
        auth,
        paths: paths.clone(),
        started_at: std::time::Instant::now(),
        background: Arc::new(state::BackgroundJobs::default()),
        export_lock: Arc::new(tokio::sync::Mutex::new(())),
    };

    // 必须先完成启动清理，再恢复下载任务；否则清理线程可能删掉正在写入的 .part 文件。
    if let Err(err) = maintenance::run_startup_cleanup(state.clone()).await {
        warn!(error = ?err, "启动清理失败");
    }

    let restored = app
        .download_manager_ref()
        .restore_tasks()
        .wrap_err("恢复下载任务失败")?;
    if restored > 0 {
        info!(restored, "已恢复下载任务");
    }
    let interrupted = db
        .mark_export_tasks_interrupted()
        .wrap_err("标记导出任务失败")?;
    if interrupted > 0 {
        info!(interrupted, "已将上次运行中的导出任务标记为中断");
    }
    let _ = db.prune_sessions();
    let _ = db.prune_audit_events(30);

    maintenance::spawn_maintenance(state.clone());
    spawn_jm_auto_login(app.clone());

    let router = build_router(state);
    let addr = resolve_listen_addr()?;
    let listener = TcpListener::bind(&addr)
        .await
        .wrap_err(format!("监听 `{addr}` 失败"))?;
    info!(addr, "JMComic Web 服务已启动");

    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .wrap_err("HTTP 服务异常退出")?;
    Ok(())
}

fn build_router(state: ServerState) -> Router {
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
        .route("/api/v1/downloaded", get(routes::downloaded_comics))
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
            "/api/v1/reading/progress",
            get(reader::get_progress).put(reader::save_progress),
        )
        .route("/api/v1/reading/continue", get(reader::continue_reading))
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
    if is_api && !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
}

async fn security_headers(request: axum::extract::Request, next: middleware::Next) -> Response {
    let is_api = request.uri().path().starts_with("/api/");
    let mut response = next.run(request).await;
    apply_security_headers(&mut response, is_api);
    response
}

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
        Err(_) => crate::error::AppError::internal("读取前端静态文件失败").into_response(),
    }
}

/// JM 的登录 Cookie 只保存在内存的 Cookie Jar 中。服务重启后用配置里的账号密码自动恢复登录，
/// 避免每次重启都要手动在设置里重新登录。失败只记录日志，不影响 Web 服务启动。
fn spawn_jm_auto_login(app: AppHandle) {
    tokio::spawn(async move {
        let (username, password) = {
            let config = app.config_ref().read();
            (config.username.clone(), config.password.clone())
        };
        if username.trim().is_empty() || password.is_empty() {
            return;
        }
        match app.jm_client_ref().login(&username, &password).await {
            Ok(profile) => info!(username = %profile.username, "JM 自动登录成功"),
            Err(err) => warn!(error = ?err, "JM 自动登录失败，请在设置中重新登录 JM"),
        }
    });
}

const DEFAULT_PORT: u16 = 9063;

fn resolve_listen_addr() -> eyre::Result<String> {
    let server_addr = std::env::var("SERVER_ADDR").ok();
    let port = std::env::var("PORT").ok();
    listen_addr(server_addr.as_deref(), port.as_deref())
}

fn listen_addr(server_addr: Option<&str>, port: Option<&str>) -> eyre::Result<String> {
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

async fn health(State(state): State<ServerState>) -> Response {
    use axum::response::IntoResponse;

    if let Err(err) = state.db.ping() {
        warn!(error = ?err, "健康检查失败");
        return (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(serde_json::json!({"status": "unhealthy"})),
        )
            .into_response();
    }
    axum::Json(routes::health_response(&state)).into_response()
}

fn acquire_instance_lock(paths: &AppPaths) -> eyre::Result<std::fs::File> {
    let lock_path = paths.data_dir.join(".lock");
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .wrap_err(format!("打开实例锁 `{}` 失败", lock_path.display()))?;
    file.try_lock_exclusive().map_err(|_| {
        eyre!(
            "已有另一个 JMComic 服务实例在使用 `{}`",
            paths.data_dir.display()
        )
    })?;
    Ok(file)
}

fn reset_admin_password() -> eyre::Result<()> {
    let paths = AppPaths::from_env()?;
    let db = Database::open(&paths.db_path, &paths)?;
    let auth = AuthService::new(db);
    let username = std::env::var("ADMIN_USERNAME").ok();
    let password =
        std::env::var("ADMIN_PASSWORD").wrap_err("重置密码需要提供 ADMIN_PASSWORD 环境变量")?;
    auth.reset_admin_password(username.as_deref(), &password)?;
    println!("管理员密码已重置，现有会话已失效");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %err, "监听 Ctrl+C 失败");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(err) => tracing::error!(error = %err, "监听 SIGTERM 失败"),
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
    info!("收到退出信号，正在优雅停止");
}

#[cfg(test)]
mod tests {
    use axum::{body::Body, http::header, http::HeaderValue, response::Response};

    use super::{apply_security_headers, listen_addr, DEFAULT_PORT};

    #[test]
    fn default_port_is_uncommon() {
        assert_eq!(
            listen_addr(None, None).unwrap(),
            format!("0.0.0.0:{DEFAULT_PORT}")
        );
    }

    #[test]
    fn port_env_overrides_default() {
        assert_eq!(listen_addr(None, Some("8080")).unwrap(), "0.0.0.0:8080");
    }

    #[test]
    fn server_addr_wins_over_port() {
        assert_eq!(
            listen_addr(Some("127.0.0.1:8081"), Some("9063")).unwrap(),
            "127.0.0.1:8081"
        );
    }

    #[test]
    fn empty_values_fall_back_to_default() {
        assert_eq!(
            listen_addr(Some("   "), Some(" ")).unwrap(),
            format!("0.0.0.0:{DEFAULT_PORT}")
        );
    }

    #[test]
    fn invalid_port_returns_error() {
        assert!(listen_addr(None, Some("abc")).is_err());
        assert!(listen_addr(None, Some("0")).is_err());
    }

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
}
