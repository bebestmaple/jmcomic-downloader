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

pub trait TaskStore: Send + Sync {
    fn upsert_task(&self, record: &TaskRecord) -> eyre::Result<()>;
    fn update_task_progress(
        &self,
        chapter_id: i64,
        state: DownloadTaskState,
        downloaded_img_count: u32,
        total_img_count: u32,
    ) -> eyre::Result<()>;
    fn delete_task(&self, chapter_id: i64) -> eyre::Result<()>;
    fn load_tasks(&self) -> eyre::Result<Vec<TaskRecord>>;
}
