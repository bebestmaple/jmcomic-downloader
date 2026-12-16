//! 入口进程级测试：启动真实二进制、健康检查与优雅退出。

use std::{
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
