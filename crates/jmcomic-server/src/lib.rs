//! JMComic Web 服务库：路由、鉴权与存储拆成可测试模块，`main.rs` 只保留启动装配。

// 公开 API 必须有中文文档注释。
#![deny(missing_docs)]

pub mod auth;
pub mod backup;
pub mod bootstrap;
pub mod cache;
pub mod config_service;
pub mod db;
pub mod error;
pub mod flight;
pub mod inventory;
pub mod library;
pub mod maintenance;
/// 在线阅读：章节图片清单缓存与同源图片代理。
pub mod online_reader;
pub mod reader;
pub mod router;
/// HTTP 路由处理函数。
pub mod routes;
pub mod state;
pub mod storage;
/// 已下载漫画的更新检查与自动轮询。
pub mod update_check;

#[cfg(test)]
mod api_tests;
#[cfg(test)]
pub mod test_support;

#[cfg(test)]
mod manager_tests;

pub use router::{build_router, listen_addr, resolve_listen_addr, DEFAULT_PORT};
