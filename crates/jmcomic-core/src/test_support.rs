//! 测试夹具：临时目录 + 真实 `AppHandle`。
//!
//! 核心库的多数逻辑都挂在 `AppHandle` 上（配置、扫描缓存、导出锁），
//! 用一个临时数据目录构造真实的句柄，比手写 mock 更能覆盖实际路径。

use std::{
    fs,
    path::{Path, PathBuf},
};

use tempfile::TempDir;

use crate::{app::AppHandle, config::Config, paths::AppPaths};

/// core 测试夹具，持有临时目录和真实应用句柄。
pub struct TestApp {
    _dir: TempDir,
    // `AppHandle` 构造时会 `tokio::spawn` 后台任务，必须有一个存活的运行时。
    _runtime: tokio::runtime::Runtime,
    /// 临时应用路径。
    pub paths: AppPaths,
    /// 真实应用句柄。
    pub app: AppHandle,
}

impl Default for TestApp {
    /// 创建默认测试运行环境。
    fn default() -> Self {
        Self::new()
    }
}

impl TestApp {
    /// 创建带独立临时目录的测试环境。
    pub fn new() -> Self {
        Self::with_config(|_| {})
    }

    /// 允许测试在构造句柄前调整配置，例如关闭扫描缓存让断言稳定。
    pub fn with_config(mut customize: impl FnMut(&mut Config)) -> Self {
        let dir = tempfile::tempdir().expect("创建临时目录");
        let paths = paths_for(dir.path());
        paths.create_dirs().expect("创建数据目录");
        let mut config = Config::default_for(&paths);
        // 测试里文件变更频繁，默认关掉扫描缓存，需要验证缓存的用例自己打开。
        config.dir_scan_cache_ttl_sec = 0;
        customize(&mut config);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("创建 tokio 运行时");
        let app = {
            let _guard = runtime.enter();
            AppHandle::new(paths.clone(), config)
        };
        Self {
            _dir: dir,
            _runtime: runtime,
            paths,
            app,
        }
    }

    /// 返回测试数据根目录。
    pub fn root(&self) -> &Path {
        &self.paths.data_dir
    }

    /// 返回测试下载目录。
    pub fn download_dir(&self) -> &Path {
        &self.paths.download_dir
    }

    /// 返回测试导出目录。
    pub fn export_dir(&self) -> &Path {
        &self.paths.export_dir
    }

    /// 写入一个文件，自动创建父目录，返回绝对路径。
    pub fn write(&self, relative: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.paths.data_dir.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("创建父目录");
        }
        fs::write(&path, contents).expect("写入文件");
        path
    }

    /// 在测试根目录下创建子目录并返回路径。
    pub fn mkdir(&self, relative: &str) -> PathBuf {
        let path = self.paths.data_dir.join(relative);
        fs::create_dir_all(&path).expect("创建目录");
        path
    }
}

/// 基于指定根目录构造测试路径集合。
pub fn paths_for(root: &Path) -> AppPaths {
    AppPaths {
        data_dir: root.to_path_buf(),
        download_dir: root.join("downloads"),
        export_dir: root.join("exports"),
        temp_dir: root.join("tmp"),
        logs_dir: root.join("logs"),
        db_path: root.join("db/jmcomic.sqlite"),
        secrets_dir: root.join("secrets"),
        static_dir: root.join("dist"),
    }
}

/// 生成一本漫画的元数据 JSON，章节只填必要字段。
pub fn comic_json(id: i64, name: &str, chapter_ids: &[i64]) -> String {
    let chapters: Vec<String> = chapter_ids
        .iter()
        .enumerate()
        .map(|(index, chapter_id)| {
            format!(
                r#"{{"chapterId":{chapter_id},"chapterTitle":"第{}话","order":{}}}"#,
                index + 1,
                index + 1
            )
        })
        .collect();
    format!(
        r#"{{"id":{id},"name":"{name}","addtime":"2024-01-01","description":"简介",
        "total_views":"1","likes":"2","chapterInfos":[{}],"series_id":"0",
        "comment_total":"0","author":["作者"],"tags":["标签"],"works":[],"actors":[],
        "related_list":[],"liked":false,"is_favorite":false,"is_aids":false}}"#,
        chapters.join(",")
    )
}
