use std::path::{Path, PathBuf};

use eyre::{WrapErr, eyre};

/// 服务端所有可写目录。路径只从环境变量读取，前端不能提交任意服务器路径。
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub download_dir: PathBuf,
    pub export_dir: PathBuf,
    pub temp_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub db_path: PathBuf,
    pub secrets_dir: PathBuf,
    pub static_dir: PathBuf,
}

impl AppPaths {
    pub fn from_env() -> eyre::Result<Self> {
        let default_data_dir = if cfg!(windows) {
            PathBuf::from("./data")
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

    pub fn create_dirs(&self) -> eyre::Result<()> {
        for dir in [
            &self.data_dir,
            &self.download_dir,
            &self.export_dir,
            &self.temp_dir,
            &self.logs_dir,
            self.db_path
                .parent()
                .ok_or_else(|| eyre!("数据库路径没有父目录"))?,
            &self.secrets_dir,
        ] {
            std::fs::create_dir_all(dir)
                .wrap_err(format!("创建目录 `{}` 失败", dir.display()))?;
        }
        Ok(())
    }

    pub fn is_in_download_dir(&self, path: &Path) -> bool {
        path.starts_with(&self.download_dir)
    }

    pub fn is_in_export_dir(&self, path: &Path) -> bool {
        path.starts_with(&self.export_dir)
    }

    pub fn is_in_logs_dir(&self, path: &Path) -> bool {
        path.starts_with(&self.logs_dir)
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}
