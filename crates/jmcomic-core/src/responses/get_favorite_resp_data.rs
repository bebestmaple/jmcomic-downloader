use serde::{Deserialize, Serialize};
use specta::Type;

use super::{CategoryRespData, CategorySubRespData};

/// 收藏夹接口响应。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GetFavoriteRespData {
    /// 列表数据。
    pub list: Vec<ComicInFavoriteRespData>,
    #[serde(rename = "folder_list")]
    /// 收藏夹列表。
    pub folder_list: Vec<FavoriteFolderRespData>,
    /// 总数。
    pub total: String,
    /// 数量。
    pub count: i64,
}

/// 收藏夹中的漫画 JSON 结构。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ComicInFavoriteRespData {
    /// 主键 ID。
    pub id: String,
    /// 作者列表。
    pub author: String,
    /// 简介。
    pub description: Option<String>,
    /// 名称。
    pub name: String,
    #[serde(rename = "latest_ep")]
    /// 最新章节。
    pub latest_ep: Option<String>,
    #[serde(rename = "latest_ep_aid")]
    /// 最新章节 ID。
    pub latest_ep_aid: Option<String>,
    /// 图片地址。
    pub image: String,
    /// 分类信息。
    pub category: CategoryRespData,
    #[serde(rename = "category_sub")]
    /// 子分类信息。
    pub category_sub: CategorySubRespData,
}

/// 收藏夹文件夹。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteFolderRespData {
    #[serde(rename = "FID")]
    /// 收藏夹 ID。
    pub fid: String,
    #[serde(rename = "UID")]
    /// 用户 ID。
    pub uid: String,
    /// 名称。
    pub name: String,
}
