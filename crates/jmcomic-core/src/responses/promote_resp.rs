use serde::{Deserialize, Serialize};
use specta::Type;

use super::{CategoryRespData, CategorySubRespData, ComicInSearchRespData};

/// /promote 接口返回的首页推荐分区
///
/// 接口返回的是一个数组，每个元素是一个推荐分区。分区里的 id 有时是数字有时是字符串，
/// 这里只解析真正用得到的 content；分区内“禁漫書庫”“禁漫小說”等条目会缺少 category、
/// category_sub 字段，liked、is_favorite 也可能是 null，所以用宽松的结构接收
/// 推荐位分组，包含标题和内容列表。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PromoteSectionRespData {
    #[serde(default)]
    /// 内容。
    pub content: Vec<PromoteComicRespData>,
}

/// 推荐位中的漫画条目。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PromoteComicRespData {
    /// 主键 ID。
    pub id: String,
    /// 作者列表。
    pub author: String,
    /// 名称。
    pub name: String,
    #[serde(default)]
    /// 图片地址。
    pub image: Option<String>,
    #[serde(default)]
    /// 分类信息。
    pub category: Option<CategoryRespData>,
    #[serde(default)]
    /// 子分类信息。
    pub category_sub: Option<CategorySubRespData>,
    #[serde(default)]
    /// 是否已点赞。
    pub liked: Option<bool>,
    #[serde(default)]
    /// 是否已收藏。
    pub is_favorite: Option<bool>,
    #[serde(default)]
    /// 更新时间。
    pub update_at: Option<i64>,
}

impl From<PromoteComicRespData> for ComicInSearchRespData {
    /// 把推广位响应转换为统一漫画条目。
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// 测试辅助：converts all optional promote fields。
    #[test]
    fn converts_all_optional_promote_fields() {
        let comic = PromoteComicRespData {
            id: "477089".to_string(),
            author: "作者".to_string(),
            name: "作品".to_string(),
            image: Some("https://example.test/cover.jpg".to_string()),
            category: Some(CategoryRespData {
                id: Some("1".to_string()),
                title: Some("同人".to_string()),
            }),
            category_sub: Some(CategorySubRespData {
                id: Some("2".to_string()),
                title: Some("单本".to_string()),
            }),
            liked: Some(true),
            is_favorite: Some(true),
            update_at: Some(123),
        };

        let converted = ComicInSearchRespData::from(comic);

        assert_eq!(converted.id, "477089");
        assert_eq!(converted.author, "作者");
        assert_eq!(converted.name, "作品");
        assert_eq!(converted.image, "https://example.test/cover.jpg");
        assert_eq!(converted.category.title.as_deref(), Some("同人"));
        assert_eq!(converted.category_sub.title.as_deref(), Some("单本"));
        assert!(converted.liked);
        assert!(converted.is_favorite);
        assert_eq!(converted.update_at, 123);
    }

    /// 测试辅助：defaults missing promote fields。
    #[test]
    fn defaults_missing_promote_fields() {
        let comic = PromoteComicRespData {
            id: "1".to_string(),
            author: "作者".to_string(),
            name: "作品".to_string(),
            ..Default::default()
        };

        let converted = ComicInSearchRespData::from(comic);

        assert_eq!(converted.image, "");
        assert_eq!(converted.category, CategoryRespData::default());
        assert_eq!(converted.category_sub, CategorySubRespData::default());
        assert!(!converted.liked);
        assert!(!converted.is_favorite);
        assert_eq!(converted.update_at, 0);
    }

    /// 测试辅助：parses section with missing content。
    #[test]
    fn parses_section_with_missing_content() {
        let section: PromoteSectionRespData = serde_json::from_value(json!({})).unwrap();

        assert!(section.content.is_empty());
    }
}
