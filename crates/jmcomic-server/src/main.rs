mod auth;
mod config_service;
mod db;
mod error;
mod maintenance;
mod routes;
mod state;

use std::{fs::OpenOptions, sync::Arc};

use axum::{
    extract::{DefaultBodyLimit, State},
    middleware,
    routing::{delete, get, post},
    Router,
};
use eyre::{eyre, WrapErr};
use fs2::FileExt;
use jmcomic_core::{logger, paths::AppPaths, AppHandle};
use tokio::net::TcpListener;
use tower_http::{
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

    let router = build_router(state);
    let addr = std::env::var("SERVER_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".to_string());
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
        .route(
            "/api/v1/config",
            get(routes::get_config).put(routes::save_config),
        )
        .route("/api/v1/jm/login", post(routes::jm_login))
        .route("/api/v1/jm/search", get(routes::search))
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

    let static_dir = state.paths.static_dir.clone();
    let index_file = static_dir.join("index.html");
    let static_service = ServeDir::new(&static_dir).fallback(ServeFile::new(index_file));

    public
        .merge(protected)
        .layer(DefaultBodyLimit::max(32 * 1024 * 1024))
        .layer(TraceLayer::new_for_http())
        .fallback_service(static_service)
        .with_state(state)
}

async fn health(State(state): State<ServerState>) -> axum::Json<routes::HealthResponse> {
    axum::Json(routes::health_response(&state))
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
