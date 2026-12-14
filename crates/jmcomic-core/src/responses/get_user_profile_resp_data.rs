use serde::{Deserialize, Serialize};
use specta::Type;

use super::string_to_i64;

/// JM 用户资料响应。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GetUserProfileRespData {
    /// 用户 ID。
    pub uid: String,
    /// 用户名。
    pub username: String,
    /// 邮箱地址。
    pub email: String,
    /// 邮箱是否已验证。
    pub emailverified: String,
    /// 头像地址。
    pub photo: String,
    /// 文件名。
    pub fname: String,
    /// 性别。
    pub gender: String,
    /// 消息内容。
    pub message: Option<String>,
    #[serde(deserialize_with = "string_to_i64")]
    /// 金币数量。
    pub coin: i64,
    #[serde(rename = "album_favorites")]
    /// 相册收藏数。
    pub album_favorites: i64,
    /// 签名字段。
    pub s: String,
    #[serde(rename = "level_name")]
    /// 等级名称。
    pub level_name: String,
    /// 等级。
    pub level: i64,
    /// 下一等级所需经验。
    pub next_level_exp: i64,
    /// 经验值。
    pub exp: String,
    /// 经验百分比。
    pub exp_percent: f64,
    #[serde(rename = "album_favorites_max")]
    /// 相册收藏上限。
    pub album_favorites_max: i64,
    #[serde(rename = "ad_free")]
    /// 是否免广告。
    pub ad_free: bool,
    /// 收费金额。
    pub charge: String,
    /// Cookie 容器。
    pub jar: String,
    #[serde(rename = "invitation_qrcode")]
    /// 邀请二维码。
    pub invitation_qrcode: String,
    #[serde(rename = "invitation_url")]
    /// 邀请链接。
    pub invitation_url: String,
    #[serde(rename = "invited_cnt")]
    /// 已邀请人数。
    pub invited_cnt: String,
}
