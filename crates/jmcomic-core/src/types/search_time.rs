use serde::{Deserialize, Serialize};
use specta::Type;

/// 搜索时间范围，对应移动端 `/search` 的 `t`。
/// 搜索时间范围：全部、今天、本周、本月。
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum SearchTime {
    #[default]
    /// 全部。
    All,
    /// 日榜。
    Day,
    /// 周榜。
    Week,
    /// 月榜。
    Month,
}

impl SearchTime {
    /// 返回上游接口使用的时间参数。
    pub fn as_str(&self) -> &'static str {
        match self {
            SearchTime::All => "a",
            SearchTime::Day => "t",
            SearchTime::Week => "w",
            SearchTime::Month => "m",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试辅助：maps time to query value。
    #[test]
    fn maps_time_to_query_value() {
        assert_eq!(SearchTime::All.as_str(), "a");
        assert_eq!(SearchTime::Day.as_str(), "t");
        assert_eq!(SearchTime::Week.as_str(), "w");
        assert_eq!(SearchTime::Month.as_str(), "m");
    }

    /// 测试辅助：all time is default。
    #[test]
    fn all_time_is_default() {
        assert_eq!(SearchTime::default(), SearchTime::All);
    }

    /// 测试辅助：serde uses variant names。
    #[test]
    fn serde_uses_variant_names() {
        assert_eq!(
            serde_json::to_value(SearchTime::Month).unwrap(),
            serde_json::json!("Month")
        );
        assert_eq!(
            serde_json::from_value::<SearchTime>(serde_json::json!("Day")).unwrap(),
            SearchTime::Day
        );
        assert!(serde_json::from_value::<SearchTime>(serde_json::json!("m")).is_err());
    }
}
