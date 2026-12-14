//! 下载任务状态枚举。

use serde::{Deserialize, Serialize};
use specta::Type;

/// 下载任务状态机：排队、下载中、暂停、完成、失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum DownloadTaskState {
    Pending,
    Downloading,
    Paused,
    Completed,
    Failed,
}
