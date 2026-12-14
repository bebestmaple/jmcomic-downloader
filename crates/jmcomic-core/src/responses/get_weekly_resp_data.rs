use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{
    responses::string_to_i64,
    types::{Category, CategorySub},
};

/// 每周必看接口响应。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct GetWeeklyRespData {
    /// 总数。
    pub total: i64,
    /// 列表数据。
    pub list: Vec<ComicInWeeklyRespData>,
}

/// 每周必看中的漫画 JSON 结构。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct ComicInWeeklyRespData {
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
}
