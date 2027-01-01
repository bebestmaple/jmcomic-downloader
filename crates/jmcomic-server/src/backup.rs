//! 完整备份归档的生成、校验与恢复。
//!
//! 归档格式是一个 ZIP，包含 `manifest.json`、`db/jmcomic.db` 与可选的 `secrets/jm.key`。
//! 新格式（v2）在清单中记录每个文件的字节数与 SHA-256，`restore-backup` 会校验后再原子替换，
//! 避免损坏、被篡改或路径异常的归档破坏现有数据；同时兼容旧版 v1 清单（无校验信息）。

use std::{
    collections::HashSet,
    fs::File,
    io::{BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
};

use eyre::{eyre, WrapErr};
use jmcomic_core::paths::AppPaths;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::{info, warn};

/// 当前生成的备份清单格式版本。
pub const BACKUP_FORMAT_VERSION: u32 = 2;
/// 归档内备份清单文件名。
pub const MANIFEST_ENTRY: &str = "manifest.json";
/// 归档内数据库条目路径。
pub const DATABASE_ENTRY: &str = "db/jmcomic.db";
/// 归档内加密密钥条目路径。
pub const SECRET_KEY_ENTRY: &str = "secrets/jm.key";
/// SQLite 数据库文件固定 16 字节魔数。
const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";
/// 清单文件大小上限，防止异常归档在低配设备上占满内存。
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
/// 流式读写缓冲区大小。
const COPY_BUFFER_SIZE: usize = 64 * 1024;

/// 备份清单中的单个文件条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupFileEntry {
    /// 归档内相对路径。
    pub path: String,
    /// 未压缩字节数。
    pub size_bytes: u64,
    /// 小写十六进制 SHA-256 摘要。
    pub sha256: String,
}

/// 完整备份归档的清单信息，写入 ZIP 根目录的 `manifest.json`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    /// 归档格式版本，当前为 2。
    pub format_version: u32,
    /// 备份生成时间（RFC 3339）。
    pub created_at: String,
    /// 生成备份的应用版本。
    pub app_version: String,
    /// 归档内包含的文件列表（含大小与 SHA-256）。
    pub files: Vec<BackupFileEntry>,
    /// 是否包含 `secrets/jm.key` 密钥文件。
    pub includes_secret_key: bool,
    /// 恢复说明。
    pub restore_hint: String,
}

/// 数据目录下自动备份与恢复前快照的固定子目录名。
pub const BACKUPS_DIR_NAME: &str = "backups";
/// 自动备份文件名前缀。
pub const AUTO_BACKUP_PREFIX: &str = "auto-backup-";
/// 恢复前快照文件名前缀。
pub const PRE_RESTORE_PREFIX: &str = "pre-restore-";
/// 恢复前自动快照最多保留的份数。
const RESTORE_SNAPSHOT_KEEP: usize = 5;
/// 自动备份最近成功时间在 `app_state` 中的键名。
const AUTO_BACKUP_STATE_KEY: &str = "auto_backup_last_success_at";
/// 自动备份失败审计的节流时间键名。
const AUTO_BACKUP_FAIL_AUDIT_KEY: &str = "auto_backup_last_failed_audit_at";

/// 返回备份归档目录：`<data_dir>/backups`。
pub fn backups_dir(paths: &AppPaths) -> PathBuf {
    paths.data_dir.join(BACKUPS_DIR_NAME)
}

/// 一次恢复操作的结果摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreSummary {
    /// 归档清单的格式版本。
    pub format_version: u32,
    /// 恢复后的数据库字节数。
    pub database_bytes: u64,
    /// 是否从归档恢复了加密密钥文件。
    pub restored_secret_key: bool,
    /// 是否为不含校验信息的旧版 v1 备份。
    pub legacy_without_checksums: bool,
    /// 恢复前自动保存的当前数据快照路径；未生成时为 `None`。
    pub pre_restore_snapshot: Option<PathBuf>,
}

/// 旧版 v1 清单结构：`files` 只有路径字符串，没有校验信息。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyManifest {
    /// 归档格式版本。
    format_version: u32,
    /// 文件路径列表。
    #[serde(default)]
    files: Vec<String>,
}

/// 解析后的清单条目：新版带校验信息，旧版只有路径。
enum ParsedFile {
    /// 新版 v2 条目，必须校验大小与 SHA-256。
    Verified(BackupFileEntry),
    /// 旧版 v1 条目，仅做路径检查。
    Legacy(String),
}

/// 解析后的备份清单。
struct ParsedManifest {
    /// 清单格式版本。
    format_version: u32,
    /// 清单声明的加密密钥包含标记；旧版可能缺失该字段。
    declared_secret_key: Option<bool>,
    /// 文件条目。
    files: Vec<ParsedFile>,
}

/// 临时解压目录守卫，离开作用域时自动清理。
struct StagingGuard(PathBuf);

impl Drop for StagingGuard {
    /// 清理恢复过程中创建的临时目录。
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 把摘要字节格式化为小写十六进制字符串。
fn hex_digest(digest: &[u8]) -> String {
    let mut output = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut output, "{byte:02x}");
    }
    output
}

/// 计算字节切片的 SHA-256 十六进制摘要。
#[cfg(test)]
fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_digest(&hasher.finalize())
}

/// 解析备份使用的加密密钥：优先 `JM_SECRET_KEY` 环境变量，其次 `secrets/jm.key` 文件。
fn resolve_backup_key(secrets_dir: &Path, env_key: Option<&str>) -> eyre::Result<Option<String>> {
    if let Some(value) = env_key.map(str::trim).filter(|value| !value.is_empty()) {
        return Ok(Some(value.to_string()));
    }
    let path = secrets_dir.join("jm.key");
    match std::fs::read_to_string(&path) {
        Ok(value) => Ok(Some(value.trim().to_string())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).wrap_err_with(|| format!("读取 `{}` 失败", path.display())),
    }
}

/// 边写入 ZIP 条目边计算大小与 SHA-256，避免把大数据库一次性读入内存。
fn write_zip_entry<W: Write + std::io::Seek>(
    writer: &mut zip::ZipWriter<W>,
    name: &str,
    options: zip::write::SimpleFileOptions,
    reader: &mut impl Read,
) -> eyre::Result<BackupFileEntry> {
    writer
        .start_file(name, options)
        .wrap_err_with(|| format!("写入归档项 `{name}` 失败"))?;
    let mut buffer = vec![0u8; COPY_BUFFER_SIZE];
    let mut hasher = Sha256::new();
    let mut size_bytes = 0u64;
    loop {
        let read = reader
            .read(&mut buffer)
            .wrap_err_with(|| format!("读取归档项 `{name}` 的源文件失败"))?;
        if read == 0 {
            break;
        }
        writer
            .write_all(&buffer[..read])
            .wrap_err_with(|| format!("写入归档项 `{name}` 内容失败"))?;
        hasher.update(&buffer[..read]);
        size_bytes = size_bytes.saturating_add(read as u64);
    }
    Ok(BackupFileEntry {
        path: name.to_string(),
        size_bytes,
        sha256: hex_digest(&hasher.finalize()),
    })
}

/// 将数据库快照与密钥打包为 ZIP 归档，目录布局与 data 目录一致，方便直接解压恢复。
pub fn build_backup_archive(
    db_file: &Path,
    secrets_dir: &Path,
    archive_path: &Path,
    created_at: &str,
    env_key: Option<&str>,
) -> eyre::Result<BackupManifest> {
    let key = resolve_backup_key(secrets_dir, env_key)?;
    let manifest = BackupManifest {
        format_version: BACKUP_FORMAT_VERSION,
        created_at: created_at.to_string(),
        app_version: option_env!("APP_VERSION").unwrap_or("dev").to_string(),
        files: Vec::new(),
        includes_secret_key: key.is_some(),
        restore_hint:
            "停止服务后运行 `jmcomic-server restore-backup <备份.zip>` 自动校验并恢复；也可手动解压到 data 目录"
                .to_string(),
    };

    let file = File::create(archive_path)
        .wrap_err_with(|| format!("创建备份归档 `{}` 失败", archive_path.display()))?;
    // 大缓冲减少小写入次数；数据库使用 Deflate 压缩，NAS 上可显著降低归档体积。
    let mut writer = zip::ZipWriter::new(BufWriter::with_capacity(1024 * 1024, file));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    let mut files = Vec::with_capacity(2);
    {
        let db_input = File::open(db_file)
            .wrap_err_with(|| format!("打开数据库快照 `{}` 失败", db_file.display()))?;
        let mut db_reader = BufReader::new(db_input);
        files.push(write_zip_entry(
            &mut writer,
            DATABASE_ENTRY,
            deflated,
            &mut db_reader,
        )?);
    }

    if let Some(key) = key {
        let mut key_reader = std::io::Cursor::new(key.as_bytes());
        files.push(write_zip_entry(
            &mut writer,
            SECRET_KEY_ENTRY,
            deflated,
            &mut key_reader,
        )?);
    }

    let manifest = BackupManifest { files, ..manifest };
    let manifest_json = serde_json::to_string_pretty(&manifest).wrap_err("序列化备份清单失败")?;
    writer
        .start_file(MANIFEST_ENTRY, stored)
        .wrap_err("写入备份清单失败")?;
    writer
        .write_all(manifest_json.as_bytes())
        .wrap_err("写入备份清单失败")?;

    let mut file = writer.finish().wrap_err("关闭备份归档失败")?;
    file.flush().wrap_err("刷新备份归档失败")?;
    Ok(manifest)
}

/// 从运行中的数据库生成完整备份归档，自动处理临时快照、目录创建与失败清理。
pub fn create_backup_archive(
    db: &crate::db::Database,
    paths: &AppPaths,
    archive_path: &Path,
    created_at: &str,
) -> eyre::Result<BackupManifest> {
    if let Some(parent) = archive_path.parent() {
        std::fs::create_dir_all(parent)
            .wrap_err_with(|| format!("创建备份目录 `{}` 失败", parent.display()))?;
    }
    std::fs::create_dir_all(&paths.temp_dir)
        .wrap_err_with(|| format!("创建临时目录 `{}` 失败", paths.temp_dir.display()))?;
    let db_temp_path = paths
        .temp_dir
        .join(format!(".backup-snapshot-{}.db", uuid::Uuid::new_v4()));
    db.backup_to(&db_temp_path)?;
    let env_key = std::env::var("JM_SECRET_KEY").ok();
    let result = build_backup_archive(
        &db_temp_path,
        &paths.secrets_dir,
        archive_path,
        created_at,
        env_key.as_deref(),
    );
    let _ = std::fs::remove_file(&db_temp_path);
    if let Err(err) = result {
        let _ = std::fs::remove_file(archive_path); // coverage-exclude: 打包失败时清理半成品归档
        return Err(err);
    }
    result
}

/// 清理指定前缀的旧备份文件，只保留最新的 `keep` 份。
pub fn prune_backup_files(dir: &Path, prefix: &str, keep: usize) -> eyre::Result<u64> {
    if !dir.is_dir() {
        return Ok(0);
    }
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .wrap_err_with(|| format!("读取备份目录 `{}` 失败", dir.display()))?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| name.starts_with(prefix) && name.ends_with(".zip"))
        .collect();
    // 文件名包含按时间递增的时间戳，倒序排列即可让最新备份留在前面。
    names.sort_unstable_by(|left, right| right.cmp(left));
    let keep = keep.max(1);
    let mut removed = 0;
    for name in names.into_iter().skip(keep) {
        match std::fs::remove_file(dir.join(&name)) {
            Ok(()) => removed += 1,
            Err(err) => {
                // coverage-exclude: 删除旧备份失败的防御分支，跳过该文件继续清理其余备份
                warn!(backup = %name, error = ?err, "删除旧备份文件失败");
            }
        }
    }
    Ok(removed)
}

/// 恢复前把当前数据库与密钥打包保存为快照；当前数据库不存在时跳过。
fn snapshot_before_restore(paths: &AppPaths) -> eyre::Result<Option<PathBuf>> {
    if !paths.db_path.is_file() {
        return Ok(None);
    }
    let dir = backups_dir(paths);
    std::fs::create_dir_all(&dir)
        .wrap_err_with(|| format!("创建备份目录 `{}` 失败", dir.display()))?;
    let now = chrono::Local::now();
    let stamp = now.format("%Y%m%d-%H%M%S-%3f").to_string();
    let mut target = dir.join(format!("{PRE_RESTORE_PREFIX}{stamp}.zip"));
    // 同一毫秒内连续触发恢复时追加序号，避免覆盖前一张快照。
    let mut counter = 1_u32;
    while target.exists() {
        target = dir.join(format!("{PRE_RESTORE_PREFIX}{stamp}-{counter}.zip"));
        counter += 1;
    }
    let env_key = std::env::var("JM_SECRET_KEY").ok();
    if let Err(err) = build_backup_archive(
        &paths.db_path,
        &paths.secrets_dir,
        &target,
        &now.to_rfc3339(),
        env_key.as_deref(),
    ) {
        let _ = std::fs::remove_file(&target); // coverage-exclude: 快照失败时清理半成品归档
        return Err(err).wrap_err("创建恢复前快照失败");
    }
    if let Err(err) = prune_backup_files(&dir, PRE_RESTORE_PREFIX, RESTORE_SNAPSHOT_KEEP) {
        // coverage-exclude: 清理历史恢复快照失败的防御分支
        warn!(error = ?err, "清理旧恢复前快照失败");
    }
    Ok(Some(target))
}

/// 检查是否到了自动备份时间；到期时生成备份、清理旧归档并记录审计。
///
/// 同一时间只允许一个检查执行：定时轮询与保存配置触发的检查并发时，后到者直接跳过，
/// 避免在第一次备份尚未写完时重复生成多份归档。
pub async fn auto_backup_if_due(
    state: &crate::state::ServerState,
) -> eyre::Result<Option<PathBuf>> {
    let Ok(_guard) = state.auto_backup_lock.try_lock() else {
        return Ok(None);
    };
    auto_backup_if_due_locked(state, false).await
}

/// 在已持有自动备份单飞锁的前提下检查是否到期并生成备份。
async fn auto_backup_if_due_locked(
    state: &crate::state::ServerState,
    force: bool,
) -> eyre::Result<Option<PathBuf>> {
    let (enabled, interval_hours, keep_count) = {
        let config = state.app.config_ref().read();
        (
            config.auto_backup_enabled,
            config.auto_backup_interval_hours.max(1),
            config.auto_backup_retention_count.max(1),
        )
    };
    if !enabled {
        return Ok(None);
    }
    let now = chrono::Utc::now().timestamp();
    let last = state
        .db
        .app_state_get(AUTO_BACKUP_STATE_KEY)
        .ok()
        .flatten()
        .and_then(|value| value.parse::<i64>().ok());
    if !force {
        if let Some(last) = last {
            if now.saturating_sub(last) < (interval_hours as i64) * 3600 {
                return Ok(None);
            }
        }
    }

    let dir = backups_dir(&state.paths);
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let target = dir.join(format!("{AUTO_BACKUP_PREFIX}{stamp}.zip"));
    let db = state.db.clone();
    let paths = state.paths.clone();
    let created_at = chrono::Local::now().to_rfc3339();
    let target_for_task = target.clone();
    let archive_path = tokio::task::spawn_blocking(move || {
        let manifest = create_backup_archive(&db, &paths, &target_for_task, &created_at)?;
        let removed = prune_backup_files(
            &paths.data_dir.join(BACKUPS_DIR_NAME),
            AUTO_BACKUP_PREFIX,
            keep_count,
        )
        .unwrap_or(0); // coverage-exclude: 清理旧自动备份失败的防御分支
        Ok::<_, eyre::Report>((manifest, removed))
    })
    .await
    .map_err(|err| eyre!("自动备份任务执行失败: {err}"))?;

    match archive_path {
        Ok((manifest, removed)) => {
            state
                .db
                .app_state_set(AUTO_BACKUP_STATE_KEY, &now.to_string())?;
            let file_name = target
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| "auto-backup.zip".to_string()); // coverage-exclude: 自动备份路径固定有文件名
            state.db.record_audit(
                "auto_backup",
                "system",
                &format!(
                    "{file_name}（{} 字节，清理旧备份 {removed} 份）",
                    manifest
                        .files
                        .iter()
                        .map(|file| file.size_bytes)
                        .sum::<u64>()
                ),
            )?;
            state.storage_cache.invalidate();
            info!(backup = %target.display(), removed, "自动备份完成");
            Ok(Some(target))
        }
        Err(err) => {
            let should_audit = state
                .db
                .app_state_get(AUTO_BACKUP_FAIL_AUDIT_KEY)
                .ok()
                .flatten()
                .and_then(|value| value.parse::<i64>().ok())
                .is_none_or(|last| now.saturating_sub(last) >= 6 * 3600);
            if should_audit {
                let _ = state
                    .db
                    .record_audit("auto_backup_failed", "system", &format!("{err:#}"));
                let _ = state
                    .db
                    .app_state_set(AUTO_BACKUP_FAIL_AUDIT_KEY, &now.to_string());
            }
            Err(err)
        }
    }
}

/// 保存配置启用自动备份或调整策略后立即在后台检查一次是否到期。
pub fn trigger_auto_backup(state: crate::state::ServerState) {
    tokio::spawn(async move {
        // 等待正在进行的自动备份结束后再检查，避免配置刚变更时因抢锁失败被跳过。
        let _guard = state.auto_backup_lock.lock().await;
        if let Err(err) = auto_backup_if_due_locked(&state, true).await {
            // coverage-exclude: 配置触发自动备份失败的防御分支（失败已写审计）
            warn!(error = ?err, "自动备份失败");
        }
    });
}

/// 启动自动备份定时器：启动后立即检查一次，之后每 10 分钟检查是否到期。
pub fn spawn_auto_backup(state: crate::state::ServerState) {
    tokio::spawn(async move {
        loop {
            if let Err(err) = auto_backup_if_due(&state).await {
                // coverage-exclude: 后台定时自动备份失败的防御分支
                warn!(error = ?err, "自动备份失败");
            }
            tokio::time::sleep(std::time::Duration::from_secs(600)).await;
        }
    });
}

/// 校验清单条目路径只能是我们支持的固定数据库或密钥路径。
fn validate_manifest_path(path: &str) -> eyre::Result<()> {
    if path == DATABASE_ENTRY || path == SECRET_KEY_ENTRY {
        return Ok(());
    }
    // 路径只可能是固定常量之外的值时直接拒绝，同时覆盖 `..`、绝对路径和未知文件。
    Err(eyre!("备份清单包含不安全或不支持的文件路径: {path}"))
}

/// 解析 `manifest.json`，同时兼容新版 v2 与旧版 v1。
fn parse_manifest_text(text: &str) -> eyre::Result<ParsedManifest> {
    let value: serde_json::Value =
        serde_json::from_str(text).wrap_err("备份清单不是合法的 JSON")?;
    let version = value
        .get("formatVersion")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| eyre!("备份清单缺少 formatVersion"))?;
    match version {
        1 => {
            let legacy: LegacyManifest =
                serde_json::from_value(value).wrap_err("旧版备份清单格式无效")?;
            Ok(ParsedManifest {
                format_version: legacy.format_version,
                declared_secret_key: None,
                files: legacy.files.into_iter().map(ParsedFile::Legacy).collect(),
            })
        }
        2 => {
            let manifest: BackupManifest =
                serde_json::from_value(value).wrap_err("备份清单格式无效")?;
            for file in &manifest.files {
                if file.sha256.len() != 64
                    || !file.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
                {
                    return Err(eyre!("备份清单中 `{}` 的 SHA-256 摘要格式无效", file.path));
                }
            }
            Ok(ParsedManifest {
                format_version: manifest.format_version,
                declared_secret_key: Some(manifest.includes_secret_key),
                files: manifest
                    .files
                    .into_iter()
                    .map(ParsedFile::Verified)
                    .collect(),
            })
        }
        other => Err(eyre!("不支持的备份格式版本: {other}")),
    }
}

/// 记录归档条目名，检查重复与未知条目。
fn inspect_archive_entries(
    archive: &mut zip::ZipArchive<BufReader<File>>,
) -> eyre::Result<Vec<String>> {
    let mut names = Vec::with_capacity(archive.len());
    let mut seen = HashSet::with_capacity(archive.len());
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .wrap_err_with(|| format!("读取备份归档第 {} 个条目失败", index + 1))?;
        let name = entry.name().to_string();
        if !seen.insert(name.clone()) {
            return Err(eyre!("备份归档包含重复条目 `{name}`"));
        }
        names.push(name);
    }
    Ok(names)
}

/// 校验并解析清单声明的文件列表，确保必须包含数据库、路径安全且无重复。
fn validate_parsed_manifest(parsed: &ParsedManifest, archive_names: &[String]) -> eyre::Result<()> {
    let mut seen = HashSet::new();
    let mut has_database = false;
    let mut has_secret_key = false;
    for item in &parsed.files {
        let path = match item {
            ParsedFile::Verified(file) => file.path.as_str(),
            ParsedFile::Legacy(path) => path.as_str(),
        };
        validate_manifest_path(path)?;
        if !seen.insert(path.to_string()) {
            return Err(eyre!("备份清单包含重复文件 `{path}`"));
        }
        if path == DATABASE_ENTRY {
            has_database = true;
        } else if path == SECRET_KEY_ENTRY {
            has_secret_key = true;
        }
    }
    if !has_database {
        return Err(eyre!("备份清单缺少数据库文件 `{DATABASE_ENTRY}`"));
    }
    if let Some(declared) = parsed.declared_secret_key {
        if declared != has_secret_key {
            return Err(eyre!("备份清单 includesSecretKey 与文件列表不一致"));
        }
    }
    for name in archive_names {
        if name == MANIFEST_ENTRY {
            continue;
        }
        if !seen.contains(name) {
            return Err(eyre!("备份归档包含未预期的条目 `{name}`"));
        }
    }
    Ok(())
}

/// 验证暂存的数据库文件具有 SQLite 文件头。
fn verify_sqlite_header(path: &Path) -> eyre::Result<()> {
    let mut file =
        File::open(path).wrap_err_with(|| format!("打开暂存数据库 `{}` 失败", path.display()))?;
    let mut header = [0u8; 16];
    let read = file
        .read(&mut header)
        .wrap_err_with(|| format!("读取暂存数据库 `{}` 失败", path.display()))?;
    if read != header.len() || &header != SQLITE_HEADER {
        return Err(eyre!("备份中的数据库文件不是合法的 SQLite 数据库"));
    }
    Ok(())
}

/// 设置仅当前用户可读写的文件权限（非 Unix 平台不做处理）。
#[cfg(unix)]
fn set_private_permissions(path: &Path) -> eyre::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_mode(0o600);
    std::fs::set_permissions(path, permissions)?;
    Ok(())
}

/// 设置仅当前用户可读写的文件权限（Windows 平台无对应 POSIX 权限）。
#[cfg(not(unix))]
fn set_private_permissions(_path: &Path) -> eyre::Result<()> {
    Ok(())
}

/// 为替换文件生成同目录下的唯一临时文件名。
fn sibling_work_path(target: &Path, tag: &str) -> PathBuf {
    let file_name = target
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "backup-file".to_string());
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(
        ".{file_name}.restore-{tag}-{}",
        uuid::Uuid::new_v4()
    ))
}

/// 把暂存文件复制到目标目录并原子替换；返回被替换的旧文件路径，供失败时回滚。
fn install_staged_file(
    source: &Path,
    target: &Path,
    is_secret_key: bool,
) -> eyre::Result<Option<PathBuf>> {
    let parent = target
        .parent()
        .ok_or_else(|| eyre!("目标路径 `{}` 没有父目录", target.display()))?; // coverage-exclude: 数据库和密钥路径都有父目录
    std::fs::create_dir_all(parent)
        .wrap_err_with(|| format!("创建目标目录 `{}` 失败", parent.display()))?;

    // 数据库保留原文件权限；密钥始终收紧到 0600。目标不存在时使用系统默认权限。
    let existing_permissions = if is_secret_key {
        None
    } else {
        std::fs::metadata(target)
            .ok()
            .map(|metadata| metadata.permissions())
    };
    let temp = sibling_work_path(target, "tmp");
    if let Err(err) = std::fs::copy(source, &temp) {
        let _ = std::fs::remove_file(&temp); // coverage-exclude: 复制失败时清理半成品
        return Err(err).wrap_err_with(|| format!("复制备份文件到 `{}` 失败", temp.display()));
    }
    if let Some(permissions) = existing_permissions {
        let _ = std::fs::set_permissions(&temp, permissions); // coverage-exclude: 继承旧权限失败的防御分支
    }
    if is_secret_key {
        set_private_permissions(&temp).wrap_err("设置密钥文件权限失败")?;
    }
    let sync_result = std::fs::OpenOptions::new()
        .write(true)
        .open(&temp)
        .and_then(|file| file.sync_all());
    if let Err(err) = sync_result {
        let _ = std::fs::remove_file(&temp); // coverage-exclude: 落盘失败时清理半成品
        return Err(err).wrap_err("刷新备份文件到磁盘失败");
    }

    let old = if target.exists() {
        let old = sibling_work_path(target, "old");
        if let Err(err) = std::fs::rename(target, &old) {
            let _ = std::fs::remove_file(&temp); // coverage-exclude: 备份旧文件失败时清理临时文件
            return Err(err).wrap_err_with(|| format!("备份旧文件 `{}` 失败", target.display()));
        }
        Some(old)
    } else {
        None
    };
    if let Err(err) = std::fs::rename(&temp, target) {
        if let Some(old) = &old {
            let _ = std::fs::rename(old, target); // coverage-exclude: 替换失败时回滚旧文件的防御分支
        }
        let _ = std::fs::remove_file(&temp); // coverage-exclude: 替换失败时清理临时文件
        return Err(err).wrap_err_with(|| format!("替换 `{}` 失败", target.display()));
    }
    Ok(old)
}

/// 删除恢复数据库后遗留的 WAL/SHM/回滚日志，避免旧日志与新数据库混用。
fn remove_sqlite_sidecars(db_path: &Path) {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = db_path.as_os_str().to_os_string();
        sidecar.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(sidecar));
    }
}

/// 从备份 ZIP 校验并恢复数据库与可选密钥到数据目录。
///
/// 调用方必须先确保服务已停止；函数会完整解压到临时目录并校验所有条目的路径、大小、
/// SHA-256 与 SQLite 文件头，全部通过后才替换目标文件，失败时不会改动现有数据。
pub fn restore_backup_archive(
    archive_path: &Path,
    paths: &AppPaths,
) -> eyre::Result<RestoreSummary> {
    let file = File::open(archive_path)
        .wrap_err_with(|| format!("打开备份归档 `{}` 失败", archive_path.display()))?;
    let mut archive =
        zip::ZipArchive::new(BufReader::new(file)).wrap_err("备份文件不是合法的 ZIP 归档")?;

    let archive_names = inspect_archive_entries(&mut archive)?;
    let mut manifest_text = String::new();
    {
        let manifest_entry = archive
            .by_name(MANIFEST_ENTRY)
            .wrap_err("备份归档缺少 manifest.json")?;
        if manifest_entry.size() > MAX_MANIFEST_BYTES {
            return Err(eyre!("备份清单过大，拒绝解析"));
        }
        let mut limited = manifest_entry.take(MAX_MANIFEST_BYTES + 1);
        limited
            .read_to_string(&mut manifest_text)
            .wrap_err("读取备份清单失败")?;
    }
    let parsed = parse_manifest_text(&manifest_text)?;
    validate_parsed_manifest(&parsed, &archive_names)?;

    let staging = paths
        .temp_dir
        .join(format!(".restore-backup-{}", uuid::Uuid::new_v4()));
    let _staging_guard = StagingGuard(staging.clone());
    std::fs::create_dir_all(&staging).wrap_err("创建恢复临时目录失败")?;

    let mut installs: Vec<(PathBuf, PathBuf, bool)> = Vec::new();
    let mut database_bytes = 0u64;
    let mut restored_secret_key = false;
    for item in &parsed.files {
        let (path, expected) = match item {
            ParsedFile::Verified(file) => (file.path.as_str(), Some(file)),
            ParsedFile::Legacy(path) => (path.as_str(), None),
        };
        let mut entry = archive
            .by_name(path)
            .wrap_err_with(|| format!("备份归档缺少清单列出的文件 `{path}`"))?;
        let staged_path = staging.join(path);
        if let Some(parent) = staged_path.parent() {
            std::fs::create_dir_all(parent)
                .wrap_err_with(|| format!("创建暂存目录 `{}` 失败", parent.display()))?;
        }
        let mut output = File::create(&staged_path)
            .wrap_err_with(|| format!("创建暂存文件 `{}` 失败", staged_path.display()))?;
        let mut hasher = Sha256::new();
        let mut size_bytes = 0u64;
        let mut buffer = vec![0u8; COPY_BUFFER_SIZE];
        loop {
            let read = entry
                .read(&mut buffer)
                .wrap_err_with(|| format!("读取备份条目 `{path}` 失败"))?;
            if read == 0 {
                break;
            }
            let next_size = size_bytes.saturating_add(read as u64);
            if let Some(verified) = expected {
                if next_size > verified.size_bytes {
                    return Err(eyre!(
                        "备份条目 `{path}` 大小与清单不一致：超过 {} 字节",
                        verified.size_bytes
                    ));
                }
            }
            output
                .write_all(&buffer[..read])
                .wrap_err_with(|| format!("写入暂存文件 `{path}` 失败"))?;
            hasher.update(&buffer[..read]);
            size_bytes = next_size;
        }
        output.sync_all().wrap_err("刷新暂存文件失败")?;
        drop(output);
        if let Some(verified) = expected {
            if size_bytes != verified.size_bytes {
                return Err(eyre!(
                    "备份条目 `{path}` 大小与清单不一致：期望 {}，实际 {}",
                    verified.size_bytes,
                    size_bytes
                ));
            }
            let digest = hex_digest(&hasher.finalize());
            if !digest.eq_ignore_ascii_case(&verified.sha256) {
                return Err(eyre!("备份条目 `{path}` SHA-256 校验失败"));
            }
        }
        if path == DATABASE_ENTRY {
            verify_sqlite_header(&staged_path)?;
            database_bytes = size_bytes;
            installs.push((staged_path, paths.db_path.clone(), false));
        } else {
            restored_secret_key = true;
            installs.push((staged_path, paths.secrets_dir.join("jm.key"), true));
        }
    }

    // 恢复前先给当前数据留一份快照，便于误恢复后回退；快照失败不阻断恢复。
    let pre_restore_snapshot = match snapshot_before_restore(paths) {
        Ok(path) => path,
        Err(err) => {
            warn!(error = ?err, "创建恢复前快照失败，继续执行恢复");
            None
        }
    };

    let mut installed: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    for (staged_path, target, is_secret_key) in installs {
        match install_staged_file(&staged_path, &target, is_secret_key) {
            Ok(old) => installed.push((target, old)),
            Err(err) => {
                // 任意一个文件替换失败时，把已经替换的目标恢复到原状。
                for (target, old) in installed.into_iter().rev() {
                    let _ = std::fs::remove_file(&target); // coverage-exclude: 回滚失败路径防御分支
                    if let Some(old) = old {
                        let _ = std::fs::rename(&old, &target); // coverage-exclude: 回滚失败路径防御分支
                    }
                }
                return Err(err);
            }
        }
    }
    for (_, old) in installed {
        if let Some(old) = old {
            let _ = std::fs::remove_file(&old); // coverage-exclude: 清理旧备份文件失败的防御分支
        }
    }
    remove_sqlite_sidecars(&paths.db_path);
    info!(
        archive = %archive_path.display(),
        format_version = parsed.format_version,
        database_bytes,
        restored_secret_key,
        "已从备份归档恢复数据"
    );
    Ok(RestoreSummary {
        format_version: parsed.format_version,
        database_bytes,
        restored_secret_key,
        legacy_without_checksums: parsed.format_version < BACKUP_FORMAT_VERSION,
        pre_restore_snapshot,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod auto_backup_tests;
