//! 入口进程级测试：启动真实二进制、健康检查与优雅退出。

use std::{
    fs::File,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// 构造独立临时目录，避免与其它用例共享数据库。
fn temp_root(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "jmcomic-entry-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// 预留一个空闲端口。
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// 给入口进程设置隔离的运行环境。
fn command(root: &Path, port: u16) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_jmcomic-server"));
    command
        .env("DATA_DIR", root.join("data"))
        .env("DOWNLOAD_DIR", root.join("downloads"))
        .env("EXPORT_DIR", root.join("exports"))
        .env("STATIC_DIR", root.join("static"))
        .env("DB_PATH", root.join("data/db/jmcomic.sqlite"))
        .env("ADMIN_USERNAME", "admin")
        .env("ADMIN_PASSWORD", "TestPass123!")
        .env("PORT", port.to_string())
        .env("BIND_ADDR", "127.0.0.1")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    std::fs::create_dir_all(root.join("static")).unwrap();
    command
}

/// 轮询健康检查直到服务就绪。
fn wait_health(port: u16) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = stream
                .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
            let mut response = String::new();
            let _ = stream.read_to_string(&mut response);
            if response.contains("200 OK") {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("服务未在 20 秒内就绪");
}

/// 正常启动后收到 SIGTERM 应优雅退出。
#[cfg(unix)]
#[test]
fn server_starts_serves_health_and_shuts_down_gracefully() {
    let root = temp_root("serve");
    let port = free_port();
    let mut child = command(&root, port).spawn().expect("启动服务进程");
    wait_health(port);

    // 触发优雅退出。
    let status = Command::new("kill")
        .arg("-TERM")
        .arg(child.id().to_string())
        .status()
        .expect("发送 SIGTERM");
    assert!(status.success());

    let deadline = Instant::now() + Duration::from_secs(10);
    let exit = loop {
        match child.try_wait().expect("等待子进程") {
            Some(status) => break status,
            None if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            None => {
                let _ = child.kill();
                panic!("进程未在 10 秒内退出");
            }
        }
    };
    assert!(exit.success(), "退出码异常: {exit:?}");
    let _ = std::fs::remove_dir_all(root);
}

/// 重置密码子命令只依赖环境变量，不启动 HTTP 服务。
#[test]
fn reset_password_subcommand_runs() {
    let root = temp_root("reset");
    // 先启动一次服务，让数据库里有管理员账号。
    let port = free_port();
    let mut child = command(&root, port).spawn().expect("初始化服务");
    wait_health(port);
    let _ = Command::new("kill")
        .arg("-KILL")
        .arg(child.id().to_string())
        .status();
    let _ = child.wait();
    std::thread::sleep(Duration::from_millis(500));
    let output = command(&root, free_port())
        .arg("reset-admin-password")
        .output()
        .expect("执行重置密码");
    assert!(
        output.status.success(),
        "重置失败: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    // 缺少 ADMIN_PASSWORD 时返回失败。
    let failed = Command::new(env!("CARGO_BIN_EXE_jmcomic-server"))
        .arg("reset-admin-password")
        .env("DATA_DIR", root.join("data"))
        .env("DB_PATH", root.join("data/db/jmcomic.sqlite"))
        .env_remove("ADMIN_PASSWORD")
        .output()
        .expect("执行重置密码");
    assert!(!failed.status.success());
    let _ = std::fs::remove_dir_all(root);
}

/// 生成一份带正确 SHA-256 清单的测试备份 ZIP。
fn write_backup_zip(path: &Path, db_bytes: &[u8]) {
    use sha2::{Digest, Sha256};

    let digest = Sha256::digest(db_bytes);
    let sha256: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let manifest = format!(
        r#"{{"formatVersion":2,"createdAt":"2026-01-01T00:00:00+08:00","appVersion":"test","files":[{{"path":"db/jmcomic.db","sizeBytes":{},"sha256":"{}"}}],"includesSecretKey":false,"restoreHint":"hint"}}"#,
        db_bytes.len(),
        sha256
    );
    let file = File::create(path).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    writer.start_file("manifest.json", options).unwrap();
    writer.write_all(manifest.as_bytes()).unwrap();
    writer.start_file("db/jmcomic.db", options).unwrap();
    writer.write_all(db_bytes).unwrap();
    writer.finish().unwrap();
}

/// 恢复备份子命令校验参数、恢复数据库，并在归档损坏时保留现有数据。
#[test]
fn restore_backup_subcommand_restores_database_and_validates_archive() {
    let root = temp_root("restore-cli");
    let db_bytes = b"SQLite format 3\0restored-from-cli";
    let archive = root.join("backup.zip");
    write_backup_zip(&archive, db_bytes);

    // 子命令错误信息需要读取 stderr/stdout，因此不复用把输出重定向到 null 的 command()。
    let restore_command = |root: &Path| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_jmcomic-server"));
        cmd.env("DATA_DIR", root.join("data"))
            .env("DOWNLOAD_DIR", root.join("downloads"))
            .env("EXPORT_DIR", root.join("exports"))
            .env("STATIC_DIR", root.join("static"))
            .env("DB_PATH", root.join("data/db/jmcomic.sqlite"))
            .arg("restore-backup");
        cmd
    };

    // 缺少参数或传入多余参数都返回用法错误；进程不会启动 HTTP 服务。
    let missing = restore_command(&root).output().expect("执行恢复命令");
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("用法"));

    let extra = restore_command(&root)
        .arg(&archive)
        .arg("extra")
        .output()
        .expect("执行恢复命令");
    assert!(!extra.status.success());
    assert!(String::from_utf8_lossy(&extra.stderr).contains("用法"));

    let success = restore_command(&root)
        .arg(&archive)
        .output()
        .expect("执行恢复命令");
    assert!(
        success.status.success(),
        "恢复失败: {}",
        String::from_utf8_lossy(&success.stderr)
    );
    assert!(String::from_utf8_lossy(&success.stdout).contains("备份恢复完成"));
    let db_path = root.join("data/db/jmcomic.sqlite");
    assert_eq!(std::fs::read(&db_path).unwrap(), db_bytes);

    // 篡改归档中的数据库内容后恢复失败，现有数据库保持不变。
    std::fs::write(&archive, b"not a zip").unwrap();
    let failed = restore_command(&root)
        .arg(&archive)
        .output()
        .expect("执行恢复命令");
    assert!(!failed.status.success());
    assert_eq!(std::fs::read(&db_path).unwrap(), db_bytes);
    let _ = std::fs::remove_dir_all(root);
}
