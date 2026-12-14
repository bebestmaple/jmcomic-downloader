//! 可恢复下载任务快照与持久化接口。

use serde::{Deserialize, Serialize};

use crate::{
    downloader::download_task_state::DownloadTaskState,
    types::{ChapterInfo, Comic},
};

/// 下载任务的持久化快照。
///
/// 恢复任务不能只依赖内存里的章节 ID：服务重启后仍需要漫画、章节标题、
/// 下载格式和目录信息，才能继续写入同一个目录。这里保存最小可恢复快照。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRecord {
    pub chapter_id: i64,
    pub comic_id: i64,
    pub comic_name: String,
    pub chapter_info: ChapterInfo,
    pub comic: Comic,
    pub state: DownloadTaskState,
    pub downloaded_img_count: u32,
    pub total_img_count: u32,
    pub error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 下载任务持久化接口；由服务端数据库实现，core 只依赖该 trait。
pub trait TaskStore: Send + Sync {
    /// 插入或更新一条任务快照。
    fn upsert_task(&self, record: &TaskRecord) -> eyre::Result<()>;
    /// 只更新任务的进度和状态。
    fn update_task_progress(
        &self,
        chapter_id: i64,
        state: DownloadTaskState,
        downloaded_img_count: u32,
        total_img_count: u32,
    ) -> eyre::Result<()>;
    /// 删除指定章节的任务快照。
    fn delete_task(&self, chapter_id: i64) -> eyre::Result<()>;
    /// 加载全部未完成任务快照，供启动恢复。
    fn load_tasks(&self) -> eyre::Result<Vec<TaskRecord>>;
}
