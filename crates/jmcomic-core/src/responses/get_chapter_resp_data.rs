use serde::{Deserialize, Serialize};
use specta::Type;

use super::SeriesRespData;

/// 章节详情响应：图片清单和打散信息。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GetChapterRespData {
    /// 主键 ID。
    pub id: i64,
    /// 系列列表。
    pub series: Vec<SeriesRespData>,
    /// 标签列表。
    pub tags: String,
    /// 名称。
    pub name: String,
    /// 图片列表。
    pub images: Vec<String>,
    /// 上架时间。
    pub addtime: String,
    #[serde(rename = "series_id")]
    /// 系列 ID。
    pub series_id: String,
    #[serde(rename = "is_favorite")]
    /// 是否已收藏。
    pub is_favorite: bool,
    /// 是否已点赞。
    pub liked: bool,
}
