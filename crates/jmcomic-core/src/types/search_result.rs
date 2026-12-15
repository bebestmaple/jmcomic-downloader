use std::{collections::HashMap, path::PathBuf};

use crate::app::AppHandle;
use eyre::WrapErr;
use serde::{Deserialize, Serialize};
use specta::Type;
use tracing::instrument;

use crate::{
    responses::{
        CategoryRespData, CategorySubRespData, ComicInSearchRespData, SearchResp, SearchRespData,
    },
    utils,
};

use super::Comic;

/// 搜索/推荐结果的两种形态：精选分组或普通列表。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum SearchResultVariant {
    /// 搜索结果。
    SearchResult(SearchResult),
    // 用Box包装Comic，因为Comic比SearchResult大得多
    // 如果不用Box包装，即使SearchResult的类型是SearchResult，也会占用与Comic一样大的内存
    /// 漫画类型。
    Comic(Box<Comic>),
}

impl SearchResultVariant {
    /// 把上游搜索响应转换为结果变体。
    pub fn from_search_resp(
        app: &AppHandle,
        search_resp: SearchResp,
    ) -> eyre::Result<SearchResultVariant> {
        match search_resp {
            SearchResp::SearchRespData(search_resp_data) => {
                let search_result = SearchResult::from_resp_data(app, search_resp_data)?;
                Ok(SearchResultVariant::SearchResult(search_result))
            }
            SearchResp::ComicRespData(get_comic_resp) => {
                let comic = Comic::from_comic_resp_data(app, *get_comic_resp)?;
                Ok(SearchResultVariant::Comic(Box::new(comic)))
            }
        }
    }
}

/// 搜索结果分页模型。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    /// 搜索参数。
    pub search_query: String,
    /// 总数。
    pub total: i64,
    /// 内容。
    pub content: Vec<ComicInSearch>,
}

impl SearchResult {
    /// 把上游搜索数据转换为分页结果。
    #[instrument(level = "error", skip_all)]
    pub fn from_resp_data(
        app: &AppHandle,
        search_resp_data: SearchRespData,
    ) -> eyre::Result<SearchResult> {
        let id_to_dir_map = utils::create_id_to_dir_map(app)?;

        let content = search_resp_data
            .content
            .into_iter()
            .map(|comic| ComicInSearch::from_resp_data(comic, &id_to_dir_map))
            .collect::<eyre::Result<_>>()?;

        let search_result = SearchResult {
            search_query: search_resp_data.search_query,
            total: search_resp_data.total,
            content,
        };

        Ok(search_result)
    }
}

/// 搜索/推荐列表中的漫画条目。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ComicInSearch {
    /// 主键 ID。
    pub id: i64,
    /// 作者列表。
    pub author: String,
    /// 名称。
    pub name: String,
    /// 图片地址。
    pub image: String,
    /// 分类信息。
    pub category: CategoryRespData,
    /// 子分类信息。
    pub category_sub: CategorySubRespData,
    /// 是否已点赞。
    pub liked: bool,
    /// 是否已收藏。
    pub is_favorite: bool,
    /// 更新时间。
    pub update_at: i64,
    /// 是否已下载。
    pub is_downloaded: bool,
    /// 漫画下载目录。
    pub comic_download_dir: PathBuf,
}

impl ComicInSearch {
    /// 把搜索响应转换为领域结果。
    pub fn from_resp_data(
        resp_data: ComicInSearchRespData,
        id_to_dir_map: &HashMap<i64, PathBuf>,
    ) -> eyre::Result<ComicInSearch> {
        let id: i64 = resp_data.id.parse().wrap_err("将id解析为i64失败")?;

        let mut comic = ComicInSearch {
            id,
            author: resp_data.author,
            name: resp_data.name,
            image: resp_data.image,
            category: resp_data.category,
            category_sub: resp_data.category_sub,
            liked: resp_data.liked,
            is_favorite: resp_data.is_favorite,
            update_at: resp_data.update_at,
            is_downloaded: false,
            comic_download_dir: PathBuf::new(),
        };

        comic.update_fields(id_to_dir_map);

        Ok(comic)
    }

    /// 根据本地目录映射标记已下载漫画。
    pub fn update_fields(&mut self, id_to_dir_map: &HashMap<i64, PathBuf>) {
        if let Some(comic_download_dir) = id_to_dir_map.get(&self.id) {
            self.comic_download_dir = comic_download_dir.clone();
            self.is_downloaded = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    /// 测试辅助：resp data。
    fn resp_data() -> ComicInSearchRespData {
        ComicInSearchRespData {
            id: "7".to_string(),
            author: "作者".to_string(),
            name: "作品".to_string(),
            image: "https://example.test/cover.jpg".to_string(),
            category: CategoryRespData {
                id: Some("1".to_string()),
                title: Some("同人".to_string()),
            },
            category_sub: CategorySubRespData {
                id: Some("2".to_string()),
                title: Some("单本".to_string()),
            },
            liked: true,
            is_favorite: true,
            update_at: 123,
        }
    }

    /// 测试辅助：converts search comic and marks it downloaded。
    #[test]
    fn converts_search_comic_and_marks_it_downloaded() {
        let mut id_to_dir_map = HashMap::new();
        id_to_dir_map.insert(7, PathBuf::from("/downloads/作品"));

        let comic = ComicInSearch::from_resp_data(resp_data(), &id_to_dir_map).unwrap();

        assert_eq!(comic.id, 7);
        assert_eq!(comic.author, "作者");
        assert_eq!(comic.name, "作品");
        assert_eq!(comic.image, "https://example.test/cover.jpg");
        assert_eq!(comic.category.title.as_deref(), Some("同人"));
        assert_eq!(comic.category_sub.title.as_deref(), Some("单本"));
        assert!(comic.liked);
        assert!(comic.is_favorite);
        assert_eq!(comic.update_at, 123);
        assert!(comic.is_downloaded);
        assert_eq!(comic.comic_download_dir, PathBuf::from("/downloads/作品"));
    }

    /// 测试辅助：leaves unmatched comic as not downloaded。
    #[test]
    fn leaves_unmatched_comic_as_not_downloaded() {
        let id_to_dir_map = HashMap::new();

        let comic = ComicInSearch::from_resp_data(resp_data(), &id_to_dir_map).unwrap();

        assert!(!comic.is_downloaded);
        assert!(comic.comic_download_dir.as_os_str().is_empty());
    }

    /// 测试辅助：rejects non numeric comic id。
    #[test]
    fn rejects_non_numeric_comic_id() {
        let mut data = resp_data();
        data.id = "not-an-id".to_string();

        let result = ComicInSearch::from_resp_data(data, &HashMap::new());

        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("id"));
    }

    /// 测试辅助：builds search result and marks downloaded items。
    #[tokio::test]
    async fn builds_search_result_and_marks_downloaded_items() {
        use crate::{app::AppHandle, config::Config, paths::AppPaths, responses::SearchRespData};

        let temp_dir = tempfile::tempdir().unwrap();
        let paths = AppPaths {
            data_dir: temp_dir.path().to_path_buf(),
            download_dir: temp_dir.path().join("downloads"),
            export_dir: temp_dir.path().join("exports"),
            temp_dir: temp_dir.path().join("tmp"),
            logs_dir: temp_dir.path().join("logs"),
            db_path: temp_dir.path().join("db/jmcomic.db"),
            secrets_dir: temp_dir.path().join("secrets"),
            static_dir: temp_dir.path().join("dist"),
        };
        paths.create_dirs().unwrap();
        std::fs::create_dir_all(paths.download_dir.join("已下载作品")).unwrap();
        std::fs::write(
            paths.download_dir.join("已下载作品/元数据.json"),
            r#"{"id":7}"#,
        )
        .unwrap();

        let mut config = Config::default_for(&paths);
        config.dir_scan_cache_ttl_sec = 0;
        let app = AppHandle::new(paths, config);

        let result = SearchResult::from_resp_data(
            &app,
            SearchRespData {
                search_query: "测试".to_string(),
                total: 2,
                content: vec![
                    resp_data(),
                    ComicInSearchRespData {
                        id: "8".to_string(),
                        name: "未下载作品".to_string(),
                        ..Default::default()
                    },
                ],
            },
        )
        .unwrap();

        assert_eq!(result.search_query, "测试");
        assert_eq!(result.total, 2);
        assert_eq!(result.content.len(), 2);
        assert!(result.content[0].is_downloaded);
        assert_eq!(
            result.content[0].comic_download_dir,
            temp_dir.path().join("downloads/已下载作品")
        );
        assert!(!result.content[1].is_downloaded);
    }

    /// 测试辅助：serializes search result with frontend field names。
    #[test]
    fn serializes_search_result_with_frontend_field_names() {
        let result = SearchResult {
            search_query: "测试".to_string(),
            total: 1,
            content: vec![ComicInSearch::from_resp_data(resp_data(), &HashMap::new()).unwrap()],
        };

        let value = serde_json::to_value(&result).unwrap();
        let comic = &value["content"][0];

        assert_eq!(value["searchQuery"], "测试");
        assert_eq!(value["total"], 1);
        assert!(comic.get("isDownloaded").is_some());
        assert!(comic.get("comicDownloadDir").is_some());
        assert!(comic.get("categorySub").is_some());
        assert!(comic.get("isFavorite").is_some());
        assert!(comic.get("updateAt").is_some());
        assert!(comic.get("is_downloaded").is_none());
        assert!(comic.get("comic_download_dir").is_none());
    }

    /// 测试辅助：serializes search result variant for frontend discriminator。
    #[test]
    fn serializes_search_result_variant_for_frontend_discriminator() {
        let variant = SearchResultVariant::SearchResult(SearchResult {
            search_query: "测试".to_string(),
            total: 0,
            content: Vec::new(),
        });

        let value = serde_json::to_value(&variant).unwrap();

        assert!(value.get("SearchResult").is_some());
        assert!(value.get("Comic").is_none());
    }

    /// 测试辅助：update fields marks comic after directory appears。
    #[test]
    fn update_fields_marks_comic_after_directory_appears() {
        let mut comic = ComicInSearch::from_resp_data(resp_data(), &HashMap::new()).unwrap();
        let mut id_to_dir_map = HashMap::new();
        id_to_dir_map.insert(7, PathBuf::from("/downloads/作品"));

        comic.update_fields(&id_to_dir_map);

        assert!(comic.is_downloaded);
        assert_eq!(comic.comic_download_dir, PathBuf::from("/downloads/作品"));
    }
}

/// 深度覆盖：搜索接口返回漫画详情变体时的转换路径。
#[cfg(test)]
mod deep_coverage_tests {
    use super::*;
    use crate::{responses::GetComicRespData, test_support::TestApp};

    /// 搜索响应为漫画详情时转换为 `Comic` 变体并补齐本地状态。
    #[test]
    fn search_resp_comic_variant_converts_to_comic() {
        let app = TestApp::new();
        let data = GetComicRespData {
            id: 77,
            name: "详情漫画".to_string(),
            ..Default::default()
        };
        let result = SearchResultVariant::from_search_resp(
            &app.app,
            SearchResp::ComicRespData(Box::new(data)),
        )
        .unwrap();
        match result {
            SearchResultVariant::Comic(comic) => {
                assert_eq!(comic.id, 77);
                assert_eq!(comic.name, "详情漫画");
            }
            other => panic!("期望漫画详情变体，实际为 {other:?}"), // coverage-exclude: 测试断言分支，合法输入不会进入
        }
    }
}
