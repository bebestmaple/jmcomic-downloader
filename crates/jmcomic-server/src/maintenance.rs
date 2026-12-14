use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use jmcomic_core::{
    downloader::download_task_state::DownloadTaskState, extensions::PathIsImg, logger,
    task::TaskRecord,
};
use tracing::{info, warn};

use crate::state::ServerState;

/// 启动清理在恢复下载任务前由主流程执行；这里只负责按配置间隔跑日常维护。
pub fn spawn_maintenance(state: ServerState) {
    tokio::spawn(async move {
        // 先立即执行一次：频繁重启的容器原本可能永远等不到第一次 24 小时维护，
        // 过期导出文件、日志和临时 ZIP 就会一直堆积。
        if let Err(err) = run_daily_maintenance(state.clone()).await {
            warn!(error = ?err, "启动维护失败");
        }
        loop {
            let hours = {
                let config = state.app.config_ref().read();
                config.maintenance_interval_hours.max(1)
            };
            tokio::time::sleep(Duration::from_secs(hours * 3600)).await;
            if let Err(err) = run_daily_maintenance(state.clone()).await {
                warn!(error = ?err, "日常维护失败");
            }
        }
    });
}

pub async fn run_startup_cleanup(state: ServerState) -> eyre::Result<()> {
    let paths = state.paths.clone();
    let active = active_temp_dirs(&state)?;
    let retention = Duration::from_secs(
        state
            .app
            .config_ref()
            .read()
            .orphan_temp_retention_hours
            .max(1)
            * 3600,
    );
    tokio::task::spawn_blocking(move || {
        // 先恢复“旧章节目录已备份、新目录尚未改名”的中断现场，再清理临时文件。
        let (recovered, discarded) = recover_chapter_backups(&paths.download_dir)?;
        let removed = cleanup_part_files(&paths.download_dir, &paths.temp_dir)?;
        let zero = cleanup_zero_byte_images(&paths.download_dir)?;
        let orphan = cleanup_orphan_temp_dirs(&paths.download_dir, &active, retention)?;
        info!(recovered, discarded, removed, zero, orphan, "启动清理完成");
        Ok::<_, eyre::Report>(())
    })
    .await??;
    Ok(())
}

async fn run_daily_maintenance(state: ServerState) -> eyre::Result<()> {
    // 审计和导出记录属于元数据，量很小，直接在异步线程里清理即可。
    let pruned_audit = state.db.prune_audit_events(30).unwrap_or(0);
    let pruned_exports = state.db.prune_export_tasks(30).unwrap_or(0);
    let pruned_tasks = state.db.prune_terminal_download_tasks(7).unwrap_or(0);
    let paths = state.paths.clone();
    let config = state.app.config_ref().read().clone();
    let active = active_temp_dirs(&state)?;
    let retention = Duration::from_secs(config.orphan_temp_retention_hours.max(1) * 3600);
    let log_days = config.log_retention_days;
    let export_days = config.export_retention_days;
    let zip_ttl = Duration::from_secs(config.download_temp_zip_ttl_minutes.max(1) * 60);
    let reader_cache_dir = paths.data_dir.join(crate::reader::READER_CACHE_DIR);
    let reader_cache_ttl = Duration::from_secs(config.reader_image_cache_ttl_hours.max(1) * 3600);
    let reader_cache_max_bytes = config.reader_image_cache_max_mb.saturating_mul(1024 * 1024);

    tokio::task::spawn_blocking(move || {
        let orphan = cleanup_orphan_temp_dirs(&paths.download_dir, &active, retention)?;
        let zips = cleanup_old_files(&paths.temp_dir.join("downloads"), zip_ttl, Some("zip"))?
            + cleanup_old_files(&paths.temp_dir, zip_ttl, Some("zip"))?
            + cleanup_old_backups(&paths.temp_dir, Duration::from_secs(3600))?;
        let exports = if export_days > 0 {
            cleanup_old_files(
                &paths.export_dir,
                Duration::from_secs(export_days * 86_400),
                None,
            )?
        } else {
            0
        };
        let logs = logger::prune_file_logs(&paths.logs_dir, log_days).unwrap_or(0);
        let reader_cache = crate::reader::cleanup_reader_image_cache(
            &reader_cache_dir,
            reader_cache_ttl,
            reader_cache_max_bytes,
        )?;
        info!(
            orphan,
            zips,
            exports,
            logs,
            reader_cache_expired = reader_cache.expired,
            reader_cache_oversize = reader_cache.oversize,
            reader_cache_temporary = reader_cache.temporary,
            reader_cache_freed_bytes = reader_cache.freed_bytes,
            pruned_audit,
            pruned_exports,
            pruned_tasks,
            "日常维护完成"
        );
        Ok::<_, eyre::Report>(())
    })
    .await??;
    Ok(())
}

fn active_temp_dirs(state: &ServerState) -> eyre::Result<HashSet<PathBuf>> {
    let Some(store) = state.app.task_store() else {
        return Ok(HashSet::new());
    };
    let mut active = HashSet::new();
    for TaskRecord {
        state,
        chapter_info,
        ..
    } in store.load_tasks()?
    {
        if matches!(
            state,
            DownloadTaskState::Pending | DownloadTaskState::Downloading | DownloadTaskState::Paused
        ) {
            if let Ok(path) = chapter_info.get_temp_download_dir() {
                active.insert(path);
            }
        }
    }
    Ok(active)
}

/// 恢复章节替换中途崩溃留下的备份目录。
///
/// `rename_temp_download_dir` 会先把旧章节目录改名为 `.<章节名>.replacing-<uuid>`，
/// 再把新目录改名为正式名称。如果进程在两次 rename 之间退出，就会留下备份目录：
/// 正式目录不存在时把备份改回去，正式目录已存在时删除旧备份。
fn recover_chapter_backups(root: &Path) -> eyre::Result<(usize, usize)> {
    if !root.exists() {
        return Ok((0, 0));
    }

    let mut recovered = 0;
    let mut discarded = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() || !file_type.is_dir() {
                continue;
            }

            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Some((prefix, _)) = name.rsplit_once(".replacing-") else {
                // 不进入下载中的临时目录，避免把其中的文件误当成章节备份。
                if !name.starts_with(".下载中-") {
                    stack.push(path);
                }
                continue;
            };
            if !prefix.starts_with('.') || prefix.len() <= 1 {
                stack.push(path);
                continue;
            }

            let original = path.with_file_name(&prefix[1..]);
            if original.is_dir() {
                // 新目录已经替换成功，旧备份可以直接删除。
                if std::fs::remove_dir_all(&path).is_ok() {
                    discarded += 1;
                }
            } else if !original.exists() {
                // 新目录尚未替换，恢复旧章节目录。
                if std::fs::rename(&path, &original).is_ok() {
                    recovered += 1;
                } else {
                    warn!(backup = %path.display(), "恢复章节目录备份失败");
                }
            } else {
                warn!(
                    backup = %path.display(),
                    original = %original.display(),
                    "章节目录备份与正式路径冲突，已保留备份"
                );
            }
        }
    }
    Ok((recovered, discarded))
}

fn cleanup_part_files(download_dir: &Path, temp_dir: &Path) -> eyre::Result<usize> {
    let mut removed = 0;
    for root in [download_dir, temp_dir] {
        if !root.exists() {
            continue;
        }
        removed += walk_files(root, &mut |path| {
            let is_part = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("part"));
            // 原子写入先写隐藏临时文件 `.{name}.tmp-{pid}-{seq}`；
            // 进程在 rename 前崩溃时，这些文件也要在启动清理中删除。
            let is_atomic_temp = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with('.') && name.contains(".tmp-"));
            if is_part || is_atomic_temp {
                let _ = std::fs::remove_file(path);
                return true;
            }
            false
        })?;
    }
    Ok(removed)
}

fn cleanup_zero_byte_images(download_dir: &Path) -> eyre::Result<usize> {
    if !download_dir.exists() {
        return Ok(0);
    }
    walk_files(download_dir, &mut |path| {
        if path.is_img() && path.metadata().is_ok_and(|metadata| metadata.len() == 0) {
            let _ = std::fs::remove_file(path);
            return true;
        }
        false
    })
}

fn cleanup_orphan_temp_dirs(
    download_dir: &Path,
    active: &HashSet<PathBuf>,
    retention: Duration,
) -> eyre::Result<usize> {
    if !download_dir.exists() {
        return Ok(0);
    }
    let cutoff = SystemTime::now()
        .checked_sub(retention)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut removed = 0;
    for dir in find_temp_dirs(download_dir)? {
        if active.contains(&dir) {
            continue;
        }
        let modified = dir
            .metadata()
            .and_then(|metadata| metadata.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if modified < cutoff && std::fs::remove_dir_all(&dir).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

fn find_temp_dirs(root: &Path) -> eyre::Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            // 必须先看 dirent 自身类型；metadata() 会跟随符号链接。
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_dir() {
                continue;
            }
            let name = entry.file_name();
            if name.to_string_lossy().starts_with(".下载中-") {
                dirs.push(path);
                continue;
            }
            stack.push(path);
        }
    }
    Ok(dirs)
}

/// 清理异常退出后遗留的数据库备份文件（正常下载会在 10 分钟后自行删除）。
fn cleanup_old_backups(root: &Path, retention: Duration) -> eyre::Result<usize> {
    if !root.exists() {
        return Ok(0);
    }
    let cutoff = SystemTime::now()
        .checked_sub(retention)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    walk_files(root, &mut |path| {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        if !name.starts_with("jmcomic-backup-") || !name.ends_with(".db") {
            return false;
        }
        let Some(metadata) = path.metadata().ok() else {
            return false;
        };
        metadata.is_file()
            && metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH) < cutoff
            && std::fs::remove_file(path).is_ok()
    })
}

fn cleanup_old_files(
    root: &Path,
    retention: Duration,
    extension: Option<&str>,
) -> eyre::Result<usize> {
    if !root.exists() {
        return Ok(0);
    }
    let cutoff = SystemTime::now()
        .checked_sub(retention)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    walk_files(root, &mut |path| {
        let Some(metadata) = path.metadata().ok() else {
            return false;
        };
        if !metadata.is_file() {
            return false;
        }
        if let Some(extension) = extension {
            if !path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
            {
                return false;
            }
        }
        if metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH) >= cutoff {
            return false;
        }
        std::fs::remove_file(path).is_ok()
    })
}

fn walk_files(root: &Path, action: &mut impl FnMut(&Path) -> bool) -> eyre::Result<usize> {
    let mut removed = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            // 不跟随符号链接，避免清理任务越界删除。
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.is_dir() {
                stack.push(path);
            } else if action(&path) {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("jm-maintenance-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn restores_chapter_backup_when_original_is_missing() {
        let root = temp_root();
        let original = root.join("第1话");
        let backup = root.join(".第1话.replacing-test");
        std::fs::create_dir_all(&backup).unwrap();
        std::fs::write(backup.join("0001.webp"), b"old").unwrap();

        let (recovered, discarded) = recover_chapter_backups(&root).unwrap();

        assert_eq!((recovered, discarded), (1, 0));
        assert!(!backup.exists());
        assert_eq!(std::fs::read(original.join("0001.webp")).unwrap(), b"old");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn removes_atomic_temp_files_at_startup() {
        let root = temp_root();
        let part = root.join("0001.webp.part");
        let atomic = root.join(".cover.jpg.tmp-123-0");
        let normal = root.join("cover.jpg");
        std::fs::write(&part, b"part").unwrap();
        std::fs::write(&atomic, b"tmp").unwrap();
        std::fs::write(&normal, b"ok").unwrap();

        let removed = cleanup_part_files(&root, &root).unwrap();

        assert_eq!(removed, 2);
        assert!(!part.exists());
        assert!(!atomic.exists());
        assert!(normal.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn discards_backup_when_replacement_already_succeeded() {
        let root = temp_root();
        let original = root.join("第1话");
        let backup = root.join(".第1话.replacing-test");
        std::fs::create_dir_all(&original).unwrap();
        std::fs::create_dir_all(&backup).unwrap();
        std::fs::write(original.join("0001.webp"), b"new").unwrap();
        std::fs::write(backup.join("0001.webp"), b"old").unwrap();

        let (recovered, discarded) = recover_chapter_backups(&root).unwrap();

        assert_eq!((recovered, discarded), (0, 1));
        assert!(!backup.exists());
        assert_eq!(std::fs::read(original.join("0001.webp")).unwrap(), b"new");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
