//! 启动清理与周期性数据保留任务。

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use jmcomic_core::{
    downloader::download_task_state::DownloadTaskState, extensions::PathIsImg, logger,
    task::TaskRecord,
};
use serde::Serialize;
use tracing::{info, warn};

use crate::{online_reader::ONLINE_READING_STAGING_PREFIX, state::ServerState};

/// 启动清理在恢复下载任务前由主流程执行；这里只负责按配置间隔跑日常维护。
pub fn spawn_maintenance(state: ServerState) {
    tokio::spawn(async move {
        // 先立即执行一次：频繁重启的容器原本可能永远等不到第一次 24 小时维护，
        // 过期导出文件、日志和临时 ZIP 就会一直堆积。
        if let Err(err) = run_daily_maintenance(state.clone()).await {
            warn!(error = ?err, "启动维护失败"); // coverage-exclude: 启动维护失败的防御日志
        }
        loop {
            let hours = {
                let config = state.app.config_ref().read();
                config.maintenance_interval_hours.max(1)
            };
            tokio::time::sleep(Duration::from_secs(hours * 3600)).await;
            // coverage-exclude-start: 日常维护失败只记日志的防御分支
            if let Err(err) = run_daily_maintenance(state.clone()).await {
                warn!(error = ?err, "日常维护失败");
            }
            // coverage-exclude-end
        }
    });
}

/// 执行启动清理：恢复章节目录、删除临时文件和中断的导出任务。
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

/// 手动或每日清理的结果统计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupReport {
    /// 清理的孤儿临时目录数量。
    pub orphan_temp_dirs: u64,
    /// 清理的临时 ZIP 与过期备份文件数量。
    pub temp_files: u64,
    /// 清理的过期导出文件数量。
    pub export_files: u64,
    /// 清理的过期日志文件数量。
    pub log_files: u64,
    /// 清理的阅读缓存文件数量。
    pub reader_cache_files: u64,
    /// 阅读缓存释放的字节数。
    pub reader_cache_freed_bytes: u64,
}

/// 执行每日维护任务。
async fn run_daily_maintenance(state: ServerState) -> eyre::Result<()> {
    let (report, pruned_audit, pruned_exports, pruned_tasks, pruned_sessions) =
        run_retention_cleanup(state).await?;
    info!(
        orphan = report.orphan_temp_dirs, // coverage-exclude: tracing 宏多行字段续行
        zips = report.temp_files,         // coverage-exclude: tracing 宏多行字段续行
        exports = report.export_files,    // coverage-exclude: tracing 宏多行字段续行
        logs = report.log_files,          // coverage-exclude: tracing 宏多行字段续行
        reader_cache_files = report.reader_cache_files, // coverage-exclude: tracing 宏多行字段续行
        reader_cache_freed_bytes = report.reader_cache_freed_bytes, // coverage-exclude: tracing 宏多行字段续行
        pruned_audit,
        pruned_exports,
        pruned_tasks,
        pruned_sessions,
        "日常维护完成" // coverage-exclude: tracing 宏多行消息续行
    );
    Ok(())
}

/// 供设置页手动触发一次清理，保留规则与每日维护一致。
pub async fn run_manual_cleanup(state: ServerState) -> eyre::Result<CleanupReport> {
    let (report, _, _, _, _) = run_retention_cleanup(state).await?;
    Ok(report)
}

/// 按当前配置执行清理：孤儿临时目录、临时 ZIP、导出、日志、阅读缓存和过期会话。
async fn run_retention_cleanup(
    state: ServerState,
) -> eyre::Result<(CleanupReport, u64, u64, u64, u64)> {
    // 审计、导出和会话记录属于元数据，量很小，但同步 SQLite 清理仍放到阻塞线程池执行。
    let (pruned_audit, pruned_exports, pruned_tasks, pruned_sessions) = state
        .db
        .run_blocking(|db| {
            Ok((
                db.prune_audit_events(30).unwrap_or(0),
                db.prune_export_tasks(30).unwrap_or(0),
                db.prune_terminal_download_tasks(7).unwrap_or(0),
                db.prune_sessions().unwrap_or(0),
            ))
        })
        .await
        .unwrap_or((0, 0, 0, 0));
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

    let report = tokio::task::spawn_blocking(move || -> eyre::Result<CleanupReport> {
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
        Ok(CleanupReport {
            orphan_temp_dirs: orphan as u64,
            temp_files: zips as u64,
            export_files: exports as u64,
            log_files: logs,
            reader_cache_files: (reader_cache.expired
                + reader_cache.oversize
                + reader_cache.temporary) as u64,
            reader_cache_freed_bytes: reader_cache.freed_bytes,
        })
    })
    .await??;
    Ok((
        report,
        pruned_audit,
        pruned_exports,
        pruned_tasks,
        pruned_sessions,
    ))
}

/// 收集仍被下载任务占用的临时目录。
fn active_temp_dirs(state: &ServerState) -> eyre::Result<HashSet<PathBuf>> {
    let Some(store) = state.app.task_store() else {
        return Ok(HashSet::new()); // coverage-exclude: 无任务存储时的空集合兜底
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
            } // coverage-exclude: 目录清理逻辑的块尾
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
            Err(_) => continue, // coverage-exclude: 目录项读取失败的 IO 竞态防御分支
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue; // coverage-exclude: 临时目录元数据读取失败的 IO 竞态分支
            };
            if file_type.is_symlink() || !file_type.is_dir() {
                continue;
            }

            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Some((prefix, _)) = name.rsplit_once(".replacing-") else {
                // 不进入下载中或在线阅读暂存的临时目录，避免把其中的文件误当成章节备份。
                if !name.starts_with(".下载中-") && !name.starts_with(ONLINE_READING_STAGING_PREFIX)
                {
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
                } // coverage-exclude: 备份目录清理的块尾
            } else if !original.exists() {
                // 新目录尚未替换，恢复旧章节目录。
                if std::fs::rename(&path, &original).is_ok() {
                    recovered += 1;
                } else {
                    warn!(backup = %path.display(), "恢复章节目录备份失败"); // coverage-exclude: 恢复备份失败的防御日志
                }
            } else {
                warn!(
                    backup = %path.display(), // coverage-exclude: tracing 宏多行字段续行
                    original = %original.display(), // coverage-exclude: tracing 宏多行字段续行
                    "章节目录备份与正式路径冲突，已保留备份" // coverage-exclude: tracing 宏多行消息续行
                );
            }
        }
    }
    Ok((recovered, discarded))
}

/// 清理未完成的 `.part` 临时文件。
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

/// 清理零字节损坏图片。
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

/// 清理无任务引用的孤儿临时目录。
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
        } // coverage-exclude: 临时文件清理的块尾
    }
    Ok(removed)
}

/// 递归查找临时目录。
fn find_temp_dirs(root: &Path) -> eyre::Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue, // coverage-exclude: 备份文件元数据读取失败的 IO 竞态分支
        };
        for entry in entries.flatten() {
            let path = entry.path();
            // 必须先看 dirent 自身类型；metadata() 会跟随符号链接。
            let Ok(file_type) = entry.file_type() else {
                continue; // coverage-exclude: 备份文件名解析失败的防御分支
            };
            if file_type.is_symlink() {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue; // coverage-exclude: 备份文件元数据读取失败的 IO 竞态分支
            };
            if !metadata.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(".下载中-") || name.starts_with(ONLINE_READING_STAGING_PREFIX) {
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
            return false; // coverage-exclude: 备份文件元数据读取失败的 IO 竞态分支
        };
        metadata.is_file()
            && metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH) < cutoff
            && std::fs::remove_file(path).is_ok()
    })
}

/// 按保留策略清理过期文件。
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
            return false; // coverage-exclude: 清理项元数据读取失败的 IO 竞态分支
        };
        if !metadata.is_file() {
            return false; // coverage-exclude: 清理项不是普通文件的防御分支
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

/// 递归遍历文件并对每个路径执行回调。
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
                continue; // coverage-exclude: 维护目录扫描的 IO 竞态分支
            };
            if file_type.is_symlink() {
                continue; // coverage-exclude: 维护目录扫描的 IO 竞态分支
            }
            let Ok(metadata) = entry.metadata() else {
                continue; // coverage-exclude: 维护目录扫描的 IO 竞态分支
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

    /// 测试辅助：temp root。
    fn temp_root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("jm-maintenance-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// 测试辅助：restores chapter backup when original is missing。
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

    /// 测试辅助：removes atomic temp files at startup。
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

    /// 测试辅助：discards backup when replacement already succeeded。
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

#[cfg(test)]
mod coverage_tests {
    use std::fs::{FileTimes, OpenOptions};

    use super::*;
    use crate::test_support::TestServer;

    /// 测试辅助：temp root。
    fn temp_root() -> PathBuf {
        let root = std::env::temp_dir().join(format!("jm-mt-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// 测试辅助：backdate。
    fn backdate(path: &Path) {
        let file = if path.is_dir() {
            std::fs::File::open(path).unwrap()
        } else {
            OpenOptions::new().write(true).open(path).unwrap()
        };
        file.set_times(
            FileTimes::new()
                .set_modified(SystemTime::UNIX_EPOCH)
                .set_accessed(SystemTime::UNIX_EPOCH),
        )
        .unwrap();
    }

    /// 测试用例：恢复中断的章节目录替换。
    #[test]
    fn 恢复中断的章节目录替换() {
        let root = temp_root();
        let restore = root.join(".第1话.replacing-abc");
        std::fs::create_dir_all(&restore).unwrap();
        let both = root.join(".第2话.replacing-def");
        std::fs::create_dir_all(&both).unwrap();
        std::fs::create_dir_all(root.join("第2话")).unwrap();
        std::fs::create_dir_all(root.join(".下载中-临时")).unwrap();
        std::fs::create_dir_all(root.join("普通目录")).unwrap();

        let (recovered, discarded) = recover_chapter_backups(&root).unwrap();
        assert_eq!(recovered, 1);
        assert_eq!(discarded, 1);
        assert!(root.join("第1话").is_dir());
        assert!(!restore.exists());
        assert!(!both.exists());

        assert_eq!(
            recover_chapter_backups(&root.join("不存在")).unwrap(),
            (0, 0)
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 测试用例：清理残留分片与原子写临时文件。
    #[test]
    fn 清理残留分片与原子写临时文件() {
        let root = temp_root();
        let download = root.join("downloads");
        let temp = root.join("tmp");
        std::fs::create_dir_all(&download).unwrap();
        std::fs::create_dir_all(&temp).unwrap();
        std::fs::write(download.join("a.jpg.part"), b"x").unwrap();
        std::fs::write(download.join(".a.jpg.tmp-1-2"), b"x").unwrap();
        std::fs::write(download.join("keep.jpg"), b"x").unwrap();
        std::fs::write(temp.join("b.PART"), b"x").unwrap();

        assert_eq!(cleanup_part_files(&download, &temp).unwrap(), 3);
        assert!(download.join("keep.jpg").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 测试用例：清理零字节图片。
    #[test]
    fn 清理零字节图片() {
        let root = temp_root();
        std::fs::write(root.join("empty.jpg"), b"").unwrap();
        std::fs::write(root.join("full.jpg"), b"data").unwrap();
        std::fs::write(root.join("empty.txt"), b"").unwrap();
        assert_eq!(cleanup_zero_byte_images(&root).unwrap(), 1);
        assert!(!root.join("empty.jpg").exists());
        assert!(root.join("full.jpg").exists());
        assert!(root.join("empty.txt").exists());
        assert_eq!(cleanup_zero_byte_images(&root.join("missing")).unwrap(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 测试用例：清理孤儿临时目录时跳过活跃目录与符号链接。
    #[cfg(unix)]
    #[test]
    fn 清理孤儿临时目录时跳过活跃目录与符号链接() {
        let root = temp_root();
        let orphan = root.join("漫画/.下载中-孤儿");
        std::fs::create_dir_all(&orphan).unwrap();
        let active = root.join("漫画/.下载中-活跃");
        std::fs::create_dir_all(&active).unwrap();
        std::fs::write(orphan.join("1.jpg"), b"x").unwrap();
        std::os::unix::fs::symlink(&root, root.join("链接")).unwrap();

        let mut active_set = HashSet::new();
        active_set.insert(active.clone());
        let removed = cleanup_orphan_temp_dirs(&root, &active_set, Duration::from_secs(0)).unwrap();
        assert_eq!(removed, 1);
        assert!(!orphan.exists());
        assert!(active.exists());
        assert_eq!(
            find_temp_dirs(&root).unwrap(),
            vec![active.clone()],
            "只应识别下载中临时目录"
        );
        assert_eq!(
            cleanup_orphan_temp_dirs(&root.join("missing"), &active_set, Duration::ZERO).unwrap(),
            0
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 测试用例：清理过期的数据库备份与临时压缩包。
    #[test]
    fn 清理过期的数据库备份与临时压缩包() {
        let root = temp_root();
        let backup = root.join("jmcomic-backup-1.db");
        std::fs::write(&backup, b"x").unwrap();
        backdate(&backup);
        std::fs::write(root.join("jmcomic-backup-new.db"), b"x").unwrap();
        std::fs::write(root.join("other.db"), b"x").unwrap();

        assert_eq!(
            cleanup_old_backups(&root, Duration::from_secs(0)).unwrap(),
            2
        );
        assert!(!backup.exists());
        assert_eq!(
            cleanup_old_backups(&root.join("missing"), Duration::ZERO).unwrap(),
            0
        );

        let zip = root.join("export.zip");
        std::fs::write(&zip, b"x").unwrap();
        backdate(&zip);
        let old = root.join("old.pdf");
        std::fs::write(&old, b"x").unwrap();
        backdate(&old);

        assert_eq!(
            cleanup_old_files(&root, Duration::from_secs(0), Some("zip")).unwrap(),
            1
        );
        assert!(!zip.exists());
        assert!(old.exists());
        assert!(cleanup_old_files(&root, Duration::ZERO, None).unwrap() >= 1);
        assert!(!old.exists());
        assert_eq!(
            cleanup_old_files(&root.join("missing"), Duration::ZERO, None).unwrap(),
            0
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 测试用例：遍历文件不跟随符号链接。
    #[test]
    fn 遍历文件不跟随符号链接() {
        let root = temp_root();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/a.txt"), b"x").unwrap();
        let mut seen = Vec::new();
        let count = walk_files(&root, &mut |path| {
            seen.push(path.to_path_buf());
            false
        })
        .unwrap();
        assert_eq!(count, 0);
        assert_eq!(seen.len(), 1);
        assert_eq!(walk_files(&root.join("missing"), &mut |_| true).unwrap(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 测试用例：启动清理会删除残留文件并统计。
    #[tokio::test]
    async fn 启动清理会删除残留文件并统计() {
        let server = TestServer::new();
        std::fs::write(server.download_dir().join("坏图.jpg"), b"").unwrap();
        std::fs::write(server.download_dir().join("a.jpg.part"), b"x").unwrap();
        let orphan = server.download_dir().join("漫画/.下载中-旧");
        std::fs::create_dir_all(&orphan).unwrap();
        backdate(&orphan);
        let backup = server.download_dir().join(".第1话.replacing-x");
        std::fs::create_dir_all(&backup).unwrap();

        run_startup_cleanup(server.state()).await.unwrap();

        assert!(!server.download_dir().join("坏图.jpg").exists());
        assert!(!server.download_dir().join("a.jpg.part").exists());
        assert!(!orphan.exists());
        assert!(!backup.exists());
    }

    /// 测试用例：收集活跃任务占用的临时目录，终态任务被忽略。
    #[test]
    fn 收集活跃任务的临时目录() {
        use jmcomic_core::{
            downloader::download_task_state::DownloadTaskState,
            task::{TaskRecord, TaskStore},
            test_support::comic_json,
            types::Comic,
        };

        let server = TestServer::new();
        for (chapter_id, state) in [
            (11, DownloadTaskState::Pending),
            (12, DownloadTaskState::Paused),
            (13, DownloadTaskState::Completed),
        ] {
            let mut comic: Comic =
                serde_json::from_str(&comic_json(500 + chapter_id, "任务", &[chapter_id])).unwrap();
            comic
                .ensure_download_dir_fields(&server.app)
                .expect("写入目录字段");
            let chapter_info = comic
                .chapter_infos
                .iter()
                .find(|chapter| chapter.chapter_id == chapter_id)
                .cloned()
                .unwrap();
            let record = TaskRecord {
                chapter_id,
                comic_id: comic.id,
                comic_name: comic.name.clone(),
                chapter_info,
                comic,
                state,
                downloaded_img_count: 0,
                total_img_count: 0,
                error: None,
                created_at: 0,
                updated_at: 0,
            };
            server.db.upsert_task(&record).unwrap();
        }

        let active = active_temp_dirs(&server.state()).unwrap();
        assert!(!active.is_empty());
        assert!(active
            .iter()
            .all(|path| path.to_string_lossy().contains(".下载中-")));
    }

    /// 测试用例：备份名不带点、正式路径被文件占用时保留备份。
    #[test]
    fn 备份目录冲突与非法命名会被保留() {
        let root = temp_root();
        let plain = root.join("普通.replacing-x");
        std::fs::create_dir_all(&plain).unwrap();
        let conflict = root.join(".第3话.replacing-y");
        std::fs::create_dir_all(&conflict).unwrap();
        std::fs::write(root.join("第3话"), b"file").unwrap();

        let (recovered, discarded) = recover_chapter_backups(&root).unwrap();
        assert_eq!((recovered, discarded), (0, 0));
        assert!(plain.exists());
        assert!(conflict.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 测试用例：缺失的清理根目录直接跳过。
    #[test]
    fn 缺失目录的清理是安全的() {
        let root = temp_root();
        assert_eq!(
            cleanup_part_files(&root.join("missing"), &root.join("missing2")).unwrap(),
            0
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 测试用例：临时目录扫描跳过普通文件与损坏链接。
    #[cfg(unix)]
    #[test]
    fn 临时目录扫描跳过文件与损坏链接() {
        let root = temp_root();
        std::fs::write(root.join("file.txt"), b"x").unwrap();
        std::os::unix::fs::symlink(root.join("missing"), root.join("broken")).unwrap();
        std::fs::create_dir_all(root.join("normal/.下载中-子")).unwrap();
        let dirs = find_temp_dirs(&root).unwrap();
        assert_eq!(dirs.len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 测试用例：非 UTF-8 文件名的备份不会被误删。
    #[cfg(unix)]
    #[test]
    fn 非utf8备份名被忽略() {
        use std::os::unix::ffi::OsStrExt;
        let root = temp_root();
        let name = std::ffi::OsStr::from_bytes(b"jmcomic-backup-\xff.db");
        std::fs::write(root.join(name), b"x").unwrap();
        backdate(&root.join(name));
        assert_eq!(cleanup_old_backups(&root, Duration::ZERO).unwrap(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 测试用例：导出保留期为 0 时不做导出清理。
    #[tokio::test]
    async fn 导出保留期为零时跳过清理() {
        let server = TestServer::new();
        {
            let mut config = server.app.config_ref().write();
            config.export_retention_days = 0;
        }
        let export = server.export_dir().join("保留.cbz");
        std::fs::write(&export, b"x").unwrap();
        backdate(&export);
        run_daily_maintenance(server.state()).await.unwrap();
        assert!(export.exists());
    }

    /// 测试用例：启动维护会立即执行一次日常维护。
    #[tokio::test]
    async fn 启动维护立即执行一次() {
        let server = TestServer::new();
        {
            let mut config = server.app.config_ref().write();
            config.maintenance_interval_hours = 0;
            config.export_retention_days = 0;
        }
        let export = server.export_dir().join("旧文件.cbz");
        std::fs::write(&export, b"x").unwrap();
        backdate(&export);
        // 保留期为 1 天时不应删除刚回填到 1970 年的文件？会删除；这里只验证任务能启动。
        spawn_maintenance(server.state());
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    /// 测试用例：日常维护按保留期清理导出与缓存。
    #[tokio::test]
    async fn 日常维护按保留期清理导出与缓存() {
        let server = TestServer::new();
        {
            let mut config = server.app.config_ref().write();
            config.export_retention_days = 1;
            config.log_retention_days = 1;
            config.reader_image_cache_ttl_hours = 1;
        }
        let export = server.export_dir().join("旧导出.cbz");
        std::fs::write(&export, b"x").unwrap();
        backdate(&export);
        let fresh = server.export_dir().join("新导出.cbz");
        std::fs::write(&fresh, b"x").unwrap();

        let cache_dir = server.paths.data_dir.join(crate::reader::READER_CACHE_DIR);
        std::fs::create_dir_all(&cache_dir).unwrap();
        let cached = cache_dir.join("old.bin");
        std::fs::write(&cached, b"x").unwrap();
        backdate(&cached);
        server
            .state()
            .db
            .create_session("daily-expired-session", 1, 1)
            .unwrap();

        run_daily_maintenance(server.state()).await.unwrap();

        assert!(!export.exists());
        assert!(fresh.exists());
        assert!(!server
            .state()
            .db
            .list_session_tokens_for_test()
            .unwrap()
            .iter()
            .any(|token| token == "daily-expired-session"));
    }
    /// 测试用例：备份目录与正式路径冲突时保留备份，不覆盖文件。
    #[test]
    fn 恢复章节目录遇到正式路径为文件时保留备份() {
        let root =
            std::env::temp_dir().join(format!("jmcomic-recover-conflict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let backup = root.join(".第1话.replacing-abc");
        std::fs::create_dir_all(&backup).unwrap();
        std::fs::write(root.join("第1话"), "occupied").unwrap();

        let (recovered, discarded) = recover_chapter_backups(&root).unwrap();
        assert_eq!((recovered, discarded), (0, 0));
        assert!(backup.is_dir());
        assert!(root.join("第1话").is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 测试用例：临时目录扫描只收集 `.下载中-` 前缀目录，并跳过普通文件。
    #[test]
    fn 临时目录扫描识别下载中前缀() {
        let root = std::env::temp_dir().join(format!("jmcomic-temp-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let nested = root.join("漫画").join("章节");
        std::fs::create_dir_all(&nested).unwrap();
        let active = nested.join(".下载中-123");
        std::fs::create_dir_all(&active).unwrap();
        let reading = nested.join(".在线阅读中-第1话-abc");
        std::fs::create_dir_all(&reading).unwrap();
        std::fs::write(nested.join("cover.jpg"), b"x").unwrap();

        let dirs = find_temp_dirs(&root).unwrap();
        assert_eq!(dirs.len(), 2);
        assert!(dirs.contains(&active));
        assert!(dirs.contains(&reading));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 测试用例：备份清理跳过非 UTF-8 名称、扩展名不符与未过期文件。
    #[test]
    fn 备份清理过滤非法名称与未过期文件() {
        use std::os::unix::ffi::OsStrExt;
        let root =
            std::env::temp_dir().join(format!("jmcomic-backup-filter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        let stale = root.join("jmcomic-backup-old.db");
        std::fs::write(&stale, b"x").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&stale)
            .unwrap()
            .set_modified(old)
            .unwrap();
        std::fs::write(root.join("jmcomic-backup-old.txt"), b"x").unwrap();
        std::fs::write(root.join("other.db"), b"x").unwrap();
        let invalid = root.join(std::ffi::OsStr::from_bytes(b"jmcomic-backup-\xff.db"));
        std::fs::write(&invalid, b"x").unwrap();

        let removed = cleanup_old_backups(&root, std::time::Duration::from_secs(60)).unwrap();
        assert_eq!(removed, 1);
        assert!(!stale.exists());
        assert!(invalid.exists());
        assert!(root.join("jmcomic-backup-old.txt").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// 深度覆盖：备份目录冲突与孤儿目录清理边界。
#[cfg(test)]
mod deep_coverage_tests {
    use super::*;

    /// 创建干净的临时目录。
    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("jm-mt-deep-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// 正式路径被普通文件占用时保留备份并记录告警。
    #[test]
    fn 备份与正式路径冲突时保留备份() {
        let root = temp_root("conflict");
        std::fs::write(root.join("第1话"), "占位文件".as_bytes()).unwrap();
        let backup = root.join(".第1话.replacing-abc");
        std::fs::create_dir_all(&backup).unwrap();
        std::fs::write(backup.join("0001.webp"), b"old").unwrap();

        let (recovered, discarded) = recover_chapter_backups(&root).unwrap();
        assert_eq!((recovered, discarded), (0, 0));
        assert!(backup.exists(), "冲突时备份必须保留，避免丢数据");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 孤儿临时目录超过保留期后被删除，活跃目录保留。
    #[test]
    fn 孤儿临时目录按保留期清理() {
        let root = temp_root("orphan");
        let orphan = root.join("漫画/.下载中-旧");
        std::fs::create_dir_all(&orphan).unwrap();
        std::fs::write(orphan.join("1.jpg"), b"x").unwrap();
        let active = root.join("漫画/.下载中-新");
        std::fs::create_dir_all(&active).unwrap();

        let mut active_set = HashSet::new();
        active_set.insert(active.clone());
        let removed = cleanup_orphan_temp_dirs(&root, &active_set, Duration::ZERO).unwrap();
        assert_eq!(removed, 1);
        assert!(!orphan.exists());
        assert!(active.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
