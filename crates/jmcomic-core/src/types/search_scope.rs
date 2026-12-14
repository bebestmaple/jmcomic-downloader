use serde::{Deserialize, Serialize};
use specta::Type;

/// 搜索范围，对应移动端 `/search` 的 `main_tag`。
/// 搜索范围：站内、作品、作者、标签或角色。
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum SearchScope {
    #[default]
    /// 站内搜索。
    Site,
    /// 作品分类。
    Work,
    /// 作者分类。
    Author,
    /// 标签分类。
    Tag,
    /// 演员分类。
    Actor,
}

impl SearchScope {
    /// 返回上游接口使用的范围数值。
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试辅助：maps scope to main tag。
    #[test]
    fn maps_scope_to_main_tag() {
        assert_eq!(SearchScope::Site.as_i64(), 0);
        assert_eq!(SearchScope::Work.as_i64(), 1);
        assert_eq!(SearchScope::Author.as_i64(), 2);
        assert_eq!(SearchScope::Tag.as_i64(), 3);
        assert_eq!(SearchScope::Actor.as_i64(), 4);
    }

    /// 测试辅助：site is default scope。
    #[test]
    fn site_is_default_scope() {
        assert_eq!(SearchScope::default(), SearchScope::Site);
    }

    /// 测试辅助：serde uses variant names。
    #[test]
    fn serde_uses_variant_names() {
        assert_eq!(
            serde_json::to_value(SearchScope::Actor).unwrap(),
            serde_json::json!("Actor")
        );
        assert_eq!(
            serde_json::from_value::<SearchScope>(serde_json::json!("Tag")).unwrap(),
            SearchScope::Tag
        );
        assert!(serde_json::from_value::<SearchScope>(serde_json::json!("site")).is_err());
    }
}
