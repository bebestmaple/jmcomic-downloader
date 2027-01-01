use super::tests::{build_archive, temp_paths_with_files};
use super::*;
use crate::test_support::TestServer;

/// 自动备份：关闭跳过、到期生成、未到期跳过、按保留份数清理并记录成功状态。
#[tokio::test]
async fn 自动备份按配置调度并清理旧归档() {
    let disabled = TestServer::new();
    assert!(auto_backup_if_due(&disabled.state).await.unwrap().is_none());

    let server = TestServer::with_config(|config| {
        config.auto_backup_enabled = true;
        config.auto_backup_interval_hours = 1;
        config.auto_backup_retention_count = 2;
    });
    let first = auto_backup_if_due(&server.state)
        .await
        .unwrap()
        .expect("首次到期应生成备份");
    assert!(first.is_file());
    assert!(first
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with(AUTO_BACKUP_PREFIX));
    assert!(server
        .db
        .app_state_get(AUTO_BACKUP_STATE_KEY)
        .unwrap()
        .is_some());
    let auto_entries = |dir: &Path| -> usize {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter(|entry| {
                        entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with(AUTO_BACKUP_PREFIX)
                    })
                    .count()
            })
            .unwrap_or(0)
    };
    // 刚成功过，不应重复执行。
    assert!(auto_backup_if_due(&server.state).await.unwrap().is_none());
    assert_eq!(auto_entries(&backups_dir(&server.paths)), 1);

    // 把最后成功时间改旧，连续生成两次，保留份数限制为 2。
    for _ in 0..2 {
        server.db.app_state_set(AUTO_BACKUP_STATE_KEY, "0").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let created = auto_backup_if_due(&server.state).await.unwrap();
        assert!(created.is_some());
    }
    assert_eq!(auto_entries(&backups_dir(&server.paths)), 2);
    assert_eq!(server.db.count_audit_events("auto_backup").unwrap(), 3);
}

/// 自动备份单飞锁避免定时轮询与配置触发的检查并发重复备份。
#[tokio::test]
async fn 自动备份单飞锁避免并发重复执行() {
    let server = TestServer::with_config(|config| {
        config.auto_backup_enabled = true;
        config.auto_backup_interval_hours = 1;
    });
    let guard = server
        .state
        .auto_backup_lock
        .try_lock()
        .expect("初始应可加锁");
    assert!(auto_backup_if_due(&server.state).await.unwrap().is_none());
    drop(guard);
    let created = auto_backup_if_due(&server.state).await.unwrap();
    assert!(created.is_some());
    let auto_count = std::fs::read_dir(backups_dir(&server.paths))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(AUTO_BACKUP_PREFIX)
        })
        .count();
    assert_eq!(auto_count, 1);
}

/// 保存配置启用或调整自动备份策略后会立即触发检查，无需等待定时轮询。
#[tokio::test]
async fn 保存配置启用自动备份会立即触发备份() {
    use crate::{auth::CurrentUser, routes::save_config};
    use axum::{
        extract::{Extension, State},
        Json,
    };

    let server = TestServer::new();
    let admin = || {
        Extension(CurrentUser {
            id: 1,
            username: "admin".to_string(),
        })
    };
    let auto_names = |dir: &Path| -> Vec<String> {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().to_string())
                    .filter(|name| name.starts_with(AUTO_BACKUP_PREFIX))
                    .collect()
            })
            .unwrap_or_default()
    };
    let wait_for_auto = |dir: PathBuf, expected: usize| async move {
        for _ in 0..200 {
            if auto_names(&dir).len() >= expected {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        false
    };

    // 默认关闭时保存配置不会触发自动备份。
    let mut config = server.state.app.config_ref().read().clone();
    let _ = save_config(State(server.state.clone()), admin(), Json(config.clone()))
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    let dir = backups_dir(&server.paths);
    assert!(auto_names(&dir).is_empty());

    // 首次启用后应立即生成一份自动备份。
    config.auto_backup_enabled = true;
    let _ = save_config(State(server.state.clone()), admin(), Json(config.clone()))
        .await
        .unwrap();
    assert!(wait_for_auto(dir.clone(), 1).await);
    assert_eq!(auto_names(&dir).len(), 1);

    // 调整间隔后重置上次成功时间，应再次立即触发。
    server.db.app_state_set(AUTO_BACKUP_STATE_KEY, "0").unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    config.auto_backup_interval_hours = 2;
    let _ = save_config(State(server.state.clone()), admin(), Json(config))
        .await
        .unwrap();
    assert!(wait_for_auto(dir.clone(), 2).await);
    assert_eq!(auto_names(&dir).len(), 2);
}

/// 自动备份失败时记录一次失败审计，并在 6 小时内节流不重复记录。
#[tokio::test]
async fn 自动备份失败审计按节流窗口去重() {
    let server = TestServer::with_config(|config| {
        config.auto_backup_enabled = true;
        config.auto_backup_interval_hours = 1;
    });
    let blocker = server.paths.data_dir.join(BACKUPS_DIR_NAME);
    std::fs::write(&blocker, b"block").unwrap();
    assert!(auto_backup_if_due(&server.state).await.is_err());
    assert_eq!(
        server.db.count_audit_events("auto_backup_failed").unwrap(),
        1
    );
    let now = chrono::Utc::now().timestamp().to_string();
    server
        .db
        .app_state_set(AUTO_BACKUP_FAIL_AUDIT_KEY, &now)
        .unwrap();
    assert!(auto_backup_if_due(&server.state).await.is_err());
    assert_eq!(
        server.db.count_audit_events("auto_backup_failed").unwrap(),
        1
    );
}

/// 备份归档辅助函数覆盖建目录、失败清理与旧文件清理分支。
#[test]
fn 备份归档辅助函数覆盖成功与失败路径() {
    let server = TestServer::new();
    let target = server.paths.data_dir.join("nested/archives/backup.zip");
    let manifest =
        create_backup_archive(&server.db, &server.paths, &target, "2026-01-01T00:00:00Z").unwrap();
    assert!(target.is_file());
    assert!(manifest.includes_secret_key);
    // 临时数据库快照应被清理。
    assert!(!std::fs::read_dir(&server.paths.temp_dir)
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| entry
            .file_name()
            .to_string_lossy()
            .starts_with(".backup-snapshot-")));

    let blocked = server.paths.temp_dir.join("blocked");
    std::fs::write(&blocked, b"file").unwrap();
    assert!(create_backup_archive(
        &server.db,
        &server.paths,
        &blocked.join("backup.zip"),
        "2026-01-01T00:00:00Z",
    )
    .is_err());

    // prune_backup_files：不存在的目录返回 0；keep=0 按至少保留 1 份处理。
    assert_eq!(
        prune_backup_files(
            &server.paths.temp_dir.join("missing"),
            AUTO_BACKUP_PREFIX,
            2
        )
        .unwrap(),
        0
    );
    let dir = server.paths.temp_dir.join("prune");
    std::fs::create_dir_all(dir.join("nested")).unwrap();
    for name in [
        "auto-backup-1.zip",
        "auto-backup-2.zip",
        "auto-backup-3.zip",
        "pre-restore-1.zip",
        "auto-backup-4.txt",
    ] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    assert_eq!(prune_backup_files(&dir, AUTO_BACKUP_PREFIX, 0).unwrap(), 2);
    let remaining: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    assert!(remaining.contains(&"auto-backup-3.zip".to_string()));
    assert!(remaining.contains(&"pre-restore-1.zip".to_string()));
    assert!(remaining.contains(&"auto-backup-4.txt".to_string()));
    assert!(dir.join("nested").is_dir());
}

/// 恢复前快照：数据库不存在跳过，存在则生成并保留最近 5 份；快照失败不阻断恢复。
#[test]
fn 恢复前快照覆盖缺失与旧快照清理() {
    let (_dir, paths) = temp_paths_with_files();
    let first = snapshot_before_restore(&paths).unwrap().unwrap();
    assert!(first.is_file());
    assert!(first
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with(PRE_RESTORE_PREFIX));

    let snapshots_dir = backups_dir(&paths);
    for index in 0..7 {
        std::fs::write(
            snapshots_dir.join(format!(
                "{PRE_RESTORE_PREFIX}20000101-000000-{index:03}.zip"
            )),
            b"old",
        )
        .unwrap();
    }
    std::thread::sleep(std::time::Duration::from_millis(5));
    let second = snapshot_before_restore(&paths).unwrap().unwrap();
    let snapshot_count = std::fs::read_dir(&snapshots_dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(PRE_RESTORE_PREFIX)
        })
        .count();
    assert!(snapshot_count <= RESTORE_SNAPSHOT_KEEP);
    assert!(second.is_file());
    assert!(!snapshots_dir
        .join(format!("{PRE_RESTORE_PREFIX}20000101-000000-000.zip"))
        .exists());

    let missing = AppPaths {
        db_path: paths.temp_dir.join("missing.db"),
        ..paths.clone()
    };
    assert!(snapshot_before_restore(&missing).unwrap().is_none());

    // 恢复目标归档存在、但备份目录被占成文件时，恢复前快照失败仅告警，恢复继续。
    let archive = build_archive(&paths, "继续恢复.zip");
    let blocked_root = paths.temp_dir.join("blocked-data");
    let blocked_paths = AppPaths {
        data_dir: blocked_root.clone(),
        db_path: blocked_root.join("jmcomic.db"),
        secrets_dir: blocked_root.join("secrets"),
        ..paths.clone()
    };
    std::fs::create_dir_all(&blocked_paths.data_dir).unwrap();
    std::fs::copy(&paths.db_path, &blocked_paths.db_path).unwrap();
    std::fs::create_dir_all(&blocked_paths.secrets_dir).unwrap();
    std::fs::write(backups_dir(&blocked_paths), b"file").unwrap();
    let summary = restore_backup_archive(&archive, &blocked_paths).unwrap();
    assert!(summary.pre_restore_snapshot.is_none());
}
