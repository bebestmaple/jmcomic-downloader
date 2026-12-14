use serde::{Deserialize, Serialize};
use specta::Type;

/// 搜索结果排序方式。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum SearchSort {
    /// 最新排序。
    Latest,
    /// 浏览量分类。
    View,
    /// 图片分类。
    Picture,
    /// 点赞分类。
    Like,
}

impl SearchSort {
    /// 返回上游接口使用的排序参数。
    pub fn as_str(&self) -> &'static str {
        match self {
            SearchSort::Latest => "mr",
            SearchSort::View => "mv",
            SearchSort::Picture => "mp",
            SearchSort::Like => "tf",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用例：搜索排序参数映射到站点参数。
    #[test]
    fn 搜索排序参数映射到站点参数() {
        assert_eq!(SearchSort::Latest.as_str(), "mr");
        assert_eq!(SearchSort::View.as_str(), "mv");
        assert_eq!(SearchSort::Picture.as_str(), "mp");
        assert_eq!(SearchSort::Like.as_str(), "tf");
    }
}
