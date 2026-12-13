use std::path::{Path, PathBuf};

use crate::{
    paths::AppPaths,
    types::{DownloadFormat, LogLevel, ProxyMode},
};
use serde::{Deserialize, Serialize};
use specta::Type;

const API_DOMAIN_1: &str = "www.cdnzack.cc";
const API_DOMAIN_2: &str = "www.cdnhth.cc";
const API_DOMAIN_3: &str = "www.cdnhth.net";
const API_DOMAIN_4: &str = "www.cdnbea.net";
const API_DOMAIN_5: &str = "www.cdn-mspjmapiproxy.xyz";

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub username: String,
    pub password: String,
    pub download_dir: PathBuf,
    pub export_dir: PathBuf,
    pub download_format: DownloadFormat,
    pub dir_fmt: String,
    pub proxy_mode: ProxyMode,
    pub proxy_host: String,
    pub proxy_port: u16,
    pub enable_file_logger: bool,
    /// 日志级别，同时控制文件日志、控制台日志和前端实时日志
    pub log_level: LogLevel,
    pub chapter_concurrency: usize,
    pub chapter_download_interval_sec: u64,
    pub img_concurrency: usize,
    pub img_download_interval_sec: u64,
    pub download_all_favorites_interval_sec: u64,
    pub update_downloaded_comics_interval_sec: u64,
    /// 下载目录扫描结果缓存有效期，单位秒；0 表示每次都重新扫描
    pub dir_scan_cache_ttl_sec: u64,
    pub api_domain_mode: ApiDomainMode,
    pub custom_api_domain: String,
    pub should_download_cover: bool,
    /// 目录名简繁转换
    pub dir_name_normalization: DirNameNormalization,
    pub create_pdf_concurrency: usize,
    pub enable_merge_pdf: bool,
    /// 导出跳过模式
    pub export_skip_mode: ExportSkipMode,
    /// 最终 PDF/CBZ 自动清理天数；0 表示不自动清理
    #[serde(default)]
    pub export_retention_days: u64,
    /// 维护任务间隔，默认每天一次
    #[serde(default = "default_maintenance_interval_hours")]
    pub maintenance_interval_hours: u64,
    /// 无主临时目录保留小时数
    #[serde(default = "default_orphan_temp_retention_hours")]
    pub orphan_temp_retention_hours: u64,
    /// 文件日志保留天数
    #[serde(default = "default_log_retention_days")]
    pub log_retention_days: u64,
    /// 导出临时 ZIP 过期分钟数
    #[serde(default = "default_download_temp_zip_ttl_minutes")]
    pub download_temp_zip_ttl_minutes: u64,
}

impl Config {
    pub fn default_for(paths: &AppPaths) -> Self {
        let cpu_core_num = std::thread::available_parallelism()
            .map(std::num::NonZero::get)
            .unwrap_or(1);

        Config {
            username: String::new(),
            password: String::new(),
            download_dir: paths.download_dir.clone(),
            export_dir: paths.export_dir.clone(),
            download_format: DownloadFormat::default(),
            dir_fmt: "{comic_title}/{chapter_title}".to_string(),
            proxy_mode: ProxyMode::default(),
            proxy_host: "127.0.0.1".to_string(),
            proxy_port: 7890,
            enable_file_logger: true,
            log_level: LogLevel::default(),
            chapter_concurrency: 3,
            chapter_download_interval_sec: 0,
            img_concurrency: 20,
            img_download_interval_sec: 0,
            download_all_favorites_interval_sec: 0,
            update_downloaded_comics_interval_sec: 0,
            dir_scan_cache_ttl_sec: 30,
            api_domain_mode: ApiDomainMode::Domain2,
            custom_api_domain: API_DOMAIN_2.to_string(),
            should_download_cover: true,
            dir_name_normalization: DirNameNormalization::default(),
            create_pdf_concurrency: cpu_core_num,
            enable_merge_pdf: true,
            export_skip_mode: ExportSkipMode::default(),
            export_retention_days: 0,
            maintenance_interval_hours: default_maintenance_interval_hours(),
            orphan_temp_retention_hours: default_orphan_temp_retention_hours(),
            log_retention_days: default_log_retention_days(),
            download_temp_zip_ttl_minutes: default_download_temp_zip_ttl_minutes(),
        }
    }

    /// 从数据库中的 JSON 恢复配置；缺失字段用当前版本默认值补齐。
    pub fn from_json(config_string: &str, paths: &AppPaths) -> Self {
        let default_config = Config::default_for(paths);
        let Ok(mut json_value) = serde_json::from_str::<serde_json::Value>(config_string) else {
            return default_config;
        };
        let serde_json::Value::Object(ref mut map) = json_value else {
            return default_config;
        };
        let Ok(default_config_value) = serde_json::to_value(&default_config) else {
            return default_config;
        };
        let serde_json::Value::Object(default_map) = default_config_value else {
            return default_config;
        };
        for (key, value) in default_map {
            map.entry(key).or_insert(value);
        }
        serde_json::from_value(json_value).unwrap_or(default_config)
    }

    pub fn to_json(&self) -> eyre::Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    /// 下载和导出目录只由部署环境变量决定，数据库中的旧值不能覆盖。
    pub fn apply_paths(&mut self, paths: &AppPaths) {
        self.download_dir = paths.download_dir.clone();
        self.export_dir = paths.export_dir.clone();
    }

    pub fn get_api_domain(&self) -> String {
        match self.api_domain_mode {
            ApiDomainMode::Domain1 => API_DOMAIN_1.to_string(),
            ApiDomainMode::Domain2 => API_DOMAIN_2.to_string(),
            ApiDomainMode::Domain3 => API_DOMAIN_3.to_string(),
            ApiDomainMode::Domain4 => API_DOMAIN_4.to_string(),
            ApiDomainMode::Domain5 => API_DOMAIN_5.to_string(),
            ApiDomainMode::Custom => self.custom_api_domain.clone(),
        }
    }

    pub fn get_api_domains(&self) -> Vec<String> {
        let mut domains = vec![self.get_api_domain()];
        if self.api_domain_mode != ApiDomainMode::Custom {
            for domain in [
                API_DOMAIN_1,
                API_DOMAIN_2,
                API_DOMAIN_3,
                API_DOMAIN_4,
                API_DOMAIN_5,
            ] {
                if domains[0] != domain {
                    domains.push(domain.to_string());
                }
            }
        }
        domains
    }

    #[allow(dead_code)]
    pub fn default_for_dir(dir: &Path) -> Self {
        let paths = AppPaths {
            data_dir: dir.to_path_buf(),
            download_dir: dir.join("downloads"),
            export_dir: dir.join("exports"),
            temp_dir: dir.join("tmp"),
            logs_dir: dir.join("logs"),
            db_path: dir.join("db/jmcomic.db"),
            secrets_dir: dir.join("secrets"),
            static_dir: dir.join("dist"),
        };
        Self::default_for(&paths)
    }
}

fn default_maintenance_interval_hours() -> u64 {
    24
}
fn default_orphan_temp_retention_hours() -> u64 {
    24
}
fn default_log_retention_days() -> u64 {
    30
}
fn default_download_temp_zip_ttl_minutes() -> u64 {
    60
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum ApiDomainMode {
    Domain1,
    #[default]
    Domain2,
    Domain3,
    Domain4,
    Domain5,
    Custom,
}

/// 目录名简繁转换
#[derive(Default, Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Type)]
pub enum DirNameNormalization {
    /// 不转换
    #[default]
    Disabled,
    /// 繁体字 → 简体字
    Simplified,
    /// 简体字 → 繁体字
    Traditional,
}

/// 导出跳过模式
#[derive(Default, Debug, Copy, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum ExportSkipMode {
    /// 每次重新导出所有章节
    #[default]
    None,
    /// 跳过本地已存在的导出文件
    SkipExisting,
    /// 跳过曾导出过的章节（即使本地文件已删除）
    SkipExported,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_domains_start_with_manual_selection_and_appear_once() {
        for (mode, selected) in [
            (ApiDomainMode::Domain1, API_DOMAIN_1),
            (ApiDomainMode::Domain2, API_DOMAIN_2),
            (ApiDomainMode::Domain3, API_DOMAIN_3),
            (ApiDomainMode::Domain4, API_DOMAIN_4),
            (ApiDomainMode::Domain5, API_DOMAIN_5),
        ] {
            let mut config = Config::default_for_dir(Path::new("."));
            config.api_domain_mode = mode;
            let domains = config.get_api_domains();
            assert_eq!(domains[0], selected);
            assert_eq!(domains.len(), 5);
            for domain in [
                API_DOMAIN_1,
                API_DOMAIN_2,
                API_DOMAIN_3,
                API_DOMAIN_4,
                API_DOMAIN_5,
            ] {
                assert_eq!(
                    domains
                        .iter()
                        .filter(|candidate| *candidate == domain)
                        .count(),
                    1
                );
            }
        }
    }

    #[test]
    fn custom_domain_does_not_add_built_in_fallbacks() {
        let mut config = Config::default_for_dir(Path::new("."));
        config.api_domain_mode = ApiDomainMode::Custom;
        config.custom_api_domain = "api.example.test".to_string();
        assert_eq!(config.get_api_domains(), vec!["api.example.test"]);
    }

    #[test]
    fn performance_config_defaults_and_serialized_names() {
        let config = Config::default_for_dir(Path::new("."));
        assert_eq!(config.log_level, LogLevel::Debug);
        assert_eq!(config.dir_scan_cache_ttl_sec, 30);

        let value = serde_json::to_value(&config).unwrap();
        assert_eq!(value["logLevel"], "DEBUG");
        assert_eq!(value["dirScanCacheTtlSec"], 30);
    }
}
