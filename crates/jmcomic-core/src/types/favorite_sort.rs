use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum FavoriteSort {
    FavoriteTime,
    UpdateTime,
}

impl FavoriteSort {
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

    #[test]
    fn 排序参数映射到站点参数() {
        assert_eq!(FavoriteSort::FavoriteTime.as_str(), "mr");
        assert_eq!(FavoriteSort::UpdateTime.as_str(), "mp");
    }

    #[test]
    fn 可以序列化与反序列化() {
        let json = serde_json::to_string(&FavoriteSort::UpdateTime).unwrap();
        assert_eq!(json, "\"UpdateTime\"");
        let parsed: FavoriteSort = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, FavoriteSort::UpdateTime);
    }
}
