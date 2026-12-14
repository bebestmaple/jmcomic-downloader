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
    pub event: String,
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
    #[serde(rename_all = "camelCase")]
    Speed { speed: String },

    #[serde(rename_all = "camelCase")]
    Sleeping { chapter_id: i64, remaining_sec: u64 },

    #[serde(rename_all = "camelCase")]
    TaskCreate {
        state: DownloadTaskState,
        comic_id: i64,
        comic_name: String,
        chapter_info: Box<ChapterInfo>,
        downloaded_img_count: u32,
        total_img_count: u32,
    },

    #[serde(rename_all = "camelCase")]
    TaskDelete { chapter_id: i64 },

    #[serde(rename_all = "camelCase")]
    TaskUpdate {
        chapter_id: i64,
        state: DownloadTaskState,
        downloaded_img_count: u32,
        total_img_count: u32,
    },
}

impl Event for DownloadEvent {
    const NAME: &'static str = "download-event";
}

/// 一键下载收藏夹的后台任务事件。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "event", content = "data")]
pub enum DownloadAllFavoritesEvent {
    #[serde(rename_all = "camelCase")]
    GetFavoritesStart,

    #[serde(rename_all = "camelCase")]
    GetComicsProgress { current: i64, total: i64 },

    #[serde(rename_all = "camelCase")]
    StartCreateDownloadTasks {
        comic_id: i64,
        comic_title: String,
        current: i64,
        total: i64,
    },

    #[serde(rename_all = "camelCase")]
    CreatingDownloadTask { comic_id: i64, current: i64 },

    #[serde(rename_all = "camelCase")]
    EndCreateDownloadTasks { comic_id: i64 },

    #[serde(rename_all = "camelCase")]
    GetComicsEnd,
}

impl Event for DownloadAllFavoritesEvent {
    const NAME: &'static str = "download-all-favorites-event";
}

/// 批量更新本地库存的后台任务事件。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "event", content = "data")]
pub enum UpdateDownloadedComicsEvent {
    #[serde(rename_all = "camelCase")]
    GetComicStart { total: i64 },

    #[serde(rename_all = "camelCase")]
    GetComicProgress { current: i64, total: i64 },

    #[serde(rename_all = "camelCase")]
    CreateDownloadTasksStart {
        comic_id: i64,
        comic_title: String,
        current: i64,
        total: i64,
    },

    #[serde(rename_all = "camelCase")]
    CreateDownloadTaskProgress { comic_id: i64, current: i64 },

    #[serde(rename_all = "camelCase")]
    CreateDownloadTasksEnd { comic_id: i64 },

    #[serde(rename_all = "camelCase")]
    GetComicEnd,
}

impl Event for UpdateDownloadedComicsEvent {
    const NAME: &'static str = "update-downloaded-comics-event";
}

/// CBZ 导出进度与结果事件。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "event", content = "data")]
pub enum ExportCbzEvent {
    #[serde(rename_all = "camelCase")]
    Start {
        uuid: String,
        comic_title: String,
        total: u32,
    },
    #[serde(rename_all = "camelCase")]
    Progress { uuid: String, current: u32 },
    #[serde(rename_all = "camelCase")]
    Error { uuid: String },
    #[serde(rename_all = "camelCase")]
    End {
        uuid: String,
        comic_id: i64,
        chapter_export_dir: PathBuf,
    },
}

impl Event for ExportCbzEvent {
    const NAME: &'static str = "export-cbz-event";
}

/// PDF 导出进度与结果事件。
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "event", content = "data")]
pub enum ExportPdfEvent {
    #[serde(rename_all = "camelCase")]
    CreateStart {
        uuid: String,
        comic_title: String,
        total: u32,
    },
    #[serde(rename_all = "camelCase")]
    CreateProgress { uuid: String, current: u32 },
    #[serde(rename_all = "camelCase")]
    CreateError { uuid: String },
    #[serde(rename_all = "camelCase")]
    CreateEnd {
        uuid: String,
        comic_id: i64,
        chapter_export_dir: PathBuf,
    },

    #[serde(rename_all = "camelCase")]
    MergeStart {
        uuid: String,
        comic_title: String,
        total: u32,
    },
    #[serde(rename_all = "camelCase")]
    MergeProgress { uuid: String, current: u32 },
    #[serde(rename_all = "camelCase")]
    MergeError { uuid: String },
    #[serde(rename_all = "camelCase")]
    MergeEnd {
        uuid: String,
        comic_id: i64,
        chapter_export_dir: PathBuf,
    },
}

impl Event for ExportPdfEvent {
    const NAME: &'static str = "export-pdf-event";
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LogEvent {
    pub json_raw: String,
}

impl Event for LogEvent {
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

    /// 测试用例：事件负载不可序列化时报错。
    #[test]
    fn 事件负载不可序列化时报错() {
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
