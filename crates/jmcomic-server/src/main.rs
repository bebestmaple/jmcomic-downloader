//! 启动入口：解析环境变量、初始化服务端状态并启动 HTTP 服务。

use jmcomic_core::paths::AppPaths;
use jmcomic_server::{
    bootstrap::{self, StartupOptions},
    build_router, resolve_listen_addr,
};
use tokio::net::TcpListener;
use tracing::info;

#[tokio::main]
/// 启动服务端。
async fn main() -> eyre::Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("reset-admin-password") => return bootstrap::reset_admin_password(),
        Some("restore-backup") => {
            let archive = args
                .next()
                .ok_or_else(|| eyre::eyre!("用法: jmcomic-server restore-backup <备份.zip>"))?;
            if args.next().is_some() {
                return Err(eyre::eyre!(
                    "用法: jmcomic-server restore-backup <备份.zip>"
                ));
            }
            bootstrap::restore_backup_command(std::path::Path::new(&archive))?;
            return Ok(());
        }
        _ => {}
    }

    let paths = AppPaths::from_env()?;
    // 先抢单实例锁，再做任何数据库写入，避免两个进程同时初始化管理员或恢复任务。
    let _lock = bootstrap::acquire_instance_lock(&paths)?;
    let state = bootstrap::bootstrap(paths, StartupOptions::default()).await?;

    let router = build_router(state);
    let addr = resolve_listen_addr()?;
    let listener = TcpListener::bind(&addr).await?;
    info!(addr, "JMComic Web 服务已启动");

    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(bootstrap::shutdown_signal())
    .await?;
    Ok(())
}
