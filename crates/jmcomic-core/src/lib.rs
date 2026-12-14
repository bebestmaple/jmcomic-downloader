//! 与桌面壳无关的核心业务库。
//!
//! 该 crate 不依赖 Tauri，HTTP 服务和 CLI 都通过 [`AppHandle`] 使用这里的业务能力。

// yaserde 的派生宏在生成反序列化代码时会产生当前编译器判定为不可达的分支，
// 这是宏实现的已知问题，无法在业务代码里消除，因此仅在 crate 级别放行该 lint。
#![allow(unreachable_code)]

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
#[cfg(test)]
pub mod test_support;
pub mod types;
pub mod utils;

pub use app::AppHandle;
pub use paths::AppPaths;
pub use task::{TaskRecord, TaskStore};
