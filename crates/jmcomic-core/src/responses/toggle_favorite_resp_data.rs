use serde::{Deserialize, Serialize};
use specta::Type;

/// 切换收藏状态响应。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ToggleFavoriteRespData {
    /// 状态。
    pub status: String,
    /// 消息内容。
    pub msg: String,
    #[serde(rename = "type")]
    /// 收藏切换类型。
    pub toggle_type: ToggleType,
}

/// 收藏切换操作类型：收藏或取消收藏。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ToggleType {
    #[default]
    /// 新增操作。
    Add,
    /// 移除操作。
    Remove,
}
