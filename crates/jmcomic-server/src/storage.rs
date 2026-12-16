//! NAS 存储占用统计。
//!
//! 递归统计下载、导出、临时文件、日志、阅读缓存、数据库目录与密钥目录的字节数和文件数，
//! 供设置页展示存储概览。目录不存在或个别文件读取失败时按 0 或跳过处理，不影响其余统计。

use std::path::Path;

use jmcomic_core::paths::AppPaths;
use serde::Serialize;
use walkdir::WalkDir;

use crate::reader::READER_CACHE_DIR;

/// 单个存储分区的占用统计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageBucket {
    /// 占用字节数。
    pub bytes: u64,
    /// 文件数量。
    pub files: u64,
}

/// 存储占用总览。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageOverview {
    /// 已下载漫画目录。
    pub downloads: StorageBucket,
    /// 导出文件目录。
    pub exports: StorageBucket,
    /// 临时文件目录。
    pub temp: StorageBucket,
    /// 日志目录。
    pub logs: StorageBucket,
    /// 阅读器图片缓存目录。
    pub reader_cache: StorageBucket,
    /// 数据库所在目录（包含 WAL、SHM 与自动升级备份）。
    pub database: StorageBucket,
    /// 密钥目录。
    pub secrets: StorageBucket,
    /// 上述分区合计字节数。
    pub total_bytes: u64,
    /// 上述分区合计文件数。
    pub total_files: u64,
}

/// 递归统计目录内普通文件的数量与总字节数。
pub fn dir_stats(root: &Path) -> StorageBucket {
    if !root.exists() {
        return StorageBucket::default();
    }
    let mut bucket = StorageBucket::default();
    for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue; // coverage-exclude: 遍历期间文件元数据读取失败的防御分支
        };
        bucket.files += 1;
        bucket.bytes = bucket.bytes.saturating_add(metadata.len());
    }
    bucket
}

/// 汇总各数据目录的存储占用。
pub fn collect_overview(paths: &AppPaths) -> StorageOverview {
    let database_dir = paths.db_path.parent().unwrap_or(&paths.data_dir);
    let reader_cache = paths.data_dir.join(READER_CACHE_DIR);
    let overview = StorageOverview {
        downloads: dir_stats(&paths.download_dir),
        exports: dir_stats(&paths.export_dir),
        temp: dir_stats(&paths.temp_dir),
        logs: dir_stats(&paths.logs_dir),
        reader_cache: dir_stats(&reader_cache),
        database: dir_stats(database_dir),
        secrets: dir_stats(&paths.secrets_dir),
        ..Default::default()
    };
    let buckets = [
        overview.downloads,
        overview.exports,
        overview.temp,
        overview.logs,
        overview.reader_cache,
        overview.database,
        overview.secrets,
    ];
    StorageOverview {
        total_bytes: buckets.iter().map(|item| item.bytes).sum(),
        total_files: buckets.iter().map(|item| item.files).sum(),
        ..overview
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestServer;

    /// 测试用例：目录统计包含嵌套文件且忽略不存在的目录。
    #[test]
    fn 目录统计递归计算文件数与字节数() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("sub/deep")).unwrap();
        std::fs::write(root.path().join("a.txt"), b"12345").unwrap();
        std::fs::write(root.path().join("sub/deep/b.bin"), b"abc").unwrap();
        let stats = dir_stats(root.path());
        assert_eq!(stats.files, 2);
        assert_eq!(stats.bytes, 8);
        assert_eq!(
            dir_stats(&root.path().join("missing")),
            StorageBucket::default()
        );
    }

    /// 测试用例：总览汇总各分区且各分区统计与目录内容一致。
    #[test]
    fn 存储总览汇总所有分区() {
        let server = TestServer::new();
        std::fs::write(server.download_dir().join("漫画.bin"), b"1234").unwrap();
        std::fs::write(server.export_dir().join("导出.pdf"), b"123").unwrap();
        std::fs::write(server.paths.temp_dir.join("临时.zip"), b"12").unwrap();
        std::fs::write(server.paths.logs_dir.join("app.log"), b"1").unwrap();
        let cache_dir = server.paths.data_dir.join(READER_CACHE_DIR);
        std::fs::create_dir_all(&cache_dir).unwrap();
        std::fs::write(cache_dir.join("cover.jpg"), b"12345").unwrap();

        let overview = collect_overview(&server.paths);
        assert_eq!(overview.downloads, StorageBucket { bytes: 4, files: 1 });
        assert_eq!(overview.exports, StorageBucket { bytes: 3, files: 1 });
        assert_eq!(overview.temp, StorageBucket { bytes: 2, files: 1 });
        assert_eq!(overview.logs, StorageBucket { bytes: 1, files: 1 });
        assert_eq!(overview.reader_cache, StorageBucket { bytes: 5, files: 1 });
        assert!(overview.database.bytes > 0);
        assert!(overview.secrets.files >= 1);
        assert_eq!(
            overview.total_bytes,
            overview.downloads.bytes
                + overview.exports.bytes
                + overview.temp.bytes
                + overview.logs.bytes
                + overview.reader_cache.bytes
                + overview.database.bytes
                + overview.secrets.bytes
        );
        assert_eq!(
            overview.total_files,
            overview.downloads.files
                + overview.exports.files
                + overview.temp.files
                + overview.logs.files
                + overview.reader_cache.files
                + overview.database.files
                + overview.secrets.files
        );
        let json = serde_json::to_value(&overview).unwrap();
        assert_eq!(json["readerCache"]["bytes"], 5);
        assert!(json["totalBytes"].as_u64().unwrap() > 0);
    }
}
