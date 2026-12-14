use std::{collections::HashMap, path::PathBuf};

use crate::app::AppHandle;
use eyre::WrapErr;
use serde::{Deserialize, Serialize};
use specta::Type;
use tracing::instrument;

use crate::{
    responses::{
        CategoryRespData, CategorySubRespData, ComicInFavoriteRespData, FavoriteFolderRespData,
        GetFavoriteRespData,
    },
    utils,
};

/// 收藏夹分页结果，包含漫画列表、文件夹和总数。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GetFavoriteResult {
    /// 列表数据。
    pub list: Vec<ComicInFavorite>,
    /// 收藏夹列表。
    pub folder_list: Vec<FavoriteFolderRespData>,
    /// 总数。
    pub total: i64,
    /// 数量。
    pub count: i64,
}

impl GetFavoriteResult {
    /// 把收藏夹响应转换为分页结果。
    #[instrument(level = "error", skip_all)]
    pub fn from_resp_data(
        app: &AppHandle,
        resp_data: GetFavoriteRespData,
    ) -> eyre::Result<GetFavoriteResult> {
        let id_to_dir_map = utils::create_id_to_dir_map(app)?;

        let list = resp_data
            .list
            .into_iter()
            .map(|comic| ComicInFavorite::from_resp_data(comic, &id_to_dir_map))
            .collect::<eyre::Result<_>>()?;

        let total: i64 = resp_data.total.parse().wrap_err("将total解析为i64失败")?;

        let get_favorite_result = GetFavoriteResult {
            list,
            folder_list: resp_data.folder_list,
            total,
            count: resp_data.count,
        };

        Ok(get_favorite_result)
    }
}

/// 收藏夹中的漫画条目。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ComicInFavorite {
    /// 主键 ID。
    pub id: i64,
    /// 作者列表。
    pub author: String,
    /// 简介。
    pub description: Option<String>,
    /// 名称。
    pub name: String,
    /// 最新章节。
    pub latest_ep: Option<String>,
    /// 最新章节 ID。
    pub latest_ep_aid: Option<String>,
    /// 图片地址。
    pub image: String,
    /// 分类信息。
    pub category: CategoryRespData,
    /// 子分类信息。
    pub category_sub: CategorySubRespData,
    /// 是否已下载。
    pub is_downloaded: bool,
    /// 漫画下载目录。
    pub comic_download_dir: PathBuf,
}

impl ComicInFavorite {
    /// 把收藏夹响应转换为领域结果。
    pub fn from_resp_data(
        resp_data: ComicInFavoriteRespData,
        id_to_dir_map: &HashMap<i64, PathBuf>,
    ) -> eyre::Result<ComicInFavorite> {
        let id: i64 = resp_data.id.parse().wrap_err("将id解析为i64失败")?;

        let mut comic = ComicInFavorite {
            id,
            author: resp_data.author,
            description: resp_data.description,
            name: resp_data.name,
            latest_ep: resp_data.latest_ep,
            latest_ep_aid: resp_data.latest_ep_aid,
            image: resp_data.image,
            category: resp_data.category,
            category_sub: resp_data.category_sub,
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
    use super::*;
    use crate::{
        responses::{CategoryRespData, CategorySubRespData, FavoriteFolderRespData},
        test_support::TestApp,
    };

    /// 测试辅助：favorite resp。
    fn favorite_resp(id: &str, total: &str) -> GetFavoriteRespData {
        GetFavoriteRespData {
            list: vec![ComicInFavoriteRespData {
                id: id.to_string(),
                author: "作者".to_string(),
                description: Some("简介".to_string()),
                name: "漫画".to_string(),
                latest_ep: Some("第2话".to_string()),
                latest_ep_aid: Some("22".to_string()),
                image: "cover.jpg".to_string(),
                category: CategoryRespData {
                    id: Some("1".to_string()),
                    title: Some("分类".to_string()),
                },
                category_sub: CategorySubRespData {
                    id: Some("2".to_string()),
                    title: Some("子分类".to_string()),
                },
            }],
            folder_list: vec![FavoriteFolderRespData {
                fid: "f1".to_string(),
                uid: "u1".to_string(),
                name: "默认".to_string(),
            }],
            total: total.to_string(),
            count: 1,
        }
    }

    /// 测试用例：收藏结果解析并标记已下载。
    #[test]
    fn 收藏结果解析并标记已下载() {
        let app = TestApp::new();
        let comic_dir = app.download_dir().join("漫画");
        std::fs::create_dir_all(&comic_dir).unwrap();
        std::fs::write(
            comic_dir.join("元数据.json"),
            crate::test_support::comic_json(88, "漫画", &[1]),
        )
        .unwrap();

        let result = GetFavoriteResult::from_resp_data(&app.app, favorite_resp("88", "1")).unwrap();
        assert_eq!(result.total, 1);
        assert_eq!(result.count, 1);
        assert_eq!(result.folder_list.len(), 1);
        assert!(result.list[0].is_downloaded);
        assert_eq!(result.list[0].comic_download_dir, comic_dir);
        assert_eq!(result.list[0].latest_ep.as_deref(), Some("第2话"));
    }

    /// 测试用例：未下载的收藏保持空目录。
    #[test]
    fn 未下载的收藏保持空目录() {
        let app = TestApp::new();
        let result = GetFavoriteResult::from_resp_data(&app.app, favorite_resp("99", "1")).unwrap();
        assert!(!result.list[0].is_downloaded);
        assert!(result.list[0].comic_download_dir.as_os_str().is_empty());
    }

    /// 测试用例：id 非法时报错。
    #[test]
    fn id_非法时报错() {
        let app = TestApp::new();
        let err =
            GetFavoriteResult::from_resp_data(&app.app, favorite_resp("bad", "1")).unwrap_err();
        assert!(err.to_string().contains("解析为i64失败"));
    }

    /// 测试用例：total 非法时报错。
    #[test]
    fn total_非法时报错() {
        let app = TestApp::new();
        let err =
            GetFavoriteResult::from_resp_data(&app.app, favorite_resp("1", "bad")).unwrap_err();
        assert!(err.to_string().contains("total"));
    }
}
