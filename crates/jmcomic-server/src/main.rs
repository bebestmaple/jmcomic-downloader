//! 启动入口：解析环境变量、打开数据库、恢复任务、启动 HTTP 服务。

use std::{fs::OpenOptions, sync::Arc};

use eyre::{eyre, WrapErr};
use fs2::FileExt;
use jmcomic_core::{logger, paths::AppPaths, AppHandle};
use jmcomic_server::{
    auth::AuthService,
    build_router,
    config_service::{ConfigCipher, ConfigService},
    db::Database,
    maintenance, resolve_listen_addr,
    state::{self, ServerState},
};
use tokio::net::TcpListener;
use tracing::{info, warn};

#[tokio::main]
/// 启动服务端：初始化路径、数据库、路由和后台任务。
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
    jmcomic_server::update_check::spawn_auto_check(state.clone());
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

/// 启动 JM 自动登录后台任务。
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

/// 获取单实例运行锁，避免重复启动。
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

/// 重置管理员密码并输出新密码。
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

/// 等待 Ctrl+C 或 SIGTERM 后触发优雅退出。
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
