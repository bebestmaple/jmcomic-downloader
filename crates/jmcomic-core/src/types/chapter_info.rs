use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use eyre::{eyre, OptionExt, WrapErr};
use serde::{Deserialize, Serialize};
use specta::Type;
use tracing::instrument;

use crate::{config::DirNameNormalization, utils};

use super::Comic;

/// 章节领域模型：章节 ID、标题、顺序、图片清单和本地下载/导出状态。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
pub struct ChapterInfo {
    /// 章节 ID。
    pub chapter_id: i64,
    /// 章节标题。
    pub chapter_title: String,
    /// 排序值。
    pub order: i64,
    /// 是否曾导出过 PDF
    pub is_pdf_exported: bool,
    /// 是否曾导出过 CBZ
    pub is_cbz_exported: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// 是否已下载。
    pub is_downloaded: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// 章节下载目录。
    pub chapter_download_dir: Option<PathBuf>,
}

impl ChapterInfo {
    #[instrument(
        level = "error",
        skip_all,
        fields(
            chapter_id = self.chapter_id,
            chapter_title = self.chapter_title,
            order = self.order
        )
    )]
    /// 返回章节目录名；要求章节已有下载目录。
    pub fn get_chapter_download_dir_name(&self) -> eyre::Result<String> {
        let chapter_download_dir = self
            .chapter_download_dir
            .as_ref()
            .ok_or_eyre("`chapter_download_dir`字段为`None`")?;

        let chapter_download_dir_name = chapter_download_dir
            .file_name()
            .ok_or_eyre(format!(
                "获取`{}`的目录名失败",
                chapter_download_dir.display()
            ))?
            .to_string_lossy()
            .to_string();

        Ok(chapter_download_dir_name)
    }

    #[instrument(
        level = "error",
        skip_all,
        fields(
            chapter_id = self.chapter_id,
            chapter_title = self.chapter_title,
            order = self.order
        )
    )]
    /// 把章节元数据写入章节目录，供扫描和恢复使用。
    pub fn save_chapter_metadata(&self) -> eyre::Result<()> {
        let mut chapter_info = self.clone();
        // 将 is_downloaded 和 chapter_download_dir 字段设置为 None，
        // 这样能使这些字段在序列化时被忽略。
        chapter_info.is_downloaded = None;
        chapter_info.chapter_download_dir = None;

        let chapter_download_dir = self
            .chapter_download_dir
            .as_ref()
            .ok_or_eyre("`chapter_download_dir`字段为`None`")?;
        let metadata_path = chapter_download_dir.join("章节元数据.json");

        std::fs::create_dir_all(chapter_download_dir)
            .wrap_err(format!("创建目录`{}`失败", chapter_download_dir.display()))?;

        let chapter_json = serde_json::to_string_pretty(&chapter_info)
            .wrap_err("将ChapterInfo序列化为json失败")?;

        crate::utils::write_file_atomically(&metadata_path, chapter_json)?;
        // 章节元数据保存后增量更新章节扫描缓存，避免批量下载时每次都全量扫描。
        utils::update_scanned_comic_chapter(
            self.chapter_id,
            chapter_download_dir,
            self.is_pdf_exported,
            self.is_cbz_exported,
        );

        Ok(())
    }

    #[instrument(
        level = "error",
        skip_all,
        fields(
            comic_id = comic.id,
            comic_title = comic.name,
            chapter_id = self.chapter_id,
            chapter_title = self.chapter_title,
            order = self.order
        )
    )]
    /// 返回章节相对于漫画根目录的路径，并校验没有越界。
    pub fn get_chapter_relative_dir(&self, comic: &Comic) -> eyre::Result<PathBuf> {
        let comic_download_dir = comic
            .comic_download_dir
            .as_ref()
            .ok_or_eyre("`comic_download_dir`字段为`None`")?;

        let chapter_download_dir = self
            .chapter_download_dir
            .as_ref()
            .ok_or_eyre("`chapter_download_dir`字段为`None`")?;

        let relative_dir = chapter_download_dir
            .strip_prefix(comic_download_dir)
            .wrap_err(format!(
                "无法从路径`{}`中移除前缀`{}`",
                chapter_download_dir.display(),
                comic_download_dir.display()
            ))?;

        Ok(relative_dir.to_path_buf())
    }

    /// 使用预先读取的配置格式化章节下载目录，批量处理时避免每个章节重复获取配置锁。
    #[instrument(
        level = "error",
        skip_all,
        fields(
            comic_id = fmt_params.comic_id,
            comic_title = fmt_params.comic_title,
            author = fmt_params.author,
            chapter_id = fmt_params.chapter_id,
            chapter_title = fmt_params.chapter_title,
            order = fmt_params.order
        )
    )]
    /// 按目录格式模板生成章节目录，并过滤非法字符。
    pub fn format_chapter_download_dir(
        fmt_params: &DirFmtParams,
        download_dir: &Path,
        dir_fmt: &str,
        dir_name_normalization: DirNameNormalization,
    ) -> eyre::Result<PathBuf> {
        use strfmt::strfmt;

        // 直接构造strfmt需要的变量表，避免把参数序列化成JSON后再逐项复制。
        let vars = HashMap::from([
            ("comic_id".to_string(), fmt_params.comic_id.to_string()),
            ("comic_title".to_string(), fmt_params.comic_title.clone()),
            ("author".to_string(), fmt_params.author.clone()),
            ("chapter_id".to_string(), fmt_params.chapter_id.to_string()),
            (
                "chapter_title".to_string(),
                fmt_params.chapter_title.clone(),
            ),
            ("order".to_string(), fmt_params.order.to_string()),
        ]);

        let dir_fmt_parts: Vec<&str> = dir_fmt.split('/').collect();

        let mut dir_names = Vec::new();
        for fmt in dir_fmt_parts {
            let dir_name = strfmt(fmt, &vars).wrap_err("格式化目录名失败")?;
            let dir_name = utils::filename_filter(&dir_name);
            let dir_name = utils::normalize_dir_name_with_mode(dir_name_normalization, &dir_name);
            if !dir_name.is_empty() {
                dir_names.push(dir_name);
            }
        }

        if dir_names.len() < 2 {
            let err_msg =
                "配置中的下载目录格式至少要有两个层级，例如：{comic_title}/{chapter_title}";
            return Err(eyre!(err_msg));
        }

        let mut chapter_download_dir = download_dir.to_path_buf();
        for dir_name in dir_names {
            chapter_download_dir = chapter_download_dir.join(dir_name);
        }

        Ok(chapter_download_dir)
    }

    #[instrument(
        level = "error",
        skip_all,
        fields(
            chapter_id = self.chapter_id,
            chapter_title = self.chapter_title,
            order = self.order
        )
    )]
    /// 返回章节下载使用的临时目录路径。
    pub fn get_temp_download_dir(&self) -> eyre::Result<PathBuf> {
        let chapter_download_dir = self
            .chapter_download_dir
            .as_ref()
            .ok_or_eyre("`chapter_download_dir`字段为`None`")?;

        let chapter_download_dir_name = self
            .get_chapter_download_dir_name()
            .wrap_err("获取章节下载目录名失败")?;

        let parent = chapter_download_dir.parent().ok_or_eyre(format!(
            "`{}`的父目录不存在",
            chapter_download_dir.display()
        ))?;

        let temp_download_dir = parent.join(format!(".下载中-{chapter_download_dir_name}"));
        Ok(temp_download_dir)
    }
}

/// 下载目录格式渲染所需的漫画与章节字段。
#[derive(Default, Debug, PartialEq, Clone, Serialize, Deserialize, Type)]
pub struct DirFmtParams {
    /// 漫画 ID。
    pub comic_id: i64,
    /// 漫画标题。
    pub comic_title: String,
    /// 作者列表。
    pub author: String,
    /// 章节 ID。
    pub chapter_id: i64,
    /// 章节标题。
    pub chapter_title: String,
    /// 排序值。
    pub order: i64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestApp;

    /// 测试辅助：sample chapter。
    fn sample_chapter() -> ChapterInfo {
        ChapterInfo {
            chapter_id: 11,
            chapter_title: "第1话".to_string(),
            order: 1,
            is_pdf_exported: true,
            is_cbz_exported: false,
            is_downloaded: Some(true),
            chapter_download_dir: None,
        }
    }

    /// 测试用例：缺少下载目录时取目录名报错。
    #[test]
    fn 缺少下载目录时取目录名报错() {
        let chapter = sample_chapter();
        let err = chapter.get_chapter_download_dir_name().unwrap_err();
        assert!(err.to_string().contains("chapter_download_dir"));
    }

    /// 测试用例：取目录名成功。
    #[test]
    fn 取目录名成功() {
        let mut chapter = sample_chapter();
        chapter.chapter_download_dir = Some(PathBuf::from("/data/downloads/漫画/第1话"));
        assert_eq!(chapter.get_chapter_download_dir_name().unwrap(), "第1话");
    }

    /// 测试用例：保存章节元数据会忽略运行时字段。
    #[test]
    fn 保存章节元数据会忽略运行时字段() {
        let app = TestApp::new();
        let chapter_dir = app.download_dir().join("漫画/第1话");
        let mut chapter = sample_chapter();
        chapter.chapter_download_dir = Some(chapter_dir.clone());

        chapter.save_chapter_metadata().unwrap();

        let raw = std::fs::read_to_string(chapter_dir.join("章节元数据.json")).unwrap();
        assert!(raw.contains("\"chapterId\": 11"));
        assert!(!raw.contains("isDownloaded"));
        assert!(!raw.contains("chapterDownloadDir"));
        assert!(!raw.contains("isPdfExported") || raw.contains("\"isPdfExported\": true"));
    }

    /// 测试用例：保存章节元数据缺少目录时失败。
    #[test]
    fn 保存章节元数据缺少目录时失败() {
        let chapter = sample_chapter();
        assert!(chapter.save_chapter_metadata().is_err());
    }

    /// 测试用例：章节相对目录需要漫画目录。
    #[test]
    fn 章节相对目录需要漫画目录() {
        let chapter = sample_chapter();
        let comic = Comic::default();
        assert!(chapter.get_chapter_relative_dir(&comic).is_err());

        let mut chapter = sample_chapter();
        chapter.chapter_download_dir = None;
        let comic = Comic {
            comic_download_dir: Some(PathBuf::from("/data/downloads/漫画")),
            ..Default::default()
        };
        assert!(chapter.get_chapter_relative_dir(&comic).is_err());
    }

    /// 测试用例：章节相对目录取子路径。
    #[test]
    fn 章节相对目录取子路径() {
        let comic = Comic {
            comic_download_dir: Some(PathBuf::from("/data/downloads/漫画")),
            ..Default::default()
        };
        let mut chapter = sample_chapter();
        chapter.chapter_download_dir = Some(PathBuf::from("/data/downloads/漫画/第1话"));
        assert_eq!(
            chapter.get_chapter_relative_dir(&comic).unwrap(),
            PathBuf::from("第1话")
        );
    }

    /// 测试用例：章节不在漫画目录下时报错。
    #[test]
    fn 章节不在漫画目录下时报错() {
        let comic = Comic {
            comic_download_dir: Some(PathBuf::from("/data/downloads/漫画A")),
            ..Default::default()
        };
        let mut chapter = sample_chapter();
        chapter.chapter_download_dir = Some(PathBuf::from("/data/downloads/漫画B/第1话"));
        assert!(chapter.get_chapter_relative_dir(&comic).is_err());
    }

    /// 测试辅助：fmt params。
    fn fmt_params() -> DirFmtParams {
        DirFmtParams {
            comic_id: 5,
            comic_title: "漫画名".to_string(),
            author: "作者".to_string(),
            chapter_id: 9,
            chapter_title: "第3话".to_string(),
            order: 3,
        }
    }

    /// 测试用例：按格式生成章节目录。
    #[test]
    fn 按格式生成章节目录() {
        let dir = ChapterInfo::format_chapter_download_dir(
            &fmt_params(),
            Path::new("/data/downloads"),
            "{author}/{comic_title}/{chapter_title}",
            DirNameNormalization::Disabled,
        )
        .unwrap();
        assert_eq!(dir, Path::new("/data/downloads/作者/漫画名/第3话"));
    }

    /// 测试用例：目录名会过滤非法字符并去掉末尾点。
    #[test]
    fn 目录名会过滤非法字符并去掉末尾点() {
        let mut params = fmt_params();
        params.chapter_title = "第1话: 上/下?".to_string();
        let dir = ChapterInfo::format_chapter_download_dir(
            &params,
            Path::new("/d"),
            "{comic_title}/{chapter_title}",
            DirNameNormalization::Disabled,
        )
        .unwrap();
        let name = dir.file_name().unwrap().to_string_lossy().to_string();
        assert!(!name.contains('/'));
        assert!(!name.contains(':'));
        assert!(!name.contains('?'));
        assert!(!name.ends_with('.'));
    }

    /// 测试用例：目录名支持简繁转换。
    #[test]
    fn 目录名支持简繁转换() {
        let params = fmt_params();
        let dir = ChapterInfo::format_chapter_download_dir(
            &params,
            Path::new("/d"),
            "{comic_title}/{chapter_title}",
            DirNameNormalization::Traditional,
        )
        .unwrap();
        assert_eq!(dir, Path::new("/d/漫畫名/第3話"));
    }

    /// 测试用例：少于两级目录时报错。
    #[test]
    fn 少于两级目录时报错() {
        let err = ChapterInfo::format_chapter_download_dir(
            &fmt_params(),
            Path::new("/d"),
            "{comic_title}",
            DirNameNormalization::Disabled,
        )
        .unwrap_err();
        assert!(err.to_string().contains("至少要有两个层级"));

        // 全是空片段也视为不足两级。
        assert!(ChapterInfo::format_chapter_download_dir(
            &fmt_params(),
            Path::new("/d"),
            "{comic_title}//",
            DirNameNormalization::Disabled,
        )
        .is_err());
    }

    /// 测试用例：未知占位符报错。
    #[test]
    fn 未知占位符报错() {
        let err = ChapterInfo::format_chapter_download_dir(
            &fmt_params(),
            Path::new("/d"),
            "{comic_title}/{unknown}",
            DirNameNormalization::Disabled,
        )
        .unwrap_err();
        assert!(err.to_string().contains("格式化目录名失败"));
    }

    /// 测试用例：临时下载目录带下载中前缀。
    #[test]
    fn 临时下载目录带下载中前缀() {
        let mut chapter = sample_chapter();
        chapter.chapter_download_dir = Some(PathBuf::from("/data/downloads/漫画/第1话"));
        assert_eq!(
            chapter.get_temp_download_dir().unwrap(),
            PathBuf::from("/data/downloads/漫画/.下载中-第1话")
        );
    }

    /// 测试用例：临时下载目录缺少章节目录时报错。
    #[test]
    fn 临时下载目录缺少章节目录时报错() {
        let chapter = sample_chapter();
        assert!(chapter.get_temp_download_dir().is_err());
    }

    /// 测试用例：反序列化时缺失字段使用默认值。
    #[test]
    fn 反序列化时缺失字段使用默认值() {
        let chapter: ChapterInfo =
            serde_json::from_str(r#"{"chapterId":3,"chapterTitle":"第1话","order":1}"#).unwrap();
        assert_eq!(chapter.chapter_id, 3);
        assert!(!chapter.is_pdf_exported);
        assert!(chapter.is_downloaded.is_none());
    }
}
