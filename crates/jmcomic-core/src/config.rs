//! 运行配置、默认值、归一化与 API 域名选择。

use std::path::{Path, PathBuf};

use crate::{
    paths::AppPaths,
    types::{DownloadFormat, LogLevel, ProxyMode},
};
use serde::{Deserialize, Serialize};
use specta::Type;

/// 内置 API 域名一，作为默认线路候选。
const API_DOMAIN_1: &str = "www.cdnzack.cc";
/// 内置 API 域名二，作为默认线路候选。
const API_DOMAIN_2: &str = "www.cdnhth.cc";
/// 内置 API 域名三，作为默认线路候选。
const API_DOMAIN_3: &str = "www.cdnhth.net";
/// 内置 API 域名四，作为默认线路候选。
const API_DOMAIN_4: &str = "www.cdnbea.net";
/// 内置 API 域名五，作为默认线路候选。
const API_DOMAIN_5: &str = "www.cdn-mspjmapiproxy.xyz";

/// 应用运行配置；所有字段都会持久化到 SQLite，并在服务端归一化。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// 用户名。
    pub username: String,
    /// 密码。
    pub password: String,
    /// 下载根目录。
    pub download_dir: PathBuf,
    /// 导出根目录。
    pub export_dir: PathBuf,
    /// 下载图片格式。
    pub download_format: DownloadFormat,
    /// 目录命名格式。
    pub dir_fmt: String,
    /// 代理模式。
    pub proxy_mode: ProxyMode,
    /// 代理主机。
    pub proxy_host: String,
    /// 代理端口。
    pub proxy_port: u16,
    /// 是否启用文件日志。
    pub enable_file_logger: bool,
    /// 日志级别，同时控制文件日志、控制台日志和前端实时日志
    pub log_level: LogLevel,
    /// 章节下载并发数。
    pub chapter_concurrency: usize,
    /// 章节下载间隔秒数。
    pub chapter_download_interval_sec: u64,
    /// 图片下载并发数。
    pub img_concurrency: usize,
    /// 图片下载间隔秒数。
    pub img_download_interval_sec: u64,
    /// 一键下载收藏夹的间隔秒数。
    pub download_all_favorites_interval_sec: u64,
    /// 更新库存任务的间隔秒数。
    pub update_downloaded_comics_interval_sec: u64,
    /// 下载目录扫描结果缓存有效期，单位秒；0 表示每次都重新扫描
    pub dir_scan_cache_ttl_sec: u64,
    /// API 域名选择模式。
    pub api_domain_mode: ApiDomainMode,
    /// 自定义 API 域名。
    pub custom_api_domain: String,
    /// 是否下载封面。
    pub should_download_cover: bool,
    /// 目录名简繁转换
    pub dir_name_normalization: DirNameNormalization,
    /// PDF 创建并发数。
    pub create_pdf_concurrency: usize,
    /// 是否合并 PDF。
    pub enable_merge_pdf: bool,
    /// 导出跳过模式
    pub export_skip_mode: ExportSkipMode,
    /// 最终 PDF/CBZ 自动清理天数；0 表示不自动清理
    #[serde(default)]
    pub export_retention_days: u64,
    /// 是否启用自动定时备份数据库与加密密钥
    #[serde(default)]
    pub auto_backup_enabled: bool,
    /// 自动备份间隔小时数
    #[serde(default = "default_auto_backup_interval_hours")]
    pub auto_backup_interval_hours: u64,
    /// 自动备份最多保留份数
    #[serde(default = "default_auto_backup_retention_count")]
    pub auto_backup_retention_count: usize,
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
    /// 阅读时是否把图片转成浏览器更容易复用的格式。默认关闭，避免低配 NAS 被转码占满 CPU。
    #[serde(default)]
    pub reader_image_transcode_enabled: bool,
    /// 阅读图片转码目标；`Auto` 会按浏览器 Accept 和源格式选择更合适的格式。
    #[serde(default)]
    pub reader_image_transcode_format: ReaderImageTranscodeFormat,
    /// JPEG 转码质量；WebP/PNG 为无损编码，不使用该值。
    #[serde(default = "default_reader_image_quality")]
    pub reader_image_quality: u8,
    /// 检查已下载漫画更新的间隔秒数：每检查一本之间等待多久，避免短时间大量请求上游。
    #[serde(default = "default_comic_update_check_delay_sec")]
    pub comic_update_check_delay_sec: u64,
    /// 同一本漫画两次检查之间的最短间隔小时数，未到期的一律跳过。
    #[serde(default = "default_comic_update_check_min_interval_hours")]
    pub comic_update_check_min_interval_hours: u64,
    /// 单次检查最多处理多少本漫画；按最久未检查优先轮转，避免一次性扫全库。
    #[serde(default = "default_comic_update_check_batch_size")]
    pub comic_update_check_batch_size: usize,
    /// 两次手动检查之间的冷却分钟数，防止连续点击把请求打满。
    #[serde(default = "default_comic_update_check_cooldown_minutes")]
    pub comic_update_check_cooldown_minutes: u64,
    /// 自动检查间隔小时数；0 表示只在手动触发时检查。
    #[serde(default)]
    pub comic_update_check_auto_hours: u64,
    /// 阅读图片缓存保留小时数；维护任务按最后访问时间清理。
    #[serde(default = "default_reader_image_cache_ttl_hours")]
    pub reader_image_cache_ttl_hours: u64,
    /// 阅读图片缓存上限 MB；0 表示不限制。
    #[serde(default = "default_reader_image_cache_max_mb")]
    pub reader_image_cache_max_mb: u64,
    /// 单张图片允许转码的最大像素数，单位百万像素；超过则直接返回原图，防止低内存设备 OOM。
    #[serde(default = "default_reader_image_max_pixels_megapixels")]
    pub reader_image_max_pixels_megapixels: u64,
}

impl Config {
    /// 按 CPU 核心数和目录路径生成默认配置。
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
            // PDF 导出每章都会把整章图片压缩流保存在内存中；默认限制在 8 个线程，
            // 避免 32/64 核机器上一次导出就开出过多线程和内存峰值。
            create_pdf_concurrency: cpu_core_num.min(8),
            enable_merge_pdf: true,
            export_skip_mode: ExportSkipMode::default(),
            export_retention_days: 0,
            auto_backup_enabled: false,
            auto_backup_interval_hours: default_auto_backup_interval_hours(),
            auto_backup_retention_count: default_auto_backup_retention_count(),
            maintenance_interval_hours: default_maintenance_interval_hours(),
            orphan_temp_retention_hours: default_orphan_temp_retention_hours(),
            log_retention_days: default_log_retention_days(),
            download_temp_zip_ttl_minutes: default_download_temp_zip_ttl_minutes(),
            comic_update_check_delay_sec: default_comic_update_check_delay_sec(),
            comic_update_check_min_interval_hours: default_comic_update_check_min_interval_hours(),
            comic_update_check_batch_size: default_comic_update_check_batch_size(),
            comic_update_check_cooldown_minutes: default_comic_update_check_cooldown_minutes(),
            comic_update_check_auto_hours: 0,
            reader_image_transcode_enabled: false,
            reader_image_transcode_format: ReaderImageTranscodeFormat::default(),
            reader_image_quality: default_reader_image_quality(),
            reader_image_cache_ttl_hours: default_reader_image_cache_ttl_hours(),
            reader_image_cache_max_mb: default_reader_image_cache_max_mb(),
            reader_image_max_pixels_megapixels: default_reader_image_max_pixels_megapixels(),
        }
    }

    /// 应用低配 NAS / ARM 设备预设：压低并发、关闭图片转码并收紧缓存上限。
    ///
    /// 由部署环境变量 `LOW_RESOURCE_MODE=true` 触发，在归一化之后执行；
    /// 只收紧不超过上限的参数，用户已设置得更保守时保持原值。
    pub fn apply_low_resource_preset(&mut self) {
        self.chapter_concurrency = self.chapter_concurrency.min(2);
        self.img_concurrency = self.img_concurrency.min(4);
        self.create_pdf_concurrency = self.create_pdf_concurrency.min(1);
        // 目录扫描缓存至少保留 60 秒，减少低配设备反复遍历大库存。
        self.dir_scan_cache_ttl_sec = self.dir_scan_cache_ttl_sec.max(60);
        self.reader_image_transcode_enabled = false;
        self.reader_image_max_pixels_megapixels = self.reader_image_max_pixels_megapixels.min(24);
        if self.reader_image_cache_max_mb == 0 || self.reader_image_cache_max_mb > 256 {
            self.reader_image_cache_max_mb = 256;
        }
        self.comic_update_check_batch_size = self.comic_update_check_batch_size.min(10);
        self.comic_update_check_delay_sec = self.comic_update_check_delay_sec.max(10);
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
            return default_config; // coverage-exclude: 默认配置序列化不会失败，不可达防御分支
        };
        let serde_json::Value::Object(default_map) = default_config_value else {
            return default_config; // coverage-exclude: 默认配置结构固定为对象，不可达防御分支
        };
        for (key, value) in default_map {
            map.entry(key).or_insert(value);
        }
        serde_json::from_value(json_value).unwrap_or(default_config)
    }

    /// 把配置序列化为 JSON。
    pub fn to_json(&self) -> eyre::Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    /// 下载和导出目录只由部署环境变量决定，数据库中的旧值不能覆盖。
    pub fn apply_paths(&mut self, paths: &AppPaths) {
        self.download_dir = paths.download_dir.clone();
        self.export_dir = paths.export_dir.clone();
    }

    /// 把配置收敛到可用范围。
    ///
    /// 前端只是普通输入框，任何非法值都会直接进入数据库：
    /// 并发数为 0 会让 `Semaphore` 永远拿不到许可，下载和导出就此卡死；
    /// 间隔过大则会让任务看起来毫无进展。这里在服务端统一兜底，
    /// 保证即使绕过页面直接调用接口也不会把实例调坏。
    pub fn normalize(&mut self) {
        /// 章节与图片并发的统一上限，防止配置过大压垮低配设备。
        const MAX_CONCURRENCY: usize = 256;

        self.username = self.username.trim().to_string();
        self.chapter_concurrency = self.chapter_concurrency.clamp(1, MAX_CONCURRENCY);
        self.img_concurrency = self.img_concurrency.clamp(1, MAX_CONCURRENCY);
        self.create_pdf_concurrency = self.create_pdf_concurrency.clamp(1, MAX_CONCURRENCY);
        self.chapter_download_interval_sec = self.chapter_download_interval_sec.min(3600);
        self.img_download_interval_sec = self.img_download_interval_sec.min(3600);
        self.download_all_favorites_interval_sec =
            self.download_all_favorites_interval_sec.min(3600);
        self.update_downloaded_comics_interval_sec =
            self.update_downloaded_comics_interval_sec.min(3600);
        self.dir_scan_cache_ttl_sec = self.dir_scan_cache_ttl_sec.min(3600);
        self.export_retention_days = self.export_retention_days.min(3650);
        self.auto_backup_interval_hours = self.auto_backup_interval_hours.clamp(1, 720);
        self.auto_backup_retention_count = self.auto_backup_retention_count.clamp(1, 60);
        self.maintenance_interval_hours = self.maintenance_interval_hours.clamp(1, 168);
        self.orphan_temp_retention_hours = self.orphan_temp_retention_hours.clamp(1, 720);
        self.log_retention_days = self.log_retention_days.clamp(1, 3650);
        self.download_temp_zip_ttl_minutes = self.download_temp_zip_ttl_minutes.clamp(1, 1440);
        self.reader_image_quality = self.reader_image_quality.clamp(1, 100);
        self.reader_image_cache_ttl_hours = self.reader_image_cache_ttl_hours.clamp(1, 8760);
        self.reader_image_cache_max_mb = self.reader_image_cache_max_mb.min(10_240);
        self.reader_image_max_pixels_megapixels =
            self.reader_image_max_pixels_megapixels.clamp(1, 200);
        self.comic_update_check_delay_sec = self.comic_update_check_delay_sec.clamp(1, 600);
        self.comic_update_check_min_interval_hours =
            self.comic_update_check_min_interval_hours.clamp(1, 720);
        self.comic_update_check_batch_size = self.comic_update_check_batch_size.clamp(1, 200);
        self.comic_update_check_cooldown_minutes =
            self.comic_update_check_cooldown_minutes.min(1440);
        self.comic_update_check_auto_hours = self.comic_update_check_auto_hours.min(168);

        if self.proxy_port == 0 {
            self.proxy_port = 7890;
        }
        if self.dir_fmt.trim().is_empty() {
            self.dir_fmt = "{comic_title}/{chapter_title}".to_string();
        }
        if self.api_domain_mode == ApiDomainMode::Custom {
            // 用户经常直接粘贴完整 URL。保留协议（自建 http 反代需要它），
            // 只取 origin 部分，避免把用户粘贴的路径拼到接口路径前面。
            let raw = self.custom_api_domain.trim().to_string();
            let (scheme, rest) =
                if let Some(rest) = raw.strip_prefix("https://").map(str::to_string) {
                    ("https://", rest)
                } else if let Some(rest) = raw.strip_prefix("http://").map(str::to_string) {
                    ("http://", rest)
                } else {
                    ("", raw.clone())
                };
            let host = rest.split('/').next().unwrap_or("").trim().to_string();
            self.custom_api_domain = format!("{scheme}{host}");
            if host.is_empty() {
                self.api_domain_mode = ApiDomainMode::Domain2;
                self.custom_api_domain = API_DOMAIN_2.to_string();
            }
        }
    }

    /// 返回当前选中的 API 主域名。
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

    /// 返回主域名加内置备用域名，供故障转移使用。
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

    /// 为指定数据目录构造默认配置，主要供测试和工具使用。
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

/// 默认维护任务间隔（小时）。
fn default_maintenance_interval_hours() -> u64 {
    24
}
/// 默认自动备份间隔（小时）。
fn default_auto_backup_interval_hours() -> u64 {
    24
}
/// 默认自动备份保留份数。
fn default_auto_backup_retention_count() -> usize {
    7
}
/// 默认孤儿临时目录保留时长（小时）。
fn default_orphan_temp_retention_hours() -> u64 {
    24
}
/// 默认日志保留天数。
fn default_log_retention_days() -> u64 {
    30
}
/// 默认检查更新时每本之间的间隔秒数。
fn default_comic_update_check_delay_sec() -> u64 {
    6
}
/// 默认同一本漫画的检查间隔小时数。
fn default_comic_update_check_min_interval_hours() -> u64 {
    12
}
/// 默认单次检查处理的漫画本数。
fn default_comic_update_check_batch_size() -> usize {
    20
}
/// 默认两次手动检查之间的冷却分钟数。
fn default_comic_update_check_cooldown_minutes() -> u64 {
    10
}
/// 默认下载临时 ZIP 保留分钟数。
fn default_download_temp_zip_ttl_minutes() -> u64 {
    60
}
/// 默认阅读图片转码质量。
fn default_reader_image_quality() -> u8 {
    82
}
/// 默认阅读图片缓存有效期（小时）。
fn default_reader_image_cache_ttl_hours() -> u64 {
    24
}
/// 默认阅读图片缓存上限（MB）。
fn default_reader_image_cache_max_mb() -> u64 {
    512
}
/// 默认阅读图片最大像素数（百万像素）。
fn default_reader_image_max_pixels_megapixels() -> u64 {
    48
}

/// JM API 域名选择模式；内置五个域名并支持自定义。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum ApiDomainMode {
    /// 内置域名一。
    Domain1,
    #[default]
    /// 内置域名二。
    Domain2,
    /// 内置域名三。
    Domain3,
    /// 内置域名四。
    Domain4,
    /// 内置域名五。
    Domain5,
    /// 自定义域名。
    Custom,
}

/// 目录名简繁转换
/// 下载目录名的简繁转换策略。
#[derive(Default, Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Type)]
pub enum DirNameNormalization {
    /// 不转换
    /// 繁体字 → 简体字
    /// 简体字 → 繁体字
    #[default]
    Disabled,
    /// 简体中文。
    Simplified,
    /// 繁体中文。
    Traditional,
}

/// 导出跳过模式
/// 整本导出时的跳过策略。
#[derive(Default, Debug, Copy, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum ExportSkipMode {
    /// 每次重新导出所有章节
    /// 跳过本地已存在的导出文件
    /// 跳过曾导出过的章节（即使本地文件已删除）
    #[default]
    None,
    /// 跳过已存在文件。
    SkipExisting,
    /// 跳过已导出章节。
    SkipExported,
}

/// 阅读图片转码目标。
/// 阅读图片转码目标格式。
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum ReaderImageTranscodeFormat {
    /// 按浏览器 Accept 和源格式自动选择；不保证一定比原图小。
    /// 有损 JPEG，编码最快，适合照片型页面。
    /// 无损 WebP，适合带透明或线条型页面，编码比 JPEG 慢。
    /// 无损 PNG，通常只用于需要保留原像素的场景。
    #[default]
    Auto,
    /// JPEG 格式。
    Jpeg,
    /// WebP 格式。
    Webp,
    /// PNG 格式。
    Png,
}

impl ReaderImageTranscodeFormat {
    /// 返回用于缓存目录/文件名的稳定短标识。
    pub fn cache_key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Jpeg => "jpeg",
            Self::Webp => "webp",
            Self::Png => "png",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试辅助：built in domains start with manual selection and appear once。
    #[test]
    fn built_in_domains_start_with_manual_selection_and_appear_once() {
        for (mode, selected) in [
            (ApiDomainMode::Domain1, API_DOMAIN_1),
            (ApiDomainMode::Domain2, API_DOMAIN_2),
            (ApiDomainMode::Domain3, API_DOMAIN_3),
            (ApiDomainMode::Domain4, API_DOMAIN_4),
            (ApiDomainMode::Domain5, API_DOMAIN_5),
        ] {
            let base = std::env::temp_dir();
            let paths = AppPaths {
                data_dir: base.join("cfg-data"),
                download_dir: base.join("cfg-downloads"),
                export_dir: base.join("cfg-exports"),
                temp_dir: base.join("cfg-tmp"),
                logs_dir: base.join("cfg-logs"),
                db_path: base.join("cfg-data/jmcomic.db"),
                secrets_dir: base.join("cfg-data/secrets"),
                static_dir: base.join("cfg-static"),
            };
            let mut config = Config::default_for(&paths);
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

    /// 测试辅助：custom domain does not add built in fallbacks。
    #[test]
    fn custom_domain_does_not_add_built_in_fallbacks() {
        let base = std::env::temp_dir();
        let paths = AppPaths {
            data_dir: base.join("cfg-data"),
            download_dir: base.join("cfg-downloads"),
            export_dir: base.join("cfg-exports"),
            temp_dir: base.join("cfg-tmp"),
            logs_dir: base.join("cfg-logs"),
            db_path: base.join("cfg-data/jmcomic.db"),
            secrets_dir: base.join("cfg-data/secrets"),
            static_dir: base.join("cfg-static"),
        };
        let mut config = Config::default_for(&paths);
        config.api_domain_mode = ApiDomainMode::Custom;
        config.custom_api_domain = "api.example.test".to_string();
        assert_eq!(config.get_api_domains(), vec!["api.example.test"]);
    }

    /// 测试辅助：performance config defaults and serialized names。
    #[test]
    fn performance_config_defaults_and_serialized_names() {
        let config = Config::default_for_dir(Path::new("."));
        assert_eq!(config.log_level, LogLevel::Debug);
        assert_eq!(config.dir_scan_cache_ttl_sec, 30);
        assert!(!config.reader_image_transcode_enabled);
        assert_eq!(config.reader_image_cache_ttl_hours, 24);

        let value = serde_json::to_value(&config).unwrap();
        assert_eq!(value["logLevel"], "DEBUG");
        assert_eq!(value["dirScanCacheTtlSec"], 30);
        assert_eq!(value["readerImageTranscodeFormat"], "Auto");
        assert_eq!(value["readerImageCacheTtlHours"], 24);
    }

    /// 低配资源预设会压低并发和缓存上限，已更保守的设置保持不变。
    #[test]
    fn low_resource_preset_clamps_aggressive_values() {
        let base = std::env::temp_dir();
        let paths = AppPaths {
            data_dir: base.join("cfg-data"),
            download_dir: base.join("cfg-downloads"),
            export_dir: base.join("cfg-exports"),
            temp_dir: base.join("cfg-tmp"),
            logs_dir: base.join("cfg-logs"),
            db_path: base.join("cfg-data/jmcomic.db"),
            secrets_dir: base.join("cfg-data/secrets"),
            static_dir: base.join("cfg-static"),
        };
        let mut config = Config::default_for(&paths);
        config.normalize();
        config.reader_image_transcode_enabled = true;
        config.chapter_concurrency = 256;
        config.img_concurrency = 256;
        config.create_pdf_concurrency = 8;
        config.dir_scan_cache_ttl_sec = 0;
        config.reader_image_cache_max_mb = 0;
        config.reader_image_max_pixels_megapixels = 200;
        config.comic_update_check_batch_size = 200;
        config.comic_update_check_delay_sec = 1;

        config.apply_low_resource_preset();

        assert_eq!(config.chapter_concurrency, 2);
        assert_eq!(config.img_concurrency, 4);
        assert_eq!(config.create_pdf_concurrency, 1);
        assert_eq!(config.dir_scan_cache_ttl_sec, 60);
        assert!(!config.reader_image_transcode_enabled);
        assert_eq!(config.reader_image_cache_max_mb, 256);
        assert_eq!(config.reader_image_max_pixels_megapixels, 24);
        assert_eq!(config.comic_update_check_batch_size, 10);
        assert_eq!(config.comic_update_check_delay_sec, 10);

        // 已设置得更保守的值不被放宽。
        config.chapter_concurrency = 1;
        config.img_concurrency = 2;
        config.dir_scan_cache_ttl_sec = 120;
        config.reader_image_cache_max_mb = 64;
        config.reader_image_max_pixels_megapixels = 12;
        config.comic_update_check_batch_size = 5;
        config.comic_update_check_delay_sec = 30;
        config.apply_low_resource_preset();
        assert_eq!(config.chapter_concurrency, 1);
        assert_eq!(config.img_concurrency, 2);
        assert_eq!(config.dir_scan_cache_ttl_sec, 120);
        assert_eq!(config.reader_image_cache_max_mb, 64);
        assert_eq!(config.reader_image_max_pixels_megapixels, 12);
        assert_eq!(config.comic_update_check_batch_size, 5);
        assert_eq!(config.comic_update_check_delay_sec, 30);
    }

    /// 测试辅助：normalize clamps invalid values。
    #[test]
    fn normalize_clamps_invalid_values() {
        let base = std::env::temp_dir();
        let paths = AppPaths {
            data_dir: base.join("cfg-data"),
            download_dir: base.join("cfg-downloads"),
            export_dir: base.join("cfg-exports"),
            temp_dir: base.join("cfg-tmp"),
            logs_dir: base.join("cfg-logs"),
            db_path: base.join("cfg-data/jmcomic.db"),
            secrets_dir: base.join("cfg-data/secrets"),
            static_dir: base.join("cfg-static"),
        };
        let mut config = Config::default_for(&paths);
        config.chapter_concurrency = 0;
        config.img_concurrency = 0;
        config.create_pdf_concurrency = 0;
        config.dir_fmt = "   ".to_string();
        config.proxy_port = 0;
        config.maintenance_interval_hours = 0;
        config.download_temp_zip_ttl_minutes = 0;
        config.reader_image_quality = 0;
        config.reader_image_cache_ttl_hours = 0;
        config.reader_image_max_pixels_megapixels = 0;
        config.comic_update_check_delay_sec = 0;
        config.comic_update_check_min_interval_hours = 0;
        config.comic_update_check_batch_size = 0;
        config.comic_update_check_auto_hours = 1000;

        config.normalize();

        assert_eq!(config.chapter_concurrency, 1);
        assert_eq!(config.img_concurrency, 1);
        assert_eq!(config.create_pdf_concurrency, 1);
        assert_eq!(config.dir_fmt, "{comic_title}/{chapter_title}");
        assert_eq!(config.proxy_port, 7890);
        assert_eq!(config.maintenance_interval_hours, 1);
        assert_eq!(config.download_temp_zip_ttl_minutes, 1);
        assert_eq!(config.reader_image_quality, 1);
        assert_eq!(config.reader_image_cache_ttl_hours, 1);
        assert_eq!(config.reader_image_max_pixels_megapixels, 1);
        assert_eq!(config.comic_update_check_delay_sec, 1);
        assert_eq!(config.comic_update_check_min_interval_hours, 1);
        assert_eq!(config.comic_update_check_batch_size, 1);
        assert_eq!(config.comic_update_check_auto_hours, 168);
    }

    /// 检查更新相关配置有保守的默认值，避免默认就把上游打满。
    #[test]
    fn comic_update_check_defaults_are_conservative() {
        let config = Config::default_for_dir(Path::new("."));
        assert_eq!(config.comic_update_check_delay_sec, 6);
        assert_eq!(config.comic_update_check_min_interval_hours, 12);
        assert_eq!(config.comic_update_check_batch_size, 20);
        assert_eq!(config.comic_update_check_cooldown_minutes, 10);
        assert_eq!(config.comic_update_check_auto_hours, 0);
    }

    /// 测试辅助：normalize keeps host only for custom domain。
    #[test]
    fn normalize_keeps_host_only_for_custom_domain() {
        let base = std::env::temp_dir();
        let paths = AppPaths {
            data_dir: base.join("cfg-data"),
            download_dir: base.join("cfg-downloads"),
            export_dir: base.join("cfg-exports"),
            temp_dir: base.join("cfg-tmp"),
            logs_dir: base.join("cfg-logs"),
            db_path: base.join("cfg-data/jmcomic.db"),
            secrets_dir: base.join("cfg-data/secrets"),
            static_dir: base.join("cfg-static"),
        };
        let mut config = Config::default_for(&paths);
        config.api_domain_mode = ApiDomainMode::Custom;
        config.custom_api_domain = "  https://api.example.test/  ".to_string();

        config.normalize();

        // 保留协议，丢弃末尾斜杠。
        assert_eq!(config.custom_api_domain, "https://api.example.test");
        assert_eq!(config.get_api_domains(), vec!["https://api.example.test"]);

        // 自建 http 反代与粘贴带路径的 URL：只保留 origin。
        for (raw, expected) in [
            ("http://127.0.0.1:8080", "http://127.0.0.1:8080"),
            (
                "https://mirror.example.test/api/v1/",
                "https://mirror.example.test",
            ),
            ("mirror.example.test", "mirror.example.test"),
        ] {
            config.custom_api_domain = raw.to_string();
            config.normalize();
            assert_eq!(config.custom_api_domain, expected);
        }
    }

    /// 测试辅助：normalize falls back when custom domain is empty。
    #[test]
    fn normalize_falls_back_when_custom_domain_is_empty() {
        let base = std::env::temp_dir();
        let paths = AppPaths {
            data_dir: base.join("cfg-data"),
            download_dir: base.join("cfg-downloads"),
            export_dir: base.join("cfg-exports"),
            temp_dir: base.join("cfg-tmp"),
            logs_dir: base.join("cfg-logs"),
            db_path: base.join("cfg-data/jmcomic.db"),
            secrets_dir: base.join("cfg-data/secrets"),
            static_dir: base.join("cfg-static"),
        };
        let mut config = Config::default_for(&paths);
        config.api_domain_mode = ApiDomainMode::Custom;
        config.custom_api_domain = "   ".to_string();

        config.normalize();

        assert_eq!(config.api_domain_mode, ApiDomainMode::Domain2);
        assert_eq!(config.custom_api_domain, API_DOMAIN_2);
    }
}

/// 深度覆盖：配置反序列化兜底与转码格式标识。
#[cfg(test)]
mod deep_coverage_tests {
    use super::*;
    use crate::test_support::TestApp;

    /// 非法 JSON、非对象 JSON 与缺字段 JSON 都回退到默认配置。
    #[test]
    fn 配置反序列化失败时回退默认值() {
        let app = TestApp::new();
        let default_config = Config::default_for(&app.paths);
        let expected = default_config.chapter_concurrency;

        assert_eq!(
            Config::from_json("{", &app.paths).chapter_concurrency,
            expected
        );
        assert_eq!(
            Config::from_json("[]", &app.paths).chapter_concurrency,
            expected
        );
        assert_eq!(
            Config::from_json("null", &app.paths).chapter_concurrency,
            expected
        );
        // 缺字段时用默认值补齐。
        let merged = Config::from_json(r#"{"chapterConcurrency": 3}"#, &app.paths);
        assert_eq!(merged.chapter_concurrency, 3);
        assert_eq!(merged.img_concurrency, default_config.img_concurrency);
    }

    /// 转码格式的缓存标识与 MIME 一一对应。
    #[test]
    fn 转码格式缓存标识覆盖全部分支() {
        assert_eq!(ReaderImageTranscodeFormat::Auto.cache_key(), "auto");
        assert_eq!(ReaderImageTranscodeFormat::Jpeg.cache_key(), "jpeg");
        assert_eq!(ReaderImageTranscodeFormat::Webp.cache_key(), "webp");
        assert_eq!(ReaderImageTranscodeFormat::Png.cache_key(), "png");
    }
}

#[cfg(test)]
mod auto_backup_config_tests {
    use super::*;

    /// 自动备份配置有默认值，归一化时限制间隔与保留份数范围。
    #[test]
    fn 自动备份配置默认值与范围归一化() {
        let base = std::env::temp_dir();
        let paths = AppPaths {
            data_dir: base.join("cfg-data"),
            download_dir: base.join("cfg-downloads"),
            export_dir: base.join("cfg-exports"),
            temp_dir: base.join("cfg-tmp"),
            logs_dir: base.join("cfg-logs"),
            db_path: base.join("cfg-data/jmcomic.db"),
            secrets_dir: base.join("cfg-data/secrets"),
            static_dir: base.join("cfg-static"),
        };
        let mut config = Config::default_for(&paths);
        assert!(!config.auto_backup_enabled);
        assert_eq!(config.auto_backup_interval_hours, 24);
        assert_eq!(config.auto_backup_retention_count, 7);
        let value = serde_json::to_value(&config).unwrap();
        assert_eq!(value["autoBackupEnabled"], false);
        assert_eq!(value["autoBackupIntervalHours"], 24);
        assert_eq!(value["autoBackupRetentionCount"], 7);

        // 缺字段的旧配置按默认值补齐。
        let merged = Config::from_json(r#"{"autoBackupEnabled": true}"#, &paths);
        assert!(merged.auto_backup_enabled);
        assert_eq!(merged.auto_backup_interval_hours, 24);
        assert_eq!(merged.auto_backup_retention_count, 7);

        config.auto_backup_interval_hours = 0;
        config.auto_backup_retention_count = 0;
        config.normalize();
        assert_eq!(config.auto_backup_interval_hours, 1);
        assert_eq!(config.auto_backup_retention_count, 1);
        config.auto_backup_interval_hours = 9999;
        config.auto_backup_retention_count = 999;
        config.normalize();
        assert_eq!(config.auto_backup_interval_hours, 720);
        assert_eq!(config.auto_backup_retention_count, 60);
    }
}
