use serde::{Deserialize, Serialize};
use specta::Type;

use super::{CategoryRespData, CategorySubRespData, ComicInSearchRespData};

/// /promote 接口返回的首页推荐分区
///
/// 接口返回的是一个数组，每个元素是一个推荐分区。分区里的 id 有时是数字有时是字符串，
/// 这里只解析真正用得到的 content；分区内“禁漫書庫”“禁漫小說”等条目会缺少 category、
/// category_sub 字段，liked、is_favorite 也可能是 null，所以用宽松的结构接收
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PromoteSectionRespData {
    #[serde(default)]
    pub content: Vec<PromoteComicRespData>,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PromoteComicRespData {
    pub id: String,
    pub author: String,
    pub name: String,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub category: Option<CategoryRespData>,
    #[serde(default)]
    pub category_sub: Option<CategorySubRespData>,
    #[serde(default)]
    pub liked: Option<bool>,
    #[serde(default)]
    pub is_favorite: Option<bool>,
    #[serde(default)]
    pub update_at: Option<i64>,
}

impl From<PromoteComicRespData> for ComicInSearchRespData {
    fn from(comic: PromoteComicRespData) -> Self {
        ComicInSearchRespData {
            id: comic.id,
            author: comic.author,
            name: comic.name,
            image: comic.image.unwrap_or_default(),
            category: comic.category.unwrap_or_default(),
            category_sub: comic.category_sub.unwrap_or_default(),
            liked: comic.liked.unwrap_or_default(),
            is_favorite: comic.is_favorite.unwrap_or_default(),
            update_at: comic.update_at.unwrap_or_default(),
        }
    }
}
