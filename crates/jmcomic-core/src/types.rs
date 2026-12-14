mod chapter_info;
mod comic;
mod comic_info;
mod download_format;
mod favorite_sort;
mod get_favorite_result;
mod get_weekly_result;
mod log_metadata;
mod proxy_mode;
mod ranking;
mod search_result;
mod search_scope;
mod search_sort;
mod search_time;

pub use chapter_info::*;
pub use comic::*;
pub use comic_info::*;
pub use download_format::*;
pub use favorite_sort::*;
pub use get_favorite_result::*;
pub use get_weekly_result::*;
pub use log_metadata::*;
pub use proxy_mode::*;
pub use ranking::*;
pub use search_result::*;
pub use search_scope::*;
pub use search_sort::*;
pub use search_time::*;

use serde::{Deserialize, Serialize};
use specta::Type;

/// 漫画分类信息。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct Category {
    /// 主键 ID。
    pub id: Option<String>,
    /// 标题。
    pub title: Option<String>,
}

/// 漫画子分类信息。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct CategorySub {
    /// 主键 ID。
    pub id: Option<String>,
    /// 标题。
    pub title: Option<String>,
}
