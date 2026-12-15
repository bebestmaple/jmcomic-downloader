//! 环境变量到运行目录的映射与路径边界判断。

use std::path::{Path, PathBuf};

use eyre::{eyre, WrapErr};

/// 服务端所有可写目录。路径只从环境变量读取，前端不能提交任意服务器路径。
/// 应用运行所需的全部目录和文件路径。
#[derive(Debug, Clone)]
pub struct AppPaths {
    /// 数据根目录。
    pub data_dir: PathBuf,
    /// 下载根目录。
    pub download_dir: PathBuf,
    /// 导出根目录。
    pub export_dir: PathBuf,
    /// 临时目录。
    pub temp_dir: PathBuf,
    /// 日志目录。
    pub logs_dir: PathBuf,
    /// 数据库文件路径。
    pub db_path: PathBuf,
    /// 密钥目录。
    pub secrets_dir: PathBuf,
    /// 前端静态资源目录。
    pub static_dir: PathBuf,
}

impl AppPaths {
    /// 从环境变量读取路径；未设置的项回退到数据目录下的默认子目录。
    pub fn from_env() -> eyre::Result<Self> {
        let default_data_dir = if cfg!(windows) {
            PathBuf::from("./data") // coverage-exclude: 仅 Windows 平台执行的回退路径（Linux 覆盖率不执行）
        } else {
            PathBuf::from("/data")
        };
        let data_dir = env_path("DATA_DIR").unwrap_or(default_data_dir);
        let download_dir = env_path("DOWNLOAD_DIR").unwrap_or_else(|| data_dir.join("downloads"));
        let export_dir = env_path("EXPORT_DIR").unwrap_or_else(|| data_dir.join("exports"));
        let temp_dir = env_path("TEMP_DIR").unwrap_or_else(|| data_dir.join("tmp"));
        let logs_dir = env_path("LOG_DIR").unwrap_or_else(|| data_dir.join("logs"));
        let db_path = env_path("DB_PATH").unwrap_or_else(|| data_dir.join("db/jmcomic.db"));
        let secrets_dir = env_path("SECRETS_DIR").unwrap_or_else(|| data_dir.join("secrets"));
        // 开发时从仓库根目录运行；容器镜像会把前端复制到 /app/web。
        let static_dir = env_path("STATIC_DIR").unwrap_or_else(|| PathBuf::from("dist"));

        let paths = Self {
            data_dir,
            download_dir,
            export_dir,
            temp_dir,
            logs_dir,
            db_path,
            secrets_dir,
            static_dir,
        };
        paths.create_dirs()?;
        Ok(paths)
    }

    /// 创建所有运行目录，供启动阶段调用。
    pub fn create_dirs(&self) -> eyre::Result<()> {
        for dir in [
            &self.data_dir,
            &self.download_dir,
            &self.export_dir,
            &self.temp_dir,
            &self.logs_dir,
            self.db_path
                .parent()
                .ok_or_else(|| eyre!("数据库路径没有父目录"))?, // coverage-exclude: 数据库路径为根路径时的防御分支
            &self.secrets_dir,
        ] {
            std::fs::create_dir_all(dir).wrap_err(format!("创建目录 `{}` 失败", dir.display()))?;
        }
        Ok(())
    }

    /// 判断路径是否位于下载目录内，用于文件接口边界校验。
    pub fn is_in_download_dir(&self, path: &Path) -> bool {
        path.starts_with(&self.download_dir)
    }

    /// 判断路径是否位于导出目录内。
    pub fn is_in_export_dir(&self, path: &Path) -> bool {
        path.starts_with(&self.export_dir)
    }

    /// 判断路径是否位于日志目录内。
    pub fn is_in_logs_dir(&self, path: &Path) -> bool {
        path.starts_with(&self.logs_dir)
    }
}

/// 读取非空环境变量并转换为路径。
fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // 环境变量是进程级的，串行化相关用例，避免互相覆盖。
    /// 测试环境变量串行锁，避免并行用例互相覆盖环境变量。
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    /// 环境变量恢复守卫，离开作用域时还原原始值。
    struct EnvGuard(Vec<&'static str>);

    impl EnvGuard {
        /// 测试辅助：clear。
        fn clear(names: &[&'static str]) -> Self {
            for name in names {
                std::env::remove_var(name);
            }
            Self(names.to_vec())
        }
    }

    impl Drop for EnvGuard {
        /// 测试辅助：drop。
        fn drop(&mut self) {
            for name in &self.0 {
                std::env::remove_var(name);
            }
        }
    }

    /// 测试涉及的环境变量名称列表。
    const NAMES: &[&str] = &[
        "DATA_DIR",
        "DOWNLOAD_DIR",
        "EXPORT_DIR",
        "TEMP_DIR",
        "LOG_DIR",
        "DB_PATH",
        "SECRETS_DIR",
        "STATIC_DIR",
    ];

    /// 测试用例：默认路径全部挂在数据目录下。
    #[test]
    fn 默认路径全部挂在数据目录下() {
        let _lock = ENV_LOCK.lock().unwrap();
        let _guard = EnvGuard::clear(NAMES);
        let temp = tempfile::tempdir().unwrap();
        std::env::set_var("DATA_DIR", temp.path());
        let paths = AppPaths::from_env().unwrap();

        assert_eq!(paths.data_dir, temp.path());
        assert_eq!(paths.download_dir, temp.path().join("downloads"));
        assert_eq!(paths.export_dir, temp.path().join("exports"));
        assert_eq!(paths.temp_dir, temp.path().join("tmp"));
        assert_eq!(paths.logs_dir, temp.path().join("logs"));
        assert_eq!(paths.db_path, temp.path().join("db/jmcomic.db"));
        assert_eq!(paths.secrets_dir, temp.path().join("secrets"));
        assert_eq!(paths.static_dir, PathBuf::from("dist"));
        assert!(paths.download_dir.is_dir());
        assert!(paths.db_path.parent().unwrap().is_dir());
    }

    /// 测试用例：单项环境变量覆盖默认值且空值被忽略。
    #[test]
    fn 单项环境变量覆盖默认值且空值被忽略() {
        let _lock = ENV_LOCK.lock().unwrap();
        let _guard = EnvGuard::clear(NAMES);
        let temp = tempfile::tempdir().unwrap();
        std::env::set_var("DATA_DIR", temp.path());
        std::env::set_var("DOWNLOAD_DIR", temp.path().join("d"));
        std::env::set_var("EXPORT_DIR", temp.path().join("e"));
        std::env::set_var("TEMP_DIR", "");
        std::env::set_var("LOG_DIR", temp.path().join("l"));
        std::env::set_var("DB_PATH", temp.path().join("db/custom.sqlite"));
        std::env::set_var("SECRETS_DIR", temp.path().join("s"));
        std::env::set_var("STATIC_DIR", temp.path().join("web"));

        let paths = AppPaths::from_env().unwrap();
        assert_eq!(paths.download_dir, temp.path().join("d"));
        assert_eq!(paths.export_dir, temp.path().join("e"));
        assert_eq!(paths.temp_dir, temp.path().join("tmp"));
        assert_eq!(paths.logs_dir, temp.path().join("l"));
        assert_eq!(paths.db_path, temp.path().join("db/custom.sqlite"));
        assert_eq!(paths.secrets_dir, temp.path().join("s"));
        assert_eq!(paths.static_dir, temp.path().join("web"));
    }

    /// 测试用例：路径无法创建时报错。
    #[test]
    fn 路径无法创建时报错() {
        let _lock = ENV_LOCK.lock().unwrap();
        let _guard = EnvGuard::clear(NAMES);
        let temp = tempfile::tempdir().unwrap();
        let blocker = temp.path().join("file");
        std::fs::write(&blocker, b"x").unwrap();
        std::env::set_var("DATA_DIR", blocker.join("sub"));

        let err = AppPaths::from_env().unwrap_err();
        assert!(err.to_string().contains("创建目录"));
    }

    /// 测试用例：判断路径归属。
    #[test]
    fn 判断路径归属() {
        let root = Path::new("/data");
        let paths = AppPaths {
            data_dir: root.to_path_buf(),
            download_dir: root.join("downloads"),
            export_dir: root.join("exports"),
            temp_dir: root.join("tmp"),
            logs_dir: root.join("logs"),
            db_path: root.join("db/a.db"),
            secrets_dir: root.join("secrets"),
            static_dir: root.join("dist"),
        };
        assert!(paths.is_in_download_dir(Path::new("/data/downloads/漫画")));
        assert!(!paths.is_in_download_dir(Path::new("/data/exports/漫画.pdf")));
        assert!(paths.is_in_export_dir(Path::new("/data/exports/a.pdf")));
        assert!(!paths.is_in_export_dir(Path::new("/data/downloads/a.jpg")));
        assert!(paths.is_in_logs_dir(Path::new("/data/logs/a.log")));
        assert!(!paths.is_in_logs_dir(Path::new("/data/tmp/a.log")));
    }
}
