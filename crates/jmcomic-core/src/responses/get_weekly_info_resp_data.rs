use serde::{Deserialize, Serialize};
use specta::Type;

/// 每周必看档期与分类的元信息响应。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct GetWeeklyInfoRespData {
    pub categories: Vec<CategoryInWeeklyInfo>,
    #[serde(rename = "type")]
    pub type_field: Vec<WeeklyType>,
}

/// 每周必看档期。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct CategoryInWeeklyInfo {
    pub id: String,
    pub title: String,
    pub time: String,
}

/// 每周必看分类。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct WeeklyType {
    pub id: String,
    pub title: String,
}
