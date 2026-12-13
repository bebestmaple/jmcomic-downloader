use serde::{Deserialize, Serialize};
use specta::Type;

/// 搜索范围，对应移动端 `/search` 的 `main_tag`。
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum SearchScope {
    #[default]
    Site,
    Work,
    Author,
    Tag,
    Actor,
}

impl SearchScope {
    pub fn as_i64(&self) -> i64 {
        match self {
            SearchScope::Site => 0,
            SearchScope::Work => 1,
            SearchScope::Author => 2,
            SearchScope::Tag => 3,
            SearchScope::Actor => 4,
        }
    }
}
