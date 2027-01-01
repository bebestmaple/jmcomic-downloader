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
pub(super) fn temp_paths_with_files() -> (tempfile::TempDir, AppPaths) {
    let dir = tempfile::tempdir().expect("创建临时目录");
    let paths = test_paths(dir.path());
    paths.create_dirs().expect("创建目录");
    std::fs::write(&paths.db_path, sqlite_bytes(b"old-db")).unwrap();
    std::fs::write(paths.secrets_dir.join("jm.key"), b"old-key").unwrap();
    (dir, paths)
}

/// 用真实构建函数生成一个 v2 备份文件。
pub(super) fn build_archive(paths: &AppPaths, name: &str) -> PathBuf {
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
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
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
