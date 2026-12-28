//! 与桌面壳无关的核心业务库。
//!
//! 该 crate 不依赖 Tauri，HTTP 服务和 CLI 都通过 [`AppHandle`] 使用这里的业务能力。

// yaserde 的派生宏在生成反序列化代码时会产生当前编译器判定为不可达的分支，
// 这是宏实现的已知问题，无法在业务代码里消除，因此仅在 crate 级别放行该 lint。
#![allow(unreachable_code)]
// 公开 API 必须有中文文档注释，避免后续新增接口再次缺失说明。
#![deny(missing_docs)]

pub mod api_failover;
pub mod app;
/// 章节图片清单与打散还原。
pub mod chapter_media;
/// 章节落盘替换、元数据写入与封面下载公共逻辑。
pub mod chapter_storage;
pub mod config;
/// 下载器：任务调度、章节下载与图片落盘。
pub mod downloader;
/// 命令层错误类型与序列化。
pub mod errors;
pub mod events;
pub mod export;
pub mod extensions;
pub mod jm_client;
pub mod logger;
pub mod paths;
/// JM 上游接口的原始响应结构。
pub mod responses;
pub mod task;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
/// 领域类型与前后端共享数据结构。
pub mod types;
pub mod utils;

pub use app::AppHandle;
pub use paths::AppPaths;
pub use task::{TaskRecord, TaskStore};
