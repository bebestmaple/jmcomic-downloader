use std::{collections::HashMap, path::PathBuf};

use crate::app::AppHandle;
use serde::{Deserialize, Serialize};
use specta::Type;
use tracing::instrument;

use crate::{
    responses::{string_to_i64, ComicInWeeklyRespData, GetWeeklyRespData},
    types::{Category, CategorySub},
    utils,
};

/// 每周必看结果，包含漫画列表和档期信息。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct GetWeeklyResult {
    /// 总数。
    pub total: i64,
    /// 列表数据。
    pub list: Vec<ComicInWeekly>,
}

impl GetWeeklyResult {
    /// 把每周必看响应转换为领域结果。
    #[instrument(level = "error", skip_all)]
    pub fn from_resp_data(app: &AppHandle, resp_data: GetWeeklyRespData) -> eyre::Result<Self> {
        let id_to_dir_map = utils::create_id_to_dir_map(app)?;

        let list = resp_data
            .list
            .into_iter()
            .map(|comic| ComicInWeekly::from_resp_data(comic, &id_to_dir_map))
            .collect();

        let get_weekly_result = GetWeeklyResult {
            total: resp_data.total,
            list,
        };

        Ok(get_weekly_result)
    }
}

/// 每周必看中的漫画条目。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(default)]
pub struct ComicInWeekly {
    #[serde(deserialize_with = "string_to_i64")]
    /// 主键 ID。
    pub id: i64,
    /// 作者列表。
    pub author: String,
    /// 简介。
    pub description: String,
    /// 名称。
    pub name: String,
    /// 图片地址。
    pub image: String,
    /// 分类信息。
    pub category: Category,
    /// 子分类信息。
    pub category_sub: CategorySub,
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

impl ComicInWeekly {
    /// 把每周必看响应转换为领域结果。
    pub fn from_resp_data(
        resp_data: ComicInWeeklyRespData,
        id_to_dir_map: &HashMap<i64, PathBuf>,
    ) -> ComicInWeekly {
        let mut comic = ComicInWeekly {
            id: resp_data.id,
            author: resp_data.author,
            description: resp_data.description,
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

        comic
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
        responses::ComicInWeeklyRespData,
        test_support::TestApp,
        types::{Category, CategorySub},
    };

    /// 测试辅助：weekly resp。
    fn weekly_resp(id: i64) -> GetWeeklyRespData {
        GetWeeklyRespData {
            total: 1,
            list: vec![ComicInWeeklyRespData {
                id,
                author: "作者".to_string(),
                description: "简介".to_string(),
                name: "漫画".to_string(),
                image: "cover.jpg".to_string(),
                category: Category {
                    id: Some("1".to_string()),
                    title: Some("分类".to_string()),
                },
                category_sub: CategorySub::default(),
                liked: true,
                is_favorite: false,
                update_at: 123,
            }],
        }
    }

    /// 测试用例：每周必看解析并标记已下载。
    #[test]
    fn 每周必看解析并标记已下载() {
        let app = TestApp::new();
        let comic_dir = app.download_dir().join("漫画");
        std::fs::create_dir_all(&comic_dir).unwrap();
        std::fs::write(
            comic_dir.join("元数据.json"),
            crate::test_support::comic_json(66, "漫画", &[1]),
        )
        .unwrap();

        let result = GetWeeklyResult::from_resp_data(&app.app, weekly_resp(66)).unwrap();
        assert_eq!(result.total, 1);
        assert!(result.list[0].is_downloaded);
        assert_eq!(result.list[0].comic_download_dir, comic_dir);
    }

    /// 测试用例：未下载的每周必看保持空目录。
    #[test]
    fn 未下载的每周必看保持空目录() {
        let app = TestApp::new();
        let result = GetWeeklyResult::from_resp_data(&app.app, weekly_resp(67)).unwrap();
        assert!(!result.list[0].is_downloaded);
        assert!(result.list[0].comic_download_dir.as_os_str().is_empty());
    }

    /// 测试用例：字符串 id 反序列化为整数。
    #[test]
    fn 字符串_id_反序列化为整数() {
        let resp: GetWeeklyRespData = serde_json::from_str(
            r#"{"total":1,"list":[{"id":"42","author":"a","description":"d","name":"n","image":"i","category":{},"category_sub":{},"liked":false,"is_favorite":false,"update_at":0}]}"#,
        )
        .unwrap();
        assert_eq!(resp.list[0].id, 42);
    }
}
