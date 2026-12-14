use serde::{Deserialize, Serialize};
use specta::Type;

/// 热门排行时间范围。
/// 排行榜周期：日、周、月。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum RankingPeriod {
    /// 日榜。
    Day,
    /// 周榜。
    Week,
    /// 月榜。
    Month,
}

impl RankingPeriod {
    /// `/categories/filter` 使用“排序_时间”的组合参数。
    pub fn order(&self) -> &'static str {
        match self {
            RankingPeriod::Day => "mv_t",
            RankingPeriod::Week => "mv_w",
            RankingPeriod::Month => "mv_m",
        }
    }
}

/// 排行分类，取值与移动端 `/categories/filter` 的 `c` 参数一致。
/// 排行榜分类。
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum RankingCategory {
    #[default]
    /// 全部。
    All,
    /// 同人分类。
    Doujin,
    /// 单篇分类。
    Single,
    /// 短篇分类。
    Short,
    /// 其他错误。
    Another,
    /// 韩漫分类。
    Hanman,
    /// 美漫分类。
    Meiman,
    /// 同人 Cosplay 分类。
    DoujinCosplay,
    /// 3D 分类。
    ThreeD,
    /// 英文站。
    EnglishSite,
}

impl RankingCategory {
    /// 返回排行榜分类对应的上游参数。
    pub fn as_str(&self) -> &'static str {
        match self {
            RankingCategory::All => "0",
            RankingCategory::Doujin => "doujin",
            RankingCategory::Single => "single",
            RankingCategory::Short => "short",
            RankingCategory::Another => "another",
            RankingCategory::Hanman => "hanman",
            RankingCategory::Meiman => "meiman",
            RankingCategory::DoujinCosplay => "doujin_cosplay",
            RankingCategory::ThreeD => "3D",
            RankingCategory::EnglishSite => "english_site",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试辅助：maps period to order value。
    #[test]
    fn maps_period_to_order_value() {
        assert_eq!(RankingPeriod::Day.order(), "mv_t");
        assert_eq!(RankingPeriod::Week.order(), "mv_w");
        assert_eq!(RankingPeriod::Month.order(), "mv_m");
    }

    /// 测试辅助：maps category to query value。
    #[test]
    fn maps_category_to_query_value() {
        assert_eq!(RankingCategory::All.as_str(), "0");
        assert_eq!(RankingCategory::Doujin.as_str(), "doujin");
        assert_eq!(RankingCategory::Single.as_str(), "single");
        assert_eq!(RankingCategory::Short.as_str(), "short");
        assert_eq!(RankingCategory::Another.as_str(), "another");
        assert_eq!(RankingCategory::Hanman.as_str(), "hanman");
        assert_eq!(RankingCategory::Meiman.as_str(), "meiman");
        assert_eq!(RankingCategory::DoujinCosplay.as_str(), "doujin_cosplay");
        assert_eq!(RankingCategory::ThreeD.as_str(), "3D");
        assert_eq!(RankingCategory::EnglishSite.as_str(), "english_site");
    }

    /// 测试辅助：all category is default。
    #[test]
    fn all_category_is_default() {
        assert_eq!(RankingCategory::default(), RankingCategory::All);
    }

    /// 测试辅助：serde uses variant names。
    #[test]
    fn serde_uses_variant_names() {
        assert_eq!(
            serde_json::to_value(RankingPeriod::Week).unwrap(),
            serde_json::json!("Week")
        );
        assert_eq!(
            serde_json::to_value(RankingCategory::DoujinCosplay).unwrap(),
            serde_json::json!("DoujinCosplay")
        );
        assert_eq!(
            serde_json::from_value::<RankingCategory>(serde_json::json!("ThreeD")).unwrap(),
            RankingCategory::ThreeD
        );
        assert!(serde_json::from_value::<RankingCategory>(serde_json::json!("3D")).is_err());
    }
}
