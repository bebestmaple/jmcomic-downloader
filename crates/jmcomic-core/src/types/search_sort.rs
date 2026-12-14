use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum SearchSort {
    Latest,
    View,
    Picture,
    Like,
}

impl SearchSort {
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

    #[test]
    fn 搜索排序参数映射到站点参数() {
        assert_eq!(SearchSort::Latest.as_str(), "mr");
        assert_eq!(SearchSort::View.as_str(), "mv");
        assert_eq!(SearchSort::Picture.as_str(), "mp");
        assert_eq!(SearchSort::Like.as_str(), "tf");
    }
}
