use serde::{Deserialize, Serialize};
use specta::Type;

use super::{string_to_i64, CategoryRespData, CategorySubRespData, GetComicRespData};

/// 上游重定向响应中的目标地址。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RedirectRespData {
    #[serde(rename = "search_query")]
    /// 搜索参数。
    pub search_query: String,
    /// 总数。
    pub total: i64,
    #[serde(rename = "redirect_aid")]
    /// 跳转目标漫画 ID。
    pub redirect_aid: i64,
}

/// 搜索接口的原始响应，可能是正常结果或需要跳转的提示。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum SearchResp {
    /// 搜索响应。
    SearchRespData(SearchRespData),
    // 用Box包装GetComicRespData，因为GetComicRespData比SearchRespData大得多
    // 如果不用Box包装，即使SearchResp的类型是SearchRespData，也会占用与GetComicRespData一样大的内存
    /// 漫画详情响应。
    ComicRespData(Box<GetComicRespData>),
}

/// 搜索接口响应：漫画列表、总数和可选分组。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchRespData {
    #[serde(rename = "search_query")]
    /// 搜索参数。
    pub search_query: String,
    #[serde(default, deserialize_with = "string_to_i64")]
    /// 总数。
    pub total: i64,
    /// 内容。
    pub content: Vec<ComicInSearchRespData>,
}

/// 搜索结果中的漫画 JSON 结构。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ComicInSearchRespData {
    /// 主键 ID。
    pub id: String,
    #[serde(default)]
    /// 作者列表。
    pub author: String,
    /// 名称。
    pub name: String,
    #[serde(default)]
    /// 图片地址。
    pub image: String,
    #[serde(default)]
    /// 分类信息。
    pub category: CategoryRespData,
    #[serde(default, rename = "category_sub")]
    /// 子分类信息。
    pub category_sub: CategorySubRespData,
    #[serde(default)]
    /// 是否已点赞。
    pub liked: bool,
    #[serde(default, rename = "is_favorite")]
    /// 是否已收藏。
    pub is_favorite: bool,
    #[serde(default, rename = "update_at")]
    /// 更新时间。
    pub update_at: i64,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// 测试辅助：parses full search response。
    #[test]
    fn parses_full_search_response() {
        let value = json!({
            "search_query": "花",
            "total": "1438",
            "content": [{
                "id": "477089",
                "author": "作者",
                "name": "作品",
                "image": "https://example.test/cover.jpg",
                "category": { "id": "1", "title": "同人" },
                "category_sub": { "id": "2", "title": "单本" },
                "liked": true,
                "is_favorite": true,
                "update_at": 123
            }]
        });

        let resp: SearchRespData = serde_json::from_value(value).unwrap();

        assert_eq!(resp.search_query, "花");
        assert_eq!(resp.total, 1438);
        assert_eq!(resp.content.len(), 1);
        let comic = &resp.content[0];
        assert_eq!(comic.id, "477089");
        assert_eq!(comic.author, "作者");
        assert_eq!(comic.name, "作品");
        assert_eq!(comic.image, "https://example.test/cover.jpg");
        assert_eq!(comic.category.title.as_deref(), Some("同人"));
        assert_eq!(comic.category_sub.title.as_deref(), Some("单本"));
        assert!(comic.liked);
        assert!(comic.is_favorite);
        assert_eq!(comic.update_at, 123);
    }

    /// 测试辅助：defaults optional comic fields。
    #[test]
    fn defaults_optional_comic_fields() {
        let value = json!({
            "search_query": "无封面",
            "total": 1,
            "content": [{ "id": "1", "name": "只有必填字段" }]
        });

        let resp: SearchRespData = serde_json::from_value(value).unwrap();
        let comic = &resp.content[0];

        assert_eq!(comic.author, "");
        assert_eq!(comic.image, "");
        assert_eq!(comic.category, CategoryRespData::default());
        assert_eq!(comic.category_sub, CategorySubRespData::default());
        assert!(!comic.liked);
        assert!(!comic.is_favorite);
        assert_eq!(comic.update_at, 0);
    }

    /// 测试辅助：accepts null or invalid total as zero。
    #[test]
    fn accepts_null_or_invalid_total_as_zero() {
        for total in [json!(null), json!("not-a-number"), json!("")] {
            let resp: SearchRespData = serde_json::from_value(json!({
                "search_query": "x",
                "total": total,
                "content": []
            }))
            .unwrap();
            assert_eq!(resp.total, 0);
        }
    }

    /// 测试辅助：uses zero when total is missing。
    #[test]
    fn uses_zero_when_total_is_missing() {
        let resp: SearchRespData = serde_json::from_value(json!({
            "search_query": "x",
            "content": []
        }))
        .unwrap();

        assert_eq!(resp.total, 0);
    }

    /// 测试辅助：rejects non scalar total。
    #[test]
    fn rejects_non_scalar_total() {
        let result = serde_json::from_value::<SearchRespData>(json!({
            "search_query": "x",
            "total": true,
            "content": []
        }));

        assert!(result.is_err());
    }

    /// 测试辅助：serializes with api field names。
    #[test]
    fn serializes_with_api_field_names() {
        let resp = SearchRespData {
            search_query: "花".to_string(),
            total: 1,
            content: vec![ComicInSearchRespData {
                id: "1".to_string(),
                name: "作品".to_string(),
                ..Default::default()
            }],
        };

        let value = serde_json::to_value(&resp).unwrap();

        assert_eq!(value["search_query"], "花");
        assert_eq!(value["total"], 1);
        assert!(value["content"][0].get("category_sub").is_some());
        assert!(value["content"][0].get("categorySub").is_none());
        assert!(value["content"][0].get("is_favorite").is_some());
        assert!(value["content"][0].get("update_at").is_some());
    }
}
