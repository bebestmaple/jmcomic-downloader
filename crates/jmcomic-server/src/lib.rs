//! JMComic Web 服务库：路由、鉴权与存储拆成可测试模块，`main.rs` 只保留启动装配。

pub mod auth;
pub mod config_service;
pub mod db;
pub mod error;
pub mod maintenance;
pub mod reader;
pub mod router;
pub mod routes;
pub mod state;

#[cfg(test)]
mod api_tests;
#[cfg(test)]
pub mod test_support;

pub use router::{build_router, listen_addr, resolve_listen_addr, DEFAULT_PORT};
