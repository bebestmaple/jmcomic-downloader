mod get_chapter_resp_data;
mod get_comic_resp_data;
mod get_favorite_resp_data;
mod get_user_profile_resp_data;
mod get_weekly_info_resp_data;
mod get_weekly_resp_data;
mod promote_resp;
mod search_resp;
mod toggle_favorite_resp_data;

pub use get_chapter_resp_data::*;
pub use get_comic_resp_data::*;
pub use get_favorite_resp_data::*;
pub use get_user_profile_resp_data::*;
pub use get_weekly_info_resp_data::*;
pub use get_weekly_resp_data::*;
pub use promote_resp::*;
pub use search_resp::*;
pub use toggle_favorite_resp_data::*;

use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
/// JM 上游通用响应信封：code、data 和错误消息。
pub struct JmResp {
    /// 状态码。
    pub code: i64,
    /// 业务数据。
    pub data: serde_json::Value,
    #[serde(default)]
    /// 上游错误信息。
    pub error_msg: String,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
/// 漫画系列信息。
pub struct SeriesRespData {
    /// 主键 ID。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 排序方式。
    pub sort: String,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
/// 漫画分类。
pub struct CategoryRespData {
    /// 主键 ID。
    pub id: Option<String>,
    /// 标题。
    pub title: Option<String>,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
/// 漫画子分类。
pub struct CategorySubRespData {
    /// 主键 ID。
    pub id: Option<String>,
    /// 标题。
    pub title: Option<String>,
}

/// 把字符串或数字形式的 ID 反序列化为 i64。
pub fn string_to_i64<'de, D>(d: D) -> Result<i64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde_json::Value;
    let value: Value = serde::Deserialize::deserialize(d)?;

    match value {
        #[allow(clippy::cast_possible_truncation)]
        Value::Number(n) => Ok(n.as_i64().unwrap_or(0)),
        Value::String(s) => Ok(s.parse().unwrap_or(0)),
        // 推荐和分类接口在无数据时可能返回 null，按 0 处理。
        Value::Null => Ok(0),
        _ => Err(serde::de::Error::custom(
            "`string_to_i64` 失败，value类型不是 `Number`、`String` 或 `Null`",
        )),
    }
}
