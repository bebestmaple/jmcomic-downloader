use serde::{Deserialize, Serialize};
use specta::Type;

/// 搜索时间范围，对应移动端 `/search` 的 `t`。
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum SearchTime {
    #[default]
    All,
    Day,
    Week,
    Month,
}

impl SearchTime {
    pub fn as_str(&self) -> &'static str {
        match self {
            SearchTime::All => "a",
            SearchTime::Day => "t",
            SearchTime::Week => "w",
            SearchTime::Month => "m",
        }
    }
}
