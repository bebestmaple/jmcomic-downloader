//! 进程内事件总线与下载/导出事件定义。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use specta::Type;
use tokio::sync::broadcast;

use crate::{
    app::AppHandle, downloader::download_task_state::DownloadTaskState, types::ChapterInfo,
};

/// 服务端内部事件总线。HTTP 层把这里的事件转发成 SSE。
/// 事件总线中的通用事件，包含事件名和 JSON 数据。
#[derive(Debug, Clone)]
pub struct CoreEvent {
    /// 事件名称。
    pub event: String,
    /// 业务数据。
    pub data: serde_json::Value,
}

/// 进程内广播总线，HTTP 层把事件转成 SSE。
#[derive(Debug, Clone)]
pub struct EventBus {
    sender: broadcast::Sender<CoreEvent>,
}

impl Default for EventBus {
    /// 返回空的事件订阅表。
    fn default() -> Self {
        let (sender, _) = broadcast::channel(2048);
        Self { sender }
    }
}

impl EventBus {
    /// 订阅事件流；每个 SSE 连接持有一个接收端。
    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.sender.subscribe()
    }

    /// 序列化事件并广播；没有订阅者时返回 0。
    pub fn emit<T: Serialize>(&self, event: &'static str, payload: &T) -> eyre::Result<usize> {
        let data = serde_json::to_value(payload)?;
        Ok(self.sender.send(CoreEvent {
            event: event.to_string(),
            data,
        })?)
    }
}

/// 可广播事件类型，提供事件名和发送辅助方法。
pub trait Event: Serialize {
    /// 事件名称常量，供事件总线与前端订阅端匹配。
    const NAME: &'static str;

    /// 把事件发送给所有订阅者，返回实际送达数量。
    fn emit(&self, app: &AppHandle) -> eyre::Result<usize>
    where
        Self: Sized,
    {
        app.events().emit(Self::NAME, self)
    }
}

/// 下载任务事件：速度、等待、创建、删除和进度更新。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "event", content = "data")]
pub enum DownloadEvent {
    /// 下载速度更新。
    #[serde(rename_all = "camelCase")]
    Speed {
        /// 格式化后的速度文本。
        speed: String,
    },

    /// 任务进入等待状态。
    #[serde(rename_all = "camelCase")]
    Sleeping {
        /// 章节 ID。
        chapter_id: i64,
        /// 剩余等待秒数。
        remaining_sec: u64,
    },

    /// 新任务已创建。
    #[serde(rename_all = "camelCase")]
    TaskCreate {
        /// 任务状态。
        state: DownloadTaskState,
        /// 漫画 ID。
        comic_id: i64,
        /// 漫画名称。
        comic_name: String,
        /// 章节信息。
        chapter_info: Box<ChapterInfo>,
        /// 已下载图片数。
        downloaded_img_count: u32,
        /// 图片总数。
        total_img_count: u32,
    },

    /// 任务已删除。
    #[serde(rename_all = "camelCase")]
    TaskDelete {
        /// 章节 ID。
        chapter_id: i64,
    },

    /// 任务状态或进度更新。
    #[serde(rename_all = "camelCase")]
    TaskUpdate {
        /// 章节 ID。
        chapter_id: i64,
        /// 任务状态。
        state: DownloadTaskState,
        /// 已下载图片数。
        downloaded_img_count: u32,
        /// 图片总数。
        total_img_count: u32,
        /// 失败时的错误摘要；非失败状态为空。
        error_reason: Option<String>,
    },
}

impl Event for DownloadEvent {
    /// 下载任务事件的名称。
    const NAME: &'static str = "download-event";
}

/// 一键下载收藏夹的后台任务事件。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "event", content = "data")]
pub enum DownloadAllFavoritesEvent {
    /// 开始获取收藏夹。
    #[serde(rename_all = "camelCase")]
    GetFavoritesStart,

    /// 获取收藏漫画列表的进度。
    #[serde(rename_all = "camelCase")]
    GetComicsProgress {
        /// 当前进度。
        current: i64,
        /// 总数。
        total: i64,
    },

    /// 开始为某本漫画创建下载任务。
    #[serde(rename_all = "camelCase")]
    StartCreateDownloadTasks {
        /// 漫画 ID。
        comic_id: i64,
        /// 漫画标题。
        comic_title: String,
        /// 当前进度。
        current: i64,
        /// 总数。
        total: i64,
    },

    /// 正在创建单个下载任务。
    #[serde(rename_all = "camelCase")]
    CreatingDownloadTask {
        /// 漫画 ID。
        comic_id: i64,
        /// 当前进度。
        current: i64,
    },

    /// 结束为某本漫画创建下载任务。
    #[serde(rename_all = "camelCase")]
    EndCreateDownloadTasks {
        /// 漫画 ID。
        comic_id: i64,
    },

    /// 获取收藏漫画列表结束。
    #[serde(rename_all = "camelCase")]
    GetComicsEnd,
}

impl Event for DownloadAllFavoritesEvent {
    /// 一键下载收藏夹事件的名称。
    const NAME: &'static str = "download-all-favorites-event";
}

/// 批量更新本地库存的后台任务事件。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "event", content = "data")]
pub enum UpdateDownloadedComicsEvent {
    /// 开始获取库存漫画。
    #[serde(rename_all = "camelCase")]
    GetComicStart {
        /// 总数。
        total: i64,
    },

    /// 获取库存漫画的进度。
    #[serde(rename_all = "camelCase")]
    GetComicProgress {
        /// 当前进度。
        current: i64,
        /// 总数。
        total: i64,
    },

    /// 开始为某本漫画创建下载任务。
    #[serde(rename_all = "camelCase")]
    CreateDownloadTasksStart {
        /// 漫画 ID。
        comic_id: i64,
        /// 漫画标题。
        comic_title: String,
        /// 当前进度。
        current: i64,
        /// 总数。
        total: i64,
    },

    /// 创建下载任务的进度。
    #[serde(rename_all = "camelCase")]
    CreateDownloadTaskProgress {
        /// 漫画 ID。
        comic_id: i64,
        /// 当前进度。
        current: i64,
    },

    /// 结束为某本漫画创建下载任务。
    #[serde(rename_all = "camelCase")]
    CreateDownloadTasksEnd {
        /// 漫画 ID。
        comic_id: i64,
    },

    /// 获取库存漫画结束。
    #[serde(rename_all = "camelCase")]
    GetComicEnd,
}

impl Event for UpdateDownloadedComicsEvent {
    /// 更新本地库存事件的名称。
    const NAME: &'static str = "update-downloaded-comics-event";
}

/// 检查已下载漫画是否有更新的事件。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "event", content = "data")]
pub enum CheckDownloadedUpdatesEvent {
    /// 开始检查。
    #[serde(rename_all = "camelCase")]
    Start {
        /// 本轮计划检查的漫画数量。
        total: i64,
    },

    /// 单本漫画检查完成。
    #[serde(rename_all = "camelCase")]
    Progress {
        /// 当前进度。
        current: i64,
        /// 总数。
        total: i64,
        /// 漫画 ID。
        comic_id: i64,
        /// 漫画标题。
        comic_title: String,
        /// 上游章节总数。
        remote_chapters: i64,
        /// 本地已下载章节数。
        local_chapters: i64,
        /// 新增（未下载）章节数。
        missing_chapters: i64,
        /// 最新的未下载章节标题。
        latest_chapter_title: Option<String>,
        /// 是否存在更新。
        has_update: bool,
    },

    /// 检查结束。
    #[serde(rename_all = "camelCase")]
    End {
        /// 实际检查的本数。
        checked: i64,
        /// 其中有更新的本数。
        updated: i64,
        /// 检查失败的本数。
        failed: i64,
        /// 因为未到检查间隔而跳过的本数。
        skipped: i64,
    },
}

impl Event for CheckDownloadedUpdatesEvent {
    /// 检查更新事件的名称。
    const NAME: &'static str = "check-downloaded-updates-event";
}

/// CBZ 导出进度与结果事件。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "event", content = "data")]
pub enum ExportCbzEvent {
    /// 开始导出。
    #[serde(rename_all = "camelCase")]
    Start {
        /// 任务唯一标识。
        uuid: String,
        /// 漫画标题。
        comic_title: String,
        /// 总数。
        total: u32,
    },
    /// 导出处理中。
    #[serde(rename_all = "camelCase")]
    Progress {
        /// 任务唯一标识。
        uuid: String,
        /// 当前进度。
        current: u32,
    },
    /// 导出失败。
    #[serde(rename_all = "camelCase")]
    Error {
        /// 任务唯一标识。
        uuid: String,
    },
    /// 导出结束。
    #[serde(rename_all = "camelCase")]
    End {
        /// 任务唯一标识。
        uuid: String,
        /// 漫画 ID。
        comic_id: i64,
        /// 章节导出目录。
        chapter_export_dir: PathBuf,
    },
}

impl Event for ExportCbzEvent {
    /// CBZ 导出事件的名称。
    const NAME: &'static str = "export-cbz-event";
}

/// PDF 导出进度与结果事件。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "event", content = "data")]
pub enum ExportPdfEvent {
    /// 开始创建章节 PDF。
    #[serde(rename_all = "camelCase")]
    CreateStart {
        /// 任务唯一标识。
        uuid: String,
        /// 漫画标题。
        comic_title: String,
        /// 总数。
        total: u32,
    },
    /// 章节 PDF 创建进度。
    #[serde(rename_all = "camelCase")]
    CreateProgress {
        /// 任务唯一标识。
        uuid: String,
        /// 当前进度。
        current: u32,
    },
    /// 章节 PDF 创建失败。
    #[serde(rename_all = "camelCase")]
    CreateError {
        /// 任务唯一标识。
        uuid: String,
    },
    /// 章节 PDF 创建结束。
    #[serde(rename_all = "camelCase")]
    CreateEnd {
        /// 任务唯一标识。
        uuid: String,
        /// 漫画 ID。
        comic_id: i64,
        /// 章节导出目录。
        chapter_export_dir: PathBuf,
    },

    /// 开始合并 PDF。
    #[serde(rename_all = "camelCase")]
    MergeStart {
        /// 任务唯一标识。
        uuid: String,
        /// 漫画标题。
        comic_title: String,
        /// 总数。
        total: u32,
    },
    /// PDF 合并进度。
    #[serde(rename_all = "camelCase")]
    MergeProgress {
        /// 任务唯一标识。
        uuid: String,
        /// 当前进度。
        current: u32,
    },
    /// PDF 合并失败。
    #[serde(rename_all = "camelCase")]
    MergeError {
        /// 任务唯一标识。
        uuid: String,
    },
    /// PDF 合并结束。
    #[serde(rename_all = "camelCase")]
    MergeEnd {
        /// 任务唯一标识。
        uuid: String,
        /// 漫画 ID。
        comic_id: i64,
        /// 章节导出目录。
        chapter_export_dir: PathBuf,
    },
}

impl Event for ExportPdfEvent {
    /// PDF 导出事件的名称。
    const NAME: &'static str = "export-pdf-event";
}

/// 在线阅读整章保存为正式下载后的事件。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "event", content = "data")]
pub enum OnlineChapterFinalizedEvent {
    /// 整章页面已完整落盘并转为正式下载。
    #[serde(rename_all = "camelCase")]
    Finalized {
        /// 漫画 ID。
        comic_id: i64,
        /// 转为正式下载的章节 ID。
        chapter_id: i64,
    },
}

impl Event for OnlineChapterFinalizedEvent {
    /// 在线阅读整章转正式下载事件的名称。
    const NAME: &'static str = "online-chapter-finalized-event";
}

/// 日志事件负载，携带一行结构化日志 JSON。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LogEvent {
    /// 原始 JSON 日志行。
    pub json_raw: String,
}

impl Event for LogEvent {
    /// 日志事件的名称。
    const NAME: &'static str = "log-event";
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestApp;

    /// 测试用例：订阅者可以收到事件与负载。
    #[test]
    fn 订阅者可以收到事件与负载() {
        let app = TestApp::new();
        let mut receiver = app.app.events().subscribe();
        let sent = DownloadEvent::Speed {
            speed: "1.2MB/s".to_string(),
        }
        .emit(&app.app)
        .unwrap();
        assert_eq!(sent, 1);

        let event = receiver.try_recv().unwrap();
        assert_eq!(event.event, "download-event");
        assert_eq!(event.data["event"], "Speed");
        assert_eq!(event.data["data"]["speed"], "1.2MB/s");
    }

    /// 测试用例：没有订阅者时发送返回错误。
    #[test]
    fn 没有订阅者时发送返回错误() {
        let app = TestApp::new();
        let result = LogEvent {
            json_raw: "{}".to_string(),
        }
        .emit(&app.app);
        assert!(result.is_err());
    }

    /// 测试用例：事件枚举按标签序列化。
    #[test]
    fn 事件枚举按标签序列化() {
        let value = serde_json::to_value(DownloadEvent::TaskDelete { chapter_id: 3 }).unwrap();
        assert_eq!(value["event"], "TaskDelete");
        assert_eq!(value["data"]["chapterId"], 3);
    }

    /// 测试用例：在线阅读整章转正式事件按标签序列化并携带漫画与章节 ID。
    #[test]
    fn 在线阅读整章转正式事件按标签序列化() {
        let value = serde_json::to_value(OnlineChapterFinalizedEvent::Finalized {
            comic_id: 901,
            chapter_id: 12,
        })
        .unwrap();
        assert_eq!(value["event"], "Finalized");
        assert_eq!(value["data"]["comicId"], 901);
        assert_eq!(value["data"]["chapterId"], 12);
    }

    /// 测试用例：事件负载不可序列化时报错。
    #[test]
    fn 事件负载不可序列化时报错() {
        /// 测试辅助：故意无法序列化的事件负载。
        struct Bad;
        impl Serialize for Bad {
            /// 测试辅助：serialize。
            fn serialize<S: serde::Serializer>(&self, _serializer: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("故意失败"))
            }
        }
        let bus = EventBus::default();
        assert!(bus.emit("bad-event", &Bad).is_err());
    }

    /// 测试用例：事件总线可以广播给多个订阅者。
    #[test]
    fn 事件总线可以广播给多个订阅者() {
        let bus = EventBus::default();
        let mut first = bus.subscribe();
        let mut second = bus.subscribe();
        bus.emit("x", &1_u8).unwrap();
        assert_eq!(first.try_recv().unwrap().event, "x");
        assert_eq!(second.try_recv().unwrap().event, "x");
    }
}
