use serde::{Deserialize, Serialize};
use specta::Type;

use super::SeriesRespData;

/// 漫画详情响应：元数据、章节和关联信息。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GetComicRespData {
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
    /// 系列列表。
    pub series: Vec<SeriesRespData>,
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
}

/// 漫画详情中的关联作品。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RelatedListRespData {
    /// 主键 ID。
    pub id: String,
    /// 作者列表。
    pub author: String,
    /// 名称。
    pub name: String,
    /// 图片地址。
    pub image: String,
}
