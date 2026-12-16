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
use tracing::info;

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
    })
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;
    use crate::test_support::{test_paths, TestServer};

    /// 构造可用于恢复的 SQLite 文件字节。
    fn sqlite_bytes(suffix: &[u8]) -> Vec<u8> {
        let mut bytes = SQLITE_HEADER.to_vec();
        bytes.extend_from_slice(suffix);
        bytes
    }

    /// 创建一个临时 `AppPaths` 并写入初始数据库与密钥。
    fn temp_paths_with_files() -> (tempfile::TempDir, AppPaths) {
        let dir = tempfile::tempdir().expect("创建临时目录");
        let paths = test_paths(dir.path());
        paths.create_dirs().expect("创建目录");
        std::fs::write(&paths.db_path, sqlite_bytes(b"old-db")).unwrap();
        std::fs::write(paths.secrets_dir.join("jm.key"), b"old-key").unwrap();
        (dir, paths)
    }

    /// 用真实构建函数生成一个 v2 备份文件。
    fn build_archive(paths: &AppPaths, name: &str) -> PathBuf {
        let archive = paths.temp_dir.join(name);
        build_backup_archive(
            &paths.db_path,
            &paths.secrets_dir,
            &archive,
            "2026-01-01T00:00:00+08:00",
            None,
        )
        .unwrap();
        archive
    }

    /// 构造一个包含指定条目的 ZIP 归档。
    fn zip_with_entries(archive_path: &Path, entries: &[(&str, &[u8])]) {
        let file = File::create(archive_path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    /// 测试用例：SHA-256 摘要与已知向量一致。
    #[test]
    fn sha256_hex_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(hex_digest(&[0, 15, 255]), "000fff");
    }

    /// 测试用例：构建备份写入 SHA-256、大小与文件列表，缺少密钥时不包含密钥。
    #[test]
    fn build_archive_records_checksums_and_sizes() {
        let server = TestServer::new();
        let paths = &server.paths;
        let archive_path = build_archive(paths, "带密钥.zip");
        let mut archive = zip::ZipArchive::new(File::open(&archive_path).unwrap()).unwrap();
        let mut manifest_text = String::new();
        archive
            .by_name(MANIFEST_ENTRY)
            .unwrap()
            .read_to_string(&mut manifest_text)
            .unwrap();
        let manifest: serde_json::Value = serde_json::from_str(&manifest_text).unwrap();
        assert_eq!(manifest["formatVersion"], 2);
        assert_eq!(manifest["includesSecretKey"], true);
        let files = manifest["files"].as_array().unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0]["path"], DATABASE_ENTRY);
        assert_eq!(files[1]["path"], SECRET_KEY_ENTRY);
        assert!(files[0]["sha256"].as_str().unwrap().len() == 64);
        assert!(files[0]["sizeBytes"].as_u64().unwrap() > 0);

        let mut db_bytes = Vec::new();
        archive
            .by_name(DATABASE_ENTRY)
            .unwrap()
            .read_to_end(&mut db_bytes)
            .unwrap();
        assert_eq!(files[0]["sizeBytes"], db_bytes.len() as u64);
        assert_eq!(files[0]["sha256"], sha256_hex(&db_bytes));
        let mut key_reader = archive.by_name(SECRET_KEY_ENTRY).unwrap();
        let mut key_bytes = Vec::new();
        key_reader.read_to_end(&mut key_bytes).unwrap();
        assert_eq!(files[1]["sha256"], sha256_hex(&key_bytes));

        let without_key = build_backup_archive(
            &paths.db_path,
            &paths.temp_dir.join("没有密钥"),
            &paths.temp_dir.join("无密钥.zip"),
            "2026-01-01T00:00:00+08:00",
            None,
        )
        .unwrap();
        assert!(!without_key.includes_secret_key);
        assert_eq!(without_key.files.len(), 1);
    }

    /// 测试用例：环境变量密钥优先于文件密钥并裁剪空白。
    #[test]
    fn resolve_backup_key_prefers_env_and_handles_errors() {
        let server = TestServer::new();
        let secret = server.paths.secrets_dir.clone();
        assert_eq!(
            resolve_backup_key(&secret, Some("  env-key  "))
                .unwrap()
                .as_deref(),
            Some("env-key")
        );
        let from_file = resolve_backup_key(&secret, Some("   ")).unwrap().unwrap();
        assert_eq!(
            from_file,
            std::fs::read_to_string(secret.join("jm.key"))
                .unwrap()
                .trim()
        );
        let missing_dir = server.paths.temp_dir.join("不存在的密钥目录");
        assert_eq!(resolve_backup_key(&missing_dir, None).unwrap(), None);
        let broken_dir = server.paths.temp_dir.join("损坏的密钥目录");
        std::fs::create_dir_all(broken_dir.join("jm.key")).unwrap();
        assert!(resolve_backup_key(&broken_dir, None).is_err());
    }

    /// 测试用例：数据库缺失或归档不可写时构建失败。
    #[test]
    fn build_archive_fails_for_missing_input_or_unwritable_target() {
        let server = TestServer::new();
        let missing = server.paths.temp_dir.join("不存在.sqlite");
        assert!(build_backup_archive(
            &missing,
            &server.paths.secrets_dir,
            &server.paths.temp_dir.join("失败.zip"),
            "2026-01-01T00:00:00+08:00",
            Some("env-key"),
        )
        .is_err());
        let bad_target = server.paths.temp_dir.join("不存在目录/备份.zip");
        assert!(build_backup_archive(
            &server.paths.db_path,
            &server.paths.secrets_dir,
            &bad_target,
            "2026-01-01T00:00:00+08:00",
            Some("env-key"),
        )
        .is_err());
    }

    /// 测试用例：合法 v2 备份可恢复数据库与密钥、清理旧 WAL/SHM，并完成覆盖。
    #[test]
    fn restore_archive_replaces_database_key_and_removes_sidecars() {
        let (_dir, paths) = temp_paths_with_files();
        // 先构造一个包含新内容的备份，再修改现有文件模拟旧数据。
        std::fs::write(&paths.db_path, sqlite_bytes(b"new-db")).unwrap();
        std::fs::write(paths.secrets_dir.join("jm.key"), b"new-key").unwrap();
        let archive_path = build_archive(&paths, "恢复.zip");
        std::fs::write(&paths.db_path, sqlite_bytes(b"old-db")).unwrap();
        std::fs::write(paths.secrets_dir.join("jm.key"), b"old-key").unwrap();
        std::fs::write(
            paths.db_path.with_file_name("jmcomic.sqlite-wal"),
            b"stale-wal",
        )
        .unwrap();

        let summary = restore_backup_archive(&archive_path, &paths).unwrap();
        assert_eq!(summary.format_version, 2);
        assert!(summary.restored_secret_key);
        assert!(!summary.legacy_without_checksums);
        assert_eq!(summary.database_bytes, sqlite_bytes(b"new-db").len() as u64);
        assert_eq!(
            std::fs::read(&paths.db_path).unwrap(),
            sqlite_bytes(b"new-db")
        );
        assert_eq!(
            std::fs::read(paths.secrets_dir.join("jm.key")).unwrap(),
            b"new-key"
        );
        assert!(!paths.db_path.with_file_name("jmcomic.sqlite-wal").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(paths.secrets_dir.join("jm.key"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        // 目标文件不存在时也能恢复，并且归档不含密钥时保留现有密钥。
        std::fs::remove_file(&paths.db_path).unwrap();
        std::fs::remove_file(paths.secrets_dir.join("jm.key")).unwrap();
        let source_db = paths.temp_dir.join("source.db");
        std::fs::write(&source_db, sqlite_bytes(b"db-only")).unwrap();
        let no_key_archive = paths.temp_dir.join("无密钥恢复.zip");
        build_backup_archive(
            &source_db,
            &paths.temp_dir.join("无密钥目录"),
            &no_key_archive,
            "2026-01-01T00:00:00+08:00",
            None,
        )
        .unwrap();
        std::fs::write(paths.secrets_dir.join("jm.key"), b"keep-key").unwrap();
        let summary = restore_backup_archive(&no_key_archive, &paths).unwrap();
        assert!(!summary.restored_secret_key);
        assert_eq!(
            std::fs::read(&paths.db_path).unwrap(),
            sqlite_bytes(b"db-only")
        );
        assert_eq!(
            std::fs::read(paths.secrets_dir.join("jm.key")).unwrap(),
            b"keep-key"
        );
    }

    /// 测试用例：旧版 v1 清单（无大小与 SHA-256）仍可恢复，并标记为旧版格式。
    #[test]
    fn restore_legacy_v1_archive_without_checksums() {
        let (_dir, paths) = temp_paths_with_files();
        let archive_path = paths.temp_dir.join("旧版.zip");
        let manifest = serde_json::json!({
            "formatVersion": 1,
            "createdAt": "2026-01-01T00:00:00+08:00",
            "files": [DATABASE_ENTRY],
            "includesSecretKey": false
        });
        let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        let db_bytes = sqlite_bytes(b"legacy-db");
        zip_with_entries(
            &archive_path,
            &[
                (MANIFEST_ENTRY, &manifest_bytes),
                (DATABASE_ENTRY, &db_bytes),
            ],
        );
        let summary = restore_backup_archive(&archive_path, &paths).unwrap();
        assert_eq!(summary.format_version, 1);
        assert!(summary.legacy_without_checksums);
        assert!(!summary.restored_secret_key);
        assert_eq!(std::fs::read(&paths.db_path).unwrap(), db_bytes);
    }

    /// 测试用例：损坏或不合规的归档会给出错误且不改动现有数据。
    #[test]
    fn restore_rejects_invalid_archives_without_touching_data() {
        let (_dir, paths) = temp_paths_with_files();
        let original_db = std::fs::read(&paths.db_path).unwrap();
        let original_key = std::fs::read(paths.secrets_dir.join("jm.key")).unwrap();

        // 文件不存在或不是 ZIP。
        assert!(restore_backup_archive(&paths.temp_dir.join("missing.zip"), &paths).is_err());
        let not_zip = paths.temp_dir.join("not.zip");
        std::fs::write(&not_zip, b"not a zip").unwrap();
        assert!(restore_backup_archive(&not_zip, &paths).is_err());

        // 缺少 manifest。
        let no_manifest = paths.temp_dir.join("no-manifest.zip");
        zip_with_entries(&no_manifest, &[(DATABASE_ENTRY, &sqlite_bytes(b"x"))]);
        assert!(format!(
            "{:#}",
            restore_backup_archive(&no_manifest, &paths).unwrap_err()
        )
        .contains("manifest.json"));

        // 清单不是合法 JSON、缺少版本号、版本不支持。
        for (name, body) in [
            ("bad-json.zip", b"not json".to_vec()),
            ("no-version.zip", br#"{"files":[]}"#.to_vec()),
            (
                "bad-version.zip",
                br#"{"formatVersion":99,"files":[]}"#.to_vec(),
            ),
        ] {
            let archive = paths.temp_dir.join(name);
            zip_with_entries(
                &archive,
                &[
                    (MANIFEST_ENTRY, body.as_slice()),
                    (DATABASE_ENTRY, &sqlite_bytes(b"x")),
                ],
            );
            assert!(restore_backup_archive(&archive, &paths).is_err(), "{name}");
        }

        // 清单包含路径穿越、未知文件、重复文件和缺失数据库。
        for (name, files_json) in [
            (
                "traversal.zip",
                serde_json::json!([{"path":"../evil.db","sizeBytes":1,"sha256":"a".repeat(64)}]),
            ),
            (
                "unknown-entry.zip",
                serde_json::json!([{"path":"other.txt","sizeBytes":1,"sha256":"a".repeat(64)}]),
            ),
            (
                "duplicate.zip",
                serde_json::json!([
                    {"path":DATABASE_ENTRY,"sizeBytes":1,"sha256":"a".repeat(64)},
                    {"path":DATABASE_ENTRY,"sizeBytes":1,"sha256":"a".repeat(64)}
                ]),
            ),
            ("no-db.zip", serde_json::json!([])),
        ] {
            let manifest = serde_json::json!({
                "formatVersion": 2,
                "createdAt": "2026-01-01T00:00:00+08:00",
                "appVersion": "test",
                "files": files_json,
                "includesSecretKey": false,
                "restoreHint": "hint"
            });
            let body = serde_json::to_vec(&manifest).unwrap();
            let archive = paths.temp_dir.join(name);
            zip_with_entries(
                &archive,
                &[
                    (MANIFEST_ENTRY, body.as_slice()),
                    (DATABASE_ENTRY, &sqlite_bytes(b"x")),
                ],
            );
            assert!(restore_backup_archive(&archive, &paths).is_err(), "{name}");
        }

        // 新版摘要格式错误、includesSecretKey 不一致、归档多余条目、重复归档条目、缺少归档条目。
        let good_manifest = |files: Vec<serde_json::Value>, secret: bool| {
            serde_json::json!({
                "formatVersion": 2,
                "createdAt": "2026-01-01T00:00:00+08:00",
                "appVersion": "test",
                "files": files,
                "includesSecretKey": secret,
                "restoreHint": "hint"
            })
        };
        let db_entry = serde_json::json!({
            "path": DATABASE_ENTRY,
            "sizeBytes": sqlite_bytes(b"x").len() as u64,
            "sha256": sha256_hex(&sqlite_bytes(b"x"))
        });
        type InvalidCase<'a> = (&'a str, serde_json::Value, Vec<(&'a str, Vec<u8>)>);
        let cases: Vec<InvalidCase> = vec![
            (
                "bad-sha-format.zip",
                good_manifest(
                    vec![serde_json::json!({"path":DATABASE_ENTRY,"sizeBytes":1,"sha256":"xyz"})],
                    false,
                ),
                vec![(DATABASE_ENTRY, sqlite_bytes(b"x"))],
            ),
            (
                "secret-mismatch.zip",
                good_manifest(vec![db_entry.clone()], true),
                vec![(DATABASE_ENTRY, sqlite_bytes(b"x"))],
            ),
            (
                "extra-entry.zip",
                good_manifest(vec![db_entry.clone()], false),
                vec![
                    (DATABASE_ENTRY, sqlite_bytes(b"x")),
                    ("extra.txt", b"extra".to_vec()),
                ],
            ),
            (
                "missing-entry.zip",
                good_manifest(vec![db_entry.clone()], false),
                vec![],
            ),
        ];
        for (name, manifest, entries) in cases {
            let body = serde_json::to_vec(&manifest).unwrap();
            let archive = paths.temp_dir.join(name);
            let mut all_entries: Vec<(&str, &[u8])> = vec![(MANIFEST_ENTRY, body.as_slice())];
            for (entry_name, bytes) in &entries {
                all_entries.push((entry_name, bytes.as_slice()));
            }
            zip_with_entries(&archive, &all_entries);
            assert!(restore_backup_archive(&archive, &paths).is_err(), "{name}");
        }

        // 大小不符（超大与偏小）、SHA 不符、SQLite 文件头非法、清单过大。
        let db_bytes = sqlite_bytes(b"hello");
        let mk_manifest = |size_bytes: u64, sha256: String| {
            serde_json::json!({
                "formatVersion": 2,
                "createdAt": "2026-01-01T00:00:00+08:00",
                "appVersion": "test",
                "files": [{"path": DATABASE_ENTRY, "sizeBytes": size_bytes, "sha256": sha256}],
                "includesSecretKey": false,
                "restoreHint": "hint"
            })
        };
        for (name, manifest, content) in [
            (
                "too-small.zip",
                mk_manifest(1, sha256_hex(&db_bytes)),
                db_bytes.clone(),
            ),
            (
                "too-large.zip",
                mk_manifest(db_bytes.len() as u64 + 10, sha256_hex(&db_bytes)),
                db_bytes.clone(),
            ),
            (
                "bad-checksum.zip",
                mk_manifest(db_bytes.len() as u64, "0".repeat(64)),
                db_bytes.clone(),
            ),
            (
                "bad-sqlite.zip",
                mk_manifest(
                    b"not sqlite data!".len() as u64,
                    sha256_hex(b"not sqlite data!"),
                ),
                b"not sqlite data!".to_vec(),
            ),
        ] {
            let body = serde_json::to_vec(&manifest).unwrap();
            let archive = paths.temp_dir.join(name);
            zip_with_entries(
                &archive,
                &[
                    (MANIFEST_ENTRY, body.as_slice()),
                    (DATABASE_ENTRY, content.as_slice()),
                ],
            );
            assert!(restore_backup_archive(&archive, &paths).is_err(), "{name}");
        }

        // 清单超过 1MB 上限时拒绝。
        let big_manifest = vec![b' '; (MAX_MANIFEST_BYTES + 1) as usize];
        let big_archive = paths.temp_dir.join("big-manifest.zip");
        zip_with_entries(&big_archive, &[(MANIFEST_ENTRY, big_manifest.as_slice())]);
        assert!(restore_backup_archive(&big_archive, &paths).is_err());

        // 以上失败都不应修改原有数据。
        assert_eq!(std::fs::read(&paths.db_path).unwrap(), original_db);
        assert_eq!(
            std::fs::read(paths.secrets_dir.join("jm.key")).unwrap(),
            original_key
        );
    }

    /// 测试用例：清单项格式无效或替换阶段失败时返回错误并尽量回滚。
    #[test]
    fn restore_reports_manifest_and_install_errors() {
        let (_dir, paths) = temp_paths_with_files();
        // v2 缺少 files 等必填字段。
        let broken_manifest = br#"{"formatVersion":2}"#.to_vec();
        let archive = paths.temp_dir.join("broken-v2.zip");
        zip_with_entries(
            &archive,
            &[
                (MANIFEST_ENTRY, broken_manifest.as_slice()),
                (DATABASE_ENTRY, &sqlite_bytes(b"x")),
            ],
        );
        assert!(restore_backup_archive(&archive, &paths).is_err());

        // 合法备份，但目标数据库父路径被文件占用，替换阶段失败且不残留临时文件。
        let valid_archive = build_archive(&paths, "valid.zip");
        let broken_paths = AppPaths {
            db_path: paths.temp_dir.join("blocked/jmcomic.db"),
            ..paths.clone()
        };
        std::fs::write(paths.temp_dir.join("blocked"), b"file").unwrap();
        assert!(restore_backup_archive(&valid_archive, &broken_paths).is_err());
    }

    /// 测试用例：数据库已替换但密钥替换失败时回滚数据库，旧数据保持不变。
    #[test]
    fn restore_rolls_back_database_when_secret_key_install_fails() {
        let (_dir, paths) = temp_paths_with_files();
        let archive_path = build_archive(&paths, "带密钥回滚.zip");
        let original_db = std::fs::read(&paths.db_path).unwrap();

        // 把 secrets 目录占成普通文件，使密钥安装阶段必然失败；数据库阶段先成功。
        std::fs::remove_dir_all(&paths.secrets_dir).unwrap();
        std::fs::write(&paths.secrets_dir, b"not a directory").unwrap();
        let broken_paths = paths.clone();
        let error = restore_backup_archive(&archive_path, &broken_paths).unwrap_err();
        assert!(format!("{error:#}").contains("secrets"));
        assert_eq!(std::fs::read(&paths.db_path).unwrap(), original_db);
        // 回滚后不应残留同目录临时文件。
        let leftovers: Vec<_> = std::fs::read_dir(paths.db_path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".restore-"))
            .collect();
        assert!(leftovers.is_empty());
    }
}
