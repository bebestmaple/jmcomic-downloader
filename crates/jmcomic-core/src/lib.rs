//! 与桌面壳无关的核心业务库。
//!
//! 该 crate 不依赖 Tauri，HTTP 服务和 CLI 都通过 [`AppHandle`] 使用这里的业务能力。

pub mod api_failover;
pub mod app;
pub mod config;
pub mod downloader;
pub mod errors;
pub mod events;
pub mod export;
pub mod extensions;
pub mod jm_client;
pub mod logger;
pub mod paths;
pub mod responses;
pub mod task;
pub mod types;
pub mod utils;

pub use app::AppHandle;
pub use paths::AppPaths;
pub use task::{TaskRecord, TaskStore};
