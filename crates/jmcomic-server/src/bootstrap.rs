//! 启动流程：初始化路径、数据库、配置、任务恢复与后台循环。
//!
//! 把启动逻辑放在库里而不是 `main.rs`，可以针对单实例锁、自动登录、
//! 管理员重置等分支写测试，避免这些关键路径只能靠人工验证。

use std::{fs::OpenOptions, path::Path, sync::Arc};

use eyre::{eyre, WrapErr};
use fs2::FileExt;
use jmcomic_core::{logger, paths::AppPaths, AppHandle};
use tracing::{info, warn};

use crate::{
    auth::AuthService,
    cache::ResponseCache,
    config_service::{ConfigCipher, ConfigService},
    db::Database,
    maintenance,
    state::{self, ServerState},
};

/// 启动阶段开关：测试可以只初始化状态，不启动日志和后台循环。
#[derive(Debug, Clone, Copy)]
pub struct StartupOptions {
    /// 是否启动维护、自动检查与 JM 自动登录等后台任务。
    pub start_background: bool,
    /// 是否初始化全局日志器（进程内只能初始化一次）。
    pub init_logging: bool,
}

impl Default for StartupOptions {
    /// 生产默认：日志与后台任务都启动。
    fn default() -> Self {
        Self {
            start_background: true,
            init_logging: true,
        }
    }
}

/// 初始化服务端状态：数据库、配置、应用句柄、启动清理与任务恢复。
pub async fn bootstrap(paths: AppPaths, options: StartupOptions) -> eyre::Result<ServerState> {
    let db = Database::open(&paths.db_path, &paths)?;
    let cipher = ConfigCipher::load_or_create(&paths.secrets_dir)?;
    let config_service = Arc::new(ConfigService::new(db.clone(), paths.clone(), cipher));
    let config = config_service.load()?;

    let app = AppHandle::new(paths.clone(), config);
    app.set_task_store(Arc::new(db.clone()));
    if options.init_logging {
        logger::init(&app).wrap_err("初始化日志失败")?;
    }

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
        auto_backup_lock: Arc::new(tokio::sync::Mutex::new(())),
        upstream_cache: Arc::new(ResponseCache::from_env()),
        storage_cache: Arc::new(crate::storage::StorageCache::from_default_ttl()),
        inventory_cache: crate::inventory::InventoryCache::new(),
        online_reader_cache: Arc::new(crate::online_reader::OnlineChapterCache::default()),
        online_comic_cache: Arc::new(crate::online_reader::OnlineComicCache::default()),
        online_image_flights: Arc::new(crate::online_reader::OnlineImageFlights::default()),
    };

    // 必须先完成启动清理，再恢复下载任务；否则清理线程可能删掉正在写入的 .part 文件。
    if let Err(err) = maintenance::run_startup_cleanup(state.clone()).await {
        warn!(error = ?err, "启动清理失败"); // coverage-exclude: 启动清理失败的防御分支
    }

    let restored = app
        .download_manager_ref()
        .restore_tasks()
        .wrap_err("恢复下载任务失败")?;
    if restored > 0 {
        info!(restored, "已恢复下载任务"); // coverage-exclude: 启动恢复任务数量日志（测试无待恢复任务）
    }
    let interrupted = db
        .mark_export_tasks_interrupted()
        .wrap_err("标记导出任务失败")?;
    if interrupted > 0 {
        info!(interrupted, "已将上次运行中的导出任务标记为中断"); // coverage-exclude: 导出中断恢复数量日志（测试无中断任务）
    }
    let _ = db.prune_sessions();
    let _ = db.prune_audit_events(30);

    if options.start_background {
        maintenance::spawn_maintenance(state.clone());
        crate::update_check::spawn_auto_check(state.clone());
        crate::backup::spawn_auto_backup(state.clone());
        crate::inventory::spawn_inventory_event_listener(
            state.inventory_cache.clone(),
            app.clone(),
        );
        spawn_jm_auto_login(app);
    }

    Ok(state)
}

/// 启动 JM 自动登录后台任务。
pub fn spawn_jm_auto_login(app: AppHandle) {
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
pub fn acquire_instance_lock(paths: &AppPaths) -> eyre::Result<std::fs::File> {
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

/// 从备份归档恢复数据库与密钥（命令行子命令入口）。
///
/// 必须先停止正在运行的服务：先抢占单实例锁，确保不会在服务写入数据库时替换文件。
pub fn restore_backup_command(archive_path: &Path) -> eyre::Result<crate::backup::RestoreSummary> {
    let paths = AppPaths::from_env()?;
    let _lock = acquire_instance_lock(&paths)?;
    let summary = crate::backup::restore_backup_archive(archive_path, &paths)?;
    println!(
        "备份恢复完成：格式版本 {}，数据库 {} 字节{}",
        summary.format_version,
        summary.database_bytes,
        if summary.restored_secret_key {
            "，已恢复加密密钥"
        } else {
            "，未包含加密密钥（保留现有密钥）"
        }
    );
    if summary.legacy_without_checksums {
        println!("提示：该备份是旧版格式，没有 SHA-256 校验信息");
    }
    if let Some(snapshot) = &summary.pre_restore_snapshot {
        println!("恢复前数据已保存到 {}", snapshot.display());
    }
    Ok(summary)
}

/// 重置管理员密码并输出提示。
pub fn reset_admin_password() -> eyre::Result<()> {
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
pub async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %err, "监听 Ctrl+C 失败"); // coverage-exclude: 操作系统信号监听失败防御分支
        } // coverage-exclude: 操作系统信号监听失败防御分支
    }; // coverage-exclude: 操作系统信号监听失败防御分支

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(err) => tracing::error!(error = %err, "监听 SIGTERM 失败"), // coverage-exclude: 操作系统信号监听失败防御分支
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
    use std::sync::Mutex;

    use jmcomic_core::{
        config::{ApiDomainMode, Config},
        test_support::MockJmSite,
        types::ProxyMode,
    };

    use super::*;
    use crate::test_support::test_paths;

    /// 环境变量用例互相隔离。
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    /// 创建临时路径集合，供启动用例复用。
    fn temp_paths() -> (tempfile::TempDir, AppPaths) {
        let dir = tempfile::tempdir().expect("创建临时目录");
        let paths = test_paths(dir.path());
        paths.create_dirs().expect("创建目录");
        (dir, paths)
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)] // 测试需要在整个异步启动期间串行化环境变量读写
    async fn bootstrap_initializes_state_without_background() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        std::env::set_var("ADMIN_USERNAME", "admin");
        std::env::set_var("ADMIN_PASSWORD", "bootstrap-pass-1");
        let (_dir, paths) = temp_paths();
        let state = bootstrap(
            paths.clone(),
            StartupOptions {
                start_background: false,
                init_logging: false,
            },
        )
        .await
        .expect("启动成功");

        assert_eq!(state.db.count_users().expect("统计管理员"), 1);
        assert_eq!(state.paths.data_dir, paths.data_dir);
        assert!(state
            .app
            .download_manager_ref()
            .download_tasks
            .read()
            .is_empty());
        std::env::remove_var("ADMIN_USERNAME");
        std::env::remove_var("ADMIN_PASSWORD");
    }

    #[tokio::test]
    async fn auto_login_handles_all_branches() {
        let site = MockJmSite::start();
        let profile = jmcomic_core::responses::GetUserProfileRespData {
            username: "auto".to_string(),
            ..Default::default()
        };
        site.set_data("/login", serde_json::to_value(&profile).unwrap());

        let dir = tempfile::tempdir().expect("创建临时目录");
        let paths = test_paths(dir.path());
        paths.create_dirs().unwrap();
        let mut config = Config::default_for(&paths);
        config.username = "auto".to_string();
        config.password = "secret".to_string();
        config.api_domain_mode = ApiDomainMode::Custom;
        config.custom_api_domain = site.base_url();
        config.proxy_mode = ProxyMode::NoProxy;
        let app = AppHandle::new(paths.clone(), config.clone());

        spawn_jm_auto_login(app.clone());
        for _ in 0..40 {
            if site.count("/login") > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert_eq!(site.count("/login"), 1);

        // 上游失败只记录日志，不 panic。
        site.set_status("/login", 400, r#"{"code":400,"data":""}"#);
        spawn_jm_auto_login(app.clone());
        for _ in 0..40 {
            if site.count("/login") > 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert_eq!(site.count("/login"), 2);

        // 没保存凭据时直接返回，不发请求。
        let mut anonymous = config;
        anonymous.username.clear();
        anonymous.password.clear();
        let app = AppHandle::new(paths, anonymous);
        spawn_jm_auto_login(app);
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert_eq!(site.count("/login"), 2);
    }

    #[test]
    fn instance_lock_rejects_second_process() {
        let (_dir, paths) = temp_paths();
        let first = acquire_instance_lock(&paths).expect("第一次加锁成功");
        let error = acquire_instance_lock(&paths).expect_err("第二次加锁应当失败");
        assert!(format!("{error:#}").contains("已有另一个"));
        drop(first);
        acquire_instance_lock(&paths).expect("释放后可以重新加锁");
    }

    #[test]
    fn restore_backup_command_requires_lock_and_restores_files() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let dir = tempfile::tempdir().expect("创建临时目录");
        std::env::set_var("DATA_DIR", dir.path());
        std::env::remove_var("DB_PATH");
        std::env::remove_var("SECRETS_DIR");
        let paths = AppPaths::from_env().expect("解析路径");
        let new_db = b"SQLite format 3\0new-db".to_vec();
        let source_db = paths.temp_dir.join("source.db");
        std::fs::write(&source_db, &new_db).unwrap();
        std::fs::write(paths.secrets_dir.join("jm.key"), b"new-key").unwrap();
        let archive = paths.temp_dir.join("backup.zip");
        crate::backup::build_backup_archive(
            &source_db,
            &paths.secrets_dir,
            &archive,
            "2026-01-01T00:00:00+08:00",
            None,
        )
        .unwrap();
        std::fs::write(&paths.db_path, b"SQLite format 3\0old-db").unwrap();
        std::fs::write(paths.secrets_dir.join("jm.key"), b"old-key").unwrap();

        // 实例锁被占用时拒绝恢复，避免服务运行中替换数据库。
        let lock = acquire_instance_lock(&paths).expect("加锁");
        let error = restore_backup_command(&archive).expect_err("运行中不允许恢复");
        assert!(format!("{error:#}").contains("已有另一个"));
        drop(lock);

        let summary = restore_backup_command(&archive).expect("恢复成功");
        assert!(!summary.legacy_without_checksums);
        assert!(summary.restored_secret_key);
        assert_eq!(std::fs::read(&paths.db_path).unwrap(), new_db);
        assert_eq!(
            std::fs::read(paths.secrets_dir.join("jm.key")).unwrap(),
            b"new-key"
        );

        // 旧版 v1 且不含密钥的归档走提示分支，同时保留现有密钥。
        let legacy_archive = paths.temp_dir.join("legacy.zip");
        let file = std::fs::File::create(&legacy_archive).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        writer.start_file("manifest.json", options).unwrap();
        std::io::Write::write_all(
            &mut writer,
            br#"{"formatVersion":1,"files":["db/jmcomic.db"]}"#,
        )
        .unwrap();
        writer.start_file("db/jmcomic.db", options).unwrap();
        std::io::Write::write_all(&mut writer, b"SQLite format 3\0legacy-db").unwrap();
        writer.finish().unwrap();
        let summary = restore_backup_command(&legacy_archive).expect("旧版恢复成功");
        assert!(summary.legacy_without_checksums);
        assert!(!summary.restored_secret_key);
        assert_eq!(
            std::fs::read(&paths.db_path).unwrap(),
            b"SQLite format 3\0legacy-db"
        );
        assert_eq!(
            std::fs::read(paths.secrets_dir.join("jm.key")).unwrap(),
            b"new-key"
        );

        std::env::remove_var("DATA_DIR");
    }

    #[tokio::test]
    async fn reset_admin_password_requires_env_and_updates_password() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let (dir, paths) = temp_paths();
        std::env::set_var("DATA_DIR", dir.path());
        std::env::set_var("DB_PATH", &paths.db_path);
        std::env::set_var("ADMIN_USERNAME", "admin");
        std::env::remove_var("ADMIN_PASSWORD");
        let error = reset_admin_password().expect_err("缺少密码变量应当失败");
        assert!(format!("{error:#}").contains("ADMIN_PASSWORD"));

        let db = Database::open(&paths.db_path, &paths).expect("打开数据库");
        let auth = AuthService::new(db);
        auth.create_admin("admin", "old-password")
            .expect("创建管理员");

        std::env::set_var("ADMIN_PASSWORD", "new-password-1");
        reset_admin_password().expect("重置成功");
        assert!(auth.login("admin", "new-password-1").is_ok());

        std::env::remove_var("DATA_DIR");
        std::env::remove_var("DB_PATH");
        std::env::remove_var("ADMIN_USERNAME");
        std::env::remove_var("ADMIN_PASSWORD");
    }
}
