use serde::{Deserialize, Serialize};
use specta::Type;

/// 收藏夹排序方式：收藏时间或更新时间。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum FavoriteSort {
    /// 按收藏时间排序。
    FavoriteTime,
    /// 按更新时间排序。
    UpdateTime,
}

impl FavoriteSort {
    /// 返回上游接口使用的排序参数。
    pub fn as_str(&self) -> &'static str {
        match self {
            FavoriteSort::FavoriteTime => "mr",
            FavoriteSort::UpdateTime => "mp",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用例：排序参数映射到站点参数。
    #[test]
    fn 排序参数映射到站点参数() {
        assert_eq!(FavoriteSort::FavoriteTime.as_str(), "mr");
        assert_eq!(FavoriteSort::UpdateTime.as_str(), "mp");
    }

    /// 测试用例：可以序列化与反序列化。
    #[test]
    fn 可以序列化与反序列化() {
        let json = serde_json::to_string(&FavoriteSort::UpdateTime).unwrap();
        assert_eq!(json, "\"UpdateTime\"");
        let parsed: FavoriteSort = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, FavoriteSort::UpdateTime);
    }
}
