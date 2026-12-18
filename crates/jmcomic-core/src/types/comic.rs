use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use crate::app::AppHandle;
use eyre::{eyre, OptionExt, WrapErr};
use serde::{Deserialize, Serialize};
use specta::Type;
use tracing::instrument;

use crate::{
    extensions::AppHandleExt,
    responses::{GetComicRespData, RelatedListRespData},
    utils,
};

use super::{ChapterInfo, DirFmtParams};

/// 漫画领域模型：标题、作者、标签、章节列表和本地下载目录。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_field_names)]
pub struct Comic {
    /// 主键 ID。
    pub id: i64,
    /// 名称。
    pub name: String,
    /// 上架时间。
    pub addtime: String,
    /// 简介。
    pub description: String,
    #[serde(rename = "total_views")]
    /// 总浏览量。
    pub total_views: String,
    /// 点赞数。
    pub likes: String,
    /// 章节信息列表。
    pub chapter_infos: Vec<ChapterInfo>,
    #[serde(rename = "series_id")]
    /// 系列 ID。
    pub series_id: String,
    #[serde(rename = "comment_total")]
    /// 评论总数。
    pub comment_total: String,
    /// 作者列表。
    pub author: Vec<String>,
    /// 标签列表。
    pub tags: Vec<String>,
    /// 作品列表。
    pub works: Vec<String>,
    /// 演员列表。
    pub actors: Vec<String>,
    #[serde(rename = "related_list")]
    /// 相关推荐列表。
    pub related_list: Vec<RelatedListRespData>,
    /// 是否已点赞。
    pub liked: bool,
    #[serde(rename = "is_favorite")]
    /// 是否已收藏。
    pub is_favorite: bool,
    #[serde(rename = "is_aids")]
    /// 是否包含章节 ID。
    pub is_aids: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// 是否已下载。
    pub is_downloaded: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// 漫画下载目录。
    pub comic_download_dir: Option<PathBuf>,
}

impl Comic {
    /// 把上游漫画详情转换为领域模型，并保留章节顺序。
    #[instrument(
        level = "error",
        skip_all,
        fields(comic_id = comic.id, comic_title = comic.name)
    )]
    /// 把上游漫画详情转换为领域模型并补齐本地状态。
    pub fn from_comic_resp_data(app: &AppHandle, comic: GetComicRespData) -> eyre::Result<Comic> {
        let mut chapter_infos: Vec<ChapterInfo> = comic
            .series
            .into_iter()
            .enumerate()
            .filter_map(|(index, s)| {
                let chapter_id = s.id.parse().ok()?;
                #[allow(clippy::cast_possible_wrap)]
                let order = (index + 1) as i64;
                let mut chapter_title = format!("第{order}话");
                if !s.name.is_empty() {
                    #[allow(clippy::format_push_string)]
                    chapter_title.push_str(&format!(" {}", s.name));
                }
                let chapter_info = ChapterInfo {
                    chapter_id,
                    chapter_title,
                    order,
                    is_pdf_exported: false,
                    is_cbz_exported: false,
                    is_downloaded: None,
                    chapter_download_dir: None,
                };
                Some(chapter_info)
            })
            .collect();
        // 如果没有章节信息，就添加一个默认的章节信息
        if chapter_infos.is_empty() {
            chapter_infos.push(ChapterInfo {
                chapter_id: comic.id,
                chapter_title: "第1话".to_owned(),
                order: 1,
                is_pdf_exported: false,
                is_cbz_exported: false,
                is_downloaded: None,
                chapter_download_dir: None,
            });
        }

        let mut comic = Comic {
            id: comic.id,
            name: comic.name,
            addtime: comic.addtime,
            description: comic.description,
            total_views: comic.total_views,
            likes: comic.likes,
            chapter_infos,
            series_id: comic.series_id,
            comment_total: comic.comment_total,
            author: comic.author,
            tags: comic.tags,
            works: comic.works,
            actors: comic.actors,
            related_list: comic.related_list,
            liked: comic.liked,
            is_favorite: comic.is_favorite,
            is_aids: comic.is_aids,
            is_downloaded: None,
            comic_download_dir: None,
        };

        let id_to_dir_map = utils::create_id_to_dir_map(app)?;
        let cache_ttl_sec = app.get_config().read().dir_scan_cache_ttl_sec;

        // TODO: 这是为了兼容v0.15.4及之前的版本，后续需要移除，计划在v0.17.0之后移除
        if let Some(comic_download_dir) = id_to_dir_map.get(&comic.id) {
            comic
                .create_chapter_metadata_for_old_version(comic_download_dir)
                .wrap_err("为旧版本创建章节元数据失败")?;
        }

        comic.update_fields(&id_to_dir_map, cache_ttl_sec)?;

        Ok(comic)
    }

    /// 用本地目录映射刷新漫画与章节的下载状态。
    #[instrument(level = "error", skip_all, fields(comic_id = self.id, comic_title = self.name))]
    pub fn update_fields(
        &mut self,
        id_to_dir_map: &HashMap<i64, PathBuf>,
        cache_ttl_sec: u64,
    ) -> eyre::Result<()> {
        if let Some(comic_download_dir) = id_to_dir_map.get(&self.id) {
            self.comic_download_dir = Some(comic_download_dir.clone());
            self.is_downloaded = Some(true);

            self.update_chapter_infos_fields(cache_ttl_sec)
                .wrap_err("更新章节信息字段失败")?;
        }

        Ok(())
    }

    /// 从漫画元数据 JSON 恢复对象，并按 TTL 决定是否刷新章节扫描。
    #[instrument(level = "error", skip_all, fields(metadata_path = %metadata_path.display()))]
    pub fn from_metadata(metadata_path: &Path, cache_ttl_sec: u64) -> eyre::Result<Comic> {
        let comic_json = std::fs::read_to_string(metadata_path)?;
        let mut comic = serde_json::from_str::<Comic>(&comic_json)
            .wrap_err("将元数据文件反序列化为Comic失败")?;
        // 来自元数据的章节信息没有`download_dir`和`is_downloaded`字段，需要更新
        let parent = metadata_path
            .parent()
            .ok_or_eyre(format!("`{}`没有父目录", metadata_path.display()))?;
        let comic_download_dir = parent.to_path_buf();

        // TODO: 这是为了兼容v0.15.4及之前的版本，后续需要移除，计划在v0.17.0之后移除
        comic
            .create_chapter_metadata_for_old_version(&comic_download_dir)
            .wrap_err("为旧版本创建章节元数据失败")?;

        comic.comic_download_dir = Some(comic_download_dir);
        comic.is_downloaded = Some(true);

        // from_metadata没有AppHandle，缓存有效期由调用方从配置传入
        comic.update_chapter_infos_fields(cache_ttl_sec)?;

        Ok(comic)
    }

    /// 返回漫画下载目录名；要求漫画目录已初始化。
    #[instrument(level = "error", skip_all, fields(comic_id = self.id, comic_title = self.name))]
    pub fn get_comic_download_dir_name(&self) -> eyre::Result<String> {
        let comic_download_dir = self
            .comic_download_dir
            .as_ref()
            .ok_or_eyre("`comic_download_dir`字段为`None`")?;

        let comic_download_dir_name = comic_download_dir
            .file_name()
            .ok_or_eyre(format!(
                "获取`{}`的目录名失败",
                comic_download_dir.display()
            ))?
            .to_string_lossy()
            .to_string();

        Ok(comic_download_dir_name)
    }

    /// 计算并校验漫画的导出目录。
    #[instrument(level = "error", skip_all, fields(comic_id = self.id, comic_title = self.name))]
    pub fn get_comic_export_dir(&self, app: &AppHandle) -> eyre::Result<PathBuf> {
        let (download_dir, export_dir) = {
            let config = app.get_config();
            let config = config.read();
            (config.download_dir.clone(), config.export_dir.clone())
        };

        let Some(comic_download_dir) = self.comic_download_dir.clone() else {
            return Err(eyre!("`comic_download_dir`字段为`None`"));
        };

        let relative_dir = comic_download_dir
            .strip_prefix(&download_dir)
            .wrap_err(format!(
                "无法从路径`{}`中移除前缀`{}`",
                comic_download_dir.display(),
                download_dir.display()
            ))?;

        let comic_export_dir = export_dir.join(relative_dir);
        Ok(comic_export_dir)
    }

    /// 确保漫画和全部章节的下载目录字段已就绪。
    #[instrument(level = "error", skip_all, fields(comic_id = self.id, comic_title = self.name))]
    pub fn ensure_download_dir_fields(&mut self, app: &AppHandle) -> eyre::Result<()> {
        if self.has_download_dir_fields() {
            return Ok(());
        }

        self.update_download_dir_fields_by_fmt(app)
    }

    /// 判断漫画及全部章节是否都已具备下载目录字段。
    pub fn has_download_dir_fields(&self) -> bool {
        let comic_download_dir_ready = self.comic_download_dir.is_some();
        let chapter_download_dir_ready = self
            .chapter_infos
            .iter()
            .all(|chapter| chapter.chapter_download_dir.is_some());

        comic_download_dir_ready && chapter_download_dir_ready
    }

    /// 把漫画元数据写入下载目录，去掉运行时字段。
    #[instrument(level = "error", skip_all, fields(comic_id = self.id, comic_title = self.name))]
    pub fn save_comic_metadata(&self) -> eyre::Result<()> {
        // 将漫画的is_downloaded和comic_download_dir字段设置为None，
        // 这样能使这些字段在序列化时被忽略。
        let mut comic = self.clone();
        comic.is_downloaded = None;
        comic.comic_download_dir = None;
        for chapter in &mut comic.chapter_infos {
            // 将章节的is_downloaded和chapter_download_dir字段设置为None
            // 这样能使这些字段在序列化时被忽略
            chapter.is_downloaded = None;
            chapter.chapter_download_dir = None;
        }

        let comic_download_dir = self
            .comic_download_dir
            .as_ref()
            .ok_or_eyre("`comic_download_dir`字段为`None`")?;
        let metadata_path = comic_download_dir.join("元数据.json");

        let comic_download_dir_existed = comic_download_dir.exists();
        std::fs::create_dir_all(comic_download_dir)
            .wrap_err(format!("创建目录`{}`失败", comic_download_dir.display()))?;
        if !comic_download_dir_existed {
            utils::invalidate_id_to_dir_map_cache();
            utils::invalidate_comic_chapter_cache();
        }

        let comic_json =
            serde_json::to_string_pretty(&comic).wrap_err("将Comic序列化为json失败")?;

        crate::utils::write_file_atomically(&metadata_path, comic_json)?;

        Ok(())
    }

    /// 只在漫画元数据文件不存在或为空时保存。
    ///
    /// 批量下载时，管理器会在创建任务前统一保存一次；章节开始时再调用这个方法，
    /// 避免每个章节都克隆整本漫画并重新序列化上百KB的JSON。
    /// 元数据缺失或为空时才写入，避免覆盖已有文件。
    #[instrument(level = "error", skip_all, fields(comic_id = self.id, comic_title = self.name))]
    pub fn ensure_comic_metadata(&self) -> eyre::Result<()> {
        let comic_download_dir = self
            .comic_download_dir
            .as_ref()
            .ok_or_eyre("`comic_download_dir`字段为`None`")?;
        let metadata_path = comic_download_dir.join("元数据.json");

        if std::fs::metadata(&metadata_path).is_ok_and(|metadata| metadata.len() > 0) {
            return Ok(());
        }

        self.save_comic_metadata()
    }

    /// 返回漫画封面在下载目录中的固定路径。
    #[instrument(level = "error", skip_all, fields(comic_id = self.id, comic_title = self.name))]
    pub fn get_cover_path(&self) -> eyre::Result<PathBuf> {
        let comic_download_dir = self
            .comic_download_dir
            .as_ref()
            .ok_or_eyre("`comic_download_dir`字段为`None`")?;

        let cover_path = comic_download_dir.join("cover.jpg");

        Ok(cover_path)
    }

    /// 按当前目录格式重新计算漫画和章节路径。
    #[instrument(level = "error", skip_all, fields(comic_id = self.id, comic_title = self.name))]
    pub fn update_download_dir_fields_by_fmt(&mut self, app: &AppHandle) -> eyre::Result<()> {
        if self.chapter_infos.is_empty() {
            return Err(eyre!("没有章节信息，无法更新下载目录字段"));
        }

        let author = self.author.join(", ");
        let mut first_chapter_download_dir = None;
        // 批量格式化章节路径时只读取一次配置，避免每个章节都获取配置锁并克隆目录格式。
        let (download_dir, dir_fmt, dir_name_normalization) = {
            let config = app.get_config();
            let config = config.read();
            (
                config.download_dir.clone(),
                config.dir_fmt.clone(),
                config.dir_name_normalization,
            )
        };

        for chapter_info in &mut self.chapter_infos {
            let chapter_title = &chapter_info.chapter_title;

            let dir_fmt_params = DirFmtParams {
                comic_id: self.id,
                comic_title: self.name.clone(),
                author: author.clone(),
                chapter_id: chapter_info.chapter_id,
                chapter_title: chapter_info.chapter_title.clone(),
                order: chapter_info.order,
            };

            let chapter_download_dir = ChapterInfo::format_chapter_download_dir(
                &dir_fmt_params,
                &download_dir,
                &dir_fmt,
                dir_name_normalization,
            )
            .wrap_err(format!("章节`{chapter_title}`根据fmt获取章节下载目录失败"))?;

            if first_chapter_download_dir.is_none() {
                first_chapter_download_dir = Some(chapter_download_dir.clone());
            }

            chapter_info.chapter_download_dir = Some(chapter_download_dir);
        }

        let Some(first_chapter_download_dir) = first_chapter_download_dir else {
            return Err(eyre!(
                // coverage-exclude: 章节非空时循环必然写入 first_chapter_download_dir，此错误不可达
                "处理完所有章节后first_chapter_download_dir仍然为None" // coverage-exclude: 章节非空时循环必然写入 first_chapter_download_dir，此错误不可达
            )); // coverage-exclude: 章节非空时循环必然写入 first_chapter_download_dir，此错误不可达
        };

        let comic_download_dir = first_chapter_download_dir.parent().ok_or_eyre(format!(
            "第一个章节下载目录`{}`没有父目录",
            first_chapter_download_dir.display()
        ))?;

        self.comic_download_dir = Some(comic_download_dir.to_path_buf());

        Ok(())
    }

    #[instrument(level = "error", skip_all, fields(comic_id = self.id, comic_title = self.name))]
    /// 刷新章节元数据字段和缓存时间。
    fn update_chapter_infos_fields(&mut self, cache_ttl_sec: u64) -> eyre::Result<()> {
        let Some(comic_download_dir) = &self.comic_download_dir else {
            return Err(eyre!("`comic_download_dir`字段为`None`"));
        };

        if !comic_download_dir.exists() {
            return Ok(());
        }

        let scanned_chapters =
            utils::get_scanned_comic_chapters(comic_download_dir, cache_ttl_sec)?;

        for chapter_info in &mut self.chapter_infos {
            let Some(scanned) = scanned_chapters.get(&chapter_info.chapter_id) else {
                continue;
            };
            chapter_info.is_pdf_exported = scanned.is_pdf_exported;
            chapter_info.is_cbz_exported = scanned.is_cbz_exported;
            // 空目录或损坏目录不视为已下载，保留导出标记以便已导出的 CBZ 仍可阅读，
            // 同时让前端允许重新创建下载任务覆盖空目录。
            if scanned.is_readable {
                chapter_info.chapter_download_dir = Some(scanned.chapter_download_dir.clone());
                chapter_info.is_downloaded = Some(true);
            } else {
                chapter_info.chapter_download_dir = None;
                chapter_info.is_downloaded = None;
            }
        }

        Ok(())
    }

    #[instrument(level = "error", skip_all, fields(comic_id = self.id, comic_title = self.name))]
    /// 为旧版本目录补建章节元数据。
    fn create_chapter_metadata_for_old_version(
        &self,
        comic_download_dir: &Path,
    ) -> eyre::Result<()> {
        let mut chapter_dirs = HashSet::new();
        for entry in std::fs::read_dir(comic_download_dir)?.filter_map(Result::ok) {
            let Ok(file_type) = entry.file_type() else {
                continue; // coverage-exclude: file_type 读取失败的 IO 竞态防御分支
            };
            if !file_type.is_dir() {
                continue;
            }
            chapter_dirs.insert(entry.path());
        }

        for chapter_info in &self.chapter_infos {
            let old_chapter_dir = comic_download_dir.join(&chapter_info.chapter_title);
            let old_chapter_dir_exists = chapter_dirs.contains(&old_chapter_dir);
            let old_chapter_metadata_exists = old_chapter_dir.join("章节元数据.json").exists();
            // 只有确实包含可读图片的旧章节目录才补建元数据；空目录不算已下载，允许重新下载。
            if old_chapter_dir_exists
                && !old_chapter_metadata_exists
                && utils::directory_has_readable_images(&old_chapter_dir)
            {
                // 如果旧版本的章节目录存在，但没有元数据文件，就创建一个
                let mut info = chapter_info.clone();
                info.chapter_download_dir = Some(old_chapter_dir);
                info.is_downloaded = Some(true);
                info.save_chapter_metadata()?;
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::DirNameNormalization,
        responses::{GetComicRespData, RelatedListRespData, SeriesRespData},
        test_support::{comic_json, TestApp},
    };

    /// 测试辅助：resp data。
    fn resp_data(series: Vec<SeriesRespData>) -> GetComicRespData {
        GetComicRespData {
            id: 42,
            name: "测试漫画".to_string(),
            addtime: "2024-01-01".to_string(),
            description: "简介".to_string(),
            total_views: "10".to_string(),
            likes: "3".to_string(),
            series,
            series_id: "100".to_string(),
            comment_total: "0".to_string(),
            author: vec!["作者".to_string()],
            tags: vec!["标签".to_string()],
            works: vec![],
            actors: vec![],
            related_list: vec![RelatedListRespData {
                id: "1".to_string(),
                author: "a".to_string(),
                name: "n".to_string(),
                image: "i".to_string(),
            }],
            liked: true,
            is_favorite: true,
            is_aids: false,
        }
    }

    /// 测试用例：从响应构造漫画并保留章节顺序。
    #[test]
    fn 从响应构造漫画并保留章节顺序() {
        let app = TestApp::new();
        let comic = Comic::from_comic_resp_data(
            &app.app,
            resp_data(vec![
                SeriesRespData {
                    id: "11".to_string(),
                    name: String::new(),
                    sort: "1".to_string(),
                },
                SeriesRespData {
                    id: "12".to_string(),
                    name: "番外".to_string(),
                    sort: "2".to_string(),
                },
                // 非法 id 被过滤掉
                SeriesRespData {
                    id: "abc".to_string(),
                    name: "坏章节".to_string(),
                    sort: "3".to_string(),
                },
            ]),
        )
        .unwrap();

        assert_eq!(comic.id, 42);
        assert_eq!(comic.chapter_infos.len(), 2);
        assert_eq!(comic.chapter_infos[0].chapter_id, 11);
        assert_eq!(comic.chapter_infos[0].chapter_title, "第1话");
        assert_eq!(comic.chapter_infos[1].chapter_title, "第2话 番外");
        assert_eq!(comic.chapter_infos[1].order, 2);
        assert_eq!(comic.is_downloaded, None);
        assert_eq!(comic.related_list.len(), 1);
    }

    /// 测试用例：没有章节时补一个默认章节。
    #[test]
    fn 没有章节时补一个默认章节() {
        let app = TestApp::new();
        let comic = Comic::from_comic_resp_data(&app.app, resp_data(vec![])).unwrap();
        assert_eq!(comic.chapter_infos.len(), 1);
        assert_eq!(comic.chapter_infos[0].chapter_id, 42);
        assert_eq!(comic.chapter_infos[0].chapter_title, "第1话");
    }

    /// 测试用例：已存在的漫画会补齐旧版章节元数据。
    #[test]
    fn 已存在的漫画会补齐旧版章节元数据() {
        let app = TestApp::new();
        let comic_dir = app.download_dir().join("测试漫画");
        let chapter_dir = comic_dir.join("第1话");
        std::fs::create_dir_all(&chapter_dir).unwrap();
        std::fs::write(chapter_dir.join("0001.jpg"), b"x").unwrap();
        std::fs::write(
            comic_dir.join("元数据.json"),
            comic_json(42, "测试漫画", &[11, 12]),
        )
        .unwrap();

        let comic = Comic::from_comic_resp_data(&app.app, resp_data(vec![])).unwrap();
        assert_eq!(comic.is_downloaded, Some(true));
        assert_eq!(
            comic.comic_download_dir.as_deref(),
            Some(comic_dir.as_path())
        );
        // 旧版本目录没有章节元数据，会被补出来
        assert!(chapter_dir.join("章节元数据.json").exists());
        assert_eq!(
            comic.chapter_infos[0].chapter_download_dir.as_deref(),
            Some(chapter_dir.as_path())
        );
    }

    /// 测试用例：update fields 命中下载目录时写入章节状态。
    #[test]
    fn update_fields_命中下载目录时写入章节状态() {
        let app = TestApp::new();
        let comic_dir = app.download_dir().join("漫画");
        let chapter_dir = comic_dir.join("第1话");
        std::fs::create_dir_all(&chapter_dir).unwrap();
        std::fs::write(chapter_dir.join("0001.jpg"), b"x").unwrap();
        std::fs::write(
            chapter_dir.join("章节元数据.json"),
            r#"{"chapterId":11,"chapterTitle":"第1话","order":1,"isPdfExported":true}"#,
        )
        .unwrap();

        let mut comic = Comic {
            id: 1,
            name: "漫画".to_string(),
            chapter_infos: vec![ChapterInfo {
                chapter_id: 11,
                chapter_title: "第1话".to_string(),
                order: 1,
                ..Default::default()
            }],
            ..Default::default()
        };
        let map = HashMap::from([(1_i64, comic_dir.clone())]);
        comic.update_fields(&map, 0).unwrap();

        assert_eq!(comic.is_downloaded, Some(true));
        assert_eq!(comic.comic_download_dir, Some(comic_dir));
        assert_eq!(comic.chapter_infos[0].is_downloaded, Some(true));
        assert!(comic.chapter_infos[0].is_pdf_exported);
        assert_eq!(
            comic.chapter_infos[0].chapter_download_dir,
            Some(chapter_dir)
        );
    }

    /// 测试用例：空章节目录不会被标记为已下载，但保留导出标记且不补建旧版元数据。
    #[test]
    fn 空章节目录不视为已下载() {
        let app = TestApp::new();
        let comic_dir = app.download_dir().join("空目录漫画");
        let chapter_dir = comic_dir.join("第1话");
        std::fs::create_dir_all(&chapter_dir).unwrap();
        std::fs::write(
            chapter_dir.join("章节元数据.json"),
            r#"{"chapterId":11,"chapterTitle":"第1话","order":1,"isCbzExported":true}"#,
        )
        .unwrap();
        let metadata_path = comic_dir.join("元数据.json");
        std::fs::write(&metadata_path, comic_json(8, "空目录漫画", &[11])).unwrap();

        let comic = Comic::from_metadata(&metadata_path, 0).unwrap();
        assert_eq!(comic.is_downloaded, Some(true));
        assert_eq!(comic.chapter_infos[0].is_downloaded, None);
        assert_eq!(comic.chapter_infos[0].chapter_download_dir, None);
        assert!(comic.chapter_infos[0].is_cbz_exported);

        // 旧版目录没有章节元数据且为空时，不补建元数据，章节保持未下载。
        let legacy_dir = comic_dir.join("第2话");
        std::fs::create_dir_all(&legacy_dir).unwrap();
        std::fs::write(
            metadata_path.clone(),
            comic_json(8, "空目录漫画", &[11, 12]),
        )
        .unwrap();
        let comic = Comic::from_metadata(&metadata_path, 0).unwrap();
        assert!(!legacy_dir.join("章节元数据.json").exists());
        assert_eq!(comic.chapter_infos[0].is_downloaded, None);
        assert_eq!(comic.chapter_infos[0].chapter_download_dir, None);
    }

    /// 测试用例：update fields 未命中时保持原样。
    #[test]
    fn update_fields_未命中时保持原样() {
        let mut comic = Comic::default();
        comic.update_fields(&HashMap::new(), 0).unwrap();
        assert!(comic.comic_download_dir.is_none());
        assert!(comic.is_downloaded.is_none());
    }

    /// 测试用例：从元数据文件恢复漫画。
    #[test]
    fn 从元数据文件恢复漫画() {
        let app = TestApp::new();
        let comic_dir = app.download_dir().join("漫画");
        let chapter_dir = comic_dir.join("第1话");
        std::fs::create_dir_all(&chapter_dir).unwrap();
        std::fs::write(chapter_dir.join("0001.jpg"), b"x").unwrap();
        let metadata_path = comic_dir.join("元数据.json");
        std::fs::write(&metadata_path, comic_json(7, "漫画", &[21])).unwrap();
        std::fs::write(
            chapter_dir.join("章节元数据.json"),
            r#"{"chapterId":21,"chapterTitle":"第1话","order":1,"isCbzExported":true}"#,
        )
        .unwrap();

        let comic = Comic::from_metadata(&metadata_path, 0).unwrap();
        assert_eq!(comic.id, 7);
        assert_eq!(
            comic.comic_download_dir.as_deref(),
            Some(comic_dir.as_path())
        );
        assert_eq!(comic.is_downloaded, Some(true));
        assert_eq!(
            comic.chapter_infos[0].chapter_download_dir,
            Some(chapter_dir)
        );
        assert!(comic.chapter_infos[0].is_cbz_exported);
    }

    /// 测试用例：元数据文件损坏时报错。
    #[test]
    fn 元数据文件损坏时报错() {
        let app = TestApp::new();
        let path = app.write("漫画/元数据.json", "{not json");
        let err = Comic::from_metadata(&path, 0).unwrap_err();
        assert!(format!("{err:?}").contains("反序列化"));
    }

    /// 测试用例：元数据文件不存在时报错。
    #[test]
    fn 元数据文件不存在时报错() {
        let app = TestApp::new();
        let path = app.download_dir().join("不存在/元数据.json");
        assert!(Comic::from_metadata(&path, 0).is_err());
    }

    /// 测试用例：获取下载目录名。
    #[test]
    fn 获取下载目录名() {
        let mut comic = Comic::default();
        assert!(comic.get_comic_download_dir_name().is_err());
        comic.comic_download_dir = Some(PathBuf::from("/data/downloads/漫画名"));
        assert_eq!(comic.get_comic_download_dir_name().unwrap(), "漫画名");
    }

    /// 测试用例：计算导出目录。
    #[test]
    fn 计算导出目录() {
        let app = TestApp::new();
        let mut comic = Comic::default();
        assert!(comic.get_comic_export_dir(&app.app).is_err());

        let comic_dir = app.download_dir().join("分类/漫画");
        comic.comic_download_dir = Some(comic_dir);
        assert_eq!(
            comic.get_comic_export_dir(&app.app).unwrap(),
            app.export_dir().join("分类/漫画")
        );
    }

    /// 测试用例：漫画目录不在下载目录下时报错。
    #[test]
    fn 漫画目录不在下载目录下时报错() {
        let app = TestApp::new();
        let comic = Comic {
            comic_download_dir: Some(PathBuf::from("/elsewhere/漫画")),
            ..Default::default()
        };
        assert!(comic.get_comic_export_dir(&app.app).is_err());
    }

    /// 测试用例：has download dir fields 需要漫画和全部章节都就绪。
    #[test]
    fn has_download_dir_fields_需要漫画和全部章节都就绪() {
        let mut comic = Comic {
            chapter_infos: vec![ChapterInfo::default()],
            ..Default::default()
        };
        assert!(!comic.has_download_dir_fields());
        comic.comic_download_dir = Some(PathBuf::from("/d/漫画"));
        assert!(!comic.has_download_dir_fields());
        comic.chapter_infos[0].chapter_download_dir = Some(PathBuf::from("/d/漫画/第1话"));
        assert!(comic.has_download_dir_fields());
    }

    /// 测试用例：按格式补全下载目录字段。
    #[test]
    fn 按格式补全下载目录字段() {
        let app = TestApp::new();
        let mut comic = Comic {
            id: 3,
            name: "漫画".to_string(),
            author: vec!["作者".to_string()],
            chapter_infos: vec![
                ChapterInfo {
                    chapter_id: 31,
                    chapter_title: "第1话".to_string(),
                    order: 1,
                    ..Default::default()
                },
                ChapterInfo {
                    chapter_id: 32,
                    chapter_title: "第2话".to_string(),
                    order: 2,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        comic.ensure_download_dir_fields(&app.app).unwrap();
        assert!(comic.has_download_dir_fields());
        assert_eq!(
            comic.comic_download_dir,
            Some(app.download_dir().join("漫画"))
        );
        assert_eq!(
            comic.chapter_infos[0].chapter_download_dir,
            Some(app.download_dir().join("漫画/第1话"))
        );

        // 已经就绪时不会重复计算
        let before = comic.chapter_infos[0].chapter_download_dir.clone();
        comic.ensure_download_dir_fields(&app.app).unwrap();
        assert_eq!(comic.chapter_infos[0].chapter_download_dir, before);
    }

    /// 测试用例：没有章节时无法补全目录。
    #[test]
    fn 没有章节时无法补全目录() {
        let app = TestApp::new();
        let mut comic = Comic::default();
        assert!(comic.update_download_dir_fields_by_fmt(&app.app).is_err());
    }

    /// 测试用例：保存元数据时去掉运行时字段并创建目录。
    #[test]
    fn 保存元数据时去掉运行时字段并创建目录() {
        let app = TestApp::new();
        let comic_dir = app.download_dir().join("新漫画");
        let mut comic = Comic {
            id: 1,
            name: "新漫画".to_string(),
            comic_download_dir: Some(comic_dir.clone()),
            is_downloaded: Some(true),
            chapter_infos: vec![ChapterInfo {
                chapter_id: 1,
                chapter_title: "第1话".to_string(),
                order: 1,
                is_downloaded: Some(true),
                chapter_download_dir: Some(comic_dir.join("第1话")),
                ..Default::default()
            }],
            ..Default::default()
        };

        comic.save_comic_metadata().unwrap();
        let raw = std::fs::read_to_string(comic_dir.join("元数据.json")).unwrap();
        assert!(raw.contains("\"id\": 1"));
        assert!(!raw.contains("isDownloaded"));
        assert!(!raw.contains("comicDownloadDir"));

        comic.comic_download_dir = None;
        assert!(comic.save_comic_metadata().is_err());
    }

    /// 测试用例：仅在元数据缺失或为空时保存。
    #[test]
    fn 仅在元数据缺失或为空时保存() {
        let app = TestApp::new();
        let comic_dir = app.download_dir().join("漫画");
        std::fs::create_dir_all(&comic_dir).unwrap();
        let mut comic = Comic {
            id: 2,
            name: "漫画".to_string(),
            comic_download_dir: Some(comic_dir.clone()),
            ..Default::default()
        };

        // 文件不存在：会写入
        comic.ensure_comic_metadata().unwrap();
        assert!(comic_dir.join("元数据.json").exists());

        // 已有内容：不覆盖
        std::fs::write(comic_dir.join("元数据.json"), "{\"id\":999}").unwrap();
        comic.ensure_comic_metadata().unwrap();
        assert_eq!(
            std::fs::read_to_string(comic_dir.join("元数据.json")).unwrap(),
            "{\"id\":999}"
        );

        // 空文件：重新写入
        std::fs::write(comic_dir.join("元数据.json"), "").unwrap();
        comic.ensure_comic_metadata().unwrap();
        assert!(std::fs::read_to_string(comic_dir.join("元数据.json"))
            .unwrap()
            .contains("\"id\": 2"));

        comic.comic_download_dir = None;
        assert!(comic.ensure_comic_metadata().is_err());
    }

    /// 测试用例：封面路径固定在漫画目录。
    #[test]
    fn 封面路径固定在漫画目录() {
        let mut comic = Comic::default();
        assert!(comic.get_cover_path().is_err());
        comic.comic_download_dir = Some(PathBuf::from("/d/漫画"));
        assert_eq!(
            comic.get_cover_path().unwrap(),
            PathBuf::from("/d/漫画/cover.jpg")
        );
    }

    /// 测试用例：自定义目录格式影响章节路径。
    #[test]
    fn 自定义目录格式影响章节路径() {
        let app = TestApp::new();
        {
            let mut config = app.app.config_ref().write();
            config.dir_fmt = "{author}/{comic_title}/{order}".to_string();
            config.dir_name_normalization = DirNameNormalization::Disabled;
        }
        let mut comic = Comic {
            id: 4,
            name: "漫画".to_string(),
            author: vec!["作者".to_string()],
            chapter_infos: vec![ChapterInfo {
                chapter_id: 41,
                chapter_title: "第1话".to_string(),
                order: 1,
                ..Default::default()
            }],
            ..Default::default()
        };
        comic.ensure_download_dir_fields(&app.app).unwrap();
        assert_eq!(
            comic.comic_download_dir,
            Some(app.download_dir().join("作者/漫画"))
        );
        assert_eq!(
            comic.chapter_infos[0].chapter_download_dir,
            Some(app.download_dir().join("作者/漫画/1"))
        );
    }
}

/// 深度覆盖：章节字段刷新的缺失分支。
#[cfg(test)]
mod deep_coverage_tests {
    use super::*;

    /// 缺少漫画目录字段时报错；目录不存在时直接返回成功。
    #[test]
    fn 章节字段刷新覆盖缺失目录() {
        let mut comic = Comic::default();
        assert!(comic.update_chapter_infos_fields(0).is_err());

        comic.comic_download_dir = Some(PathBuf::from("/jmcomic-不存在的漫画目录"));
        assert!(comic.update_chapter_infos_fields(0).is_ok());
    }
}
