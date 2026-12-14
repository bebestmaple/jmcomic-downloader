use serde::{Deserialize, Serialize};
use specta::Type;

/// 每周必看档期与分类的元信息响应。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct GetWeeklyInfoRespData {
    /// 分类列表。
    pub categories: Vec<CategoryInWeeklyInfo>,
    #[serde(rename = "type")]
    /// 类型字段。
    pub type_field: Vec<WeeklyType>,
}

/// 每周必看档期。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct CategoryInWeeklyInfo {
    /// 主键 ID。
    pub id: String,
    /// 标题。
    pub title: String,
    /// 时间范围。
    pub time: String,
}

/// 每周必看分类。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct WeeklyType {
    /// 主键 ID。
    pub id: String,
    /// 标题。
    pub title: String,
}
