use serde::{Deserialize, Serialize};
use specta::Type;

/// 热门排行时间范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum RankingPeriod {
    Day,
    Week,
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
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum RankingCategory {
    #[default]
    All,
    Doujin,
    Single,
    Short,
    Another,
    Hanman,
    Meiman,
    DoujinCosplay,
    ThreeD,
    EnglishSite,
}

impl RankingCategory {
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
