use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use specta::Type;

/// 前端日志查看器使用的结构化日志元数据。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct LogMetadata {
    pub timestamp: String,
    pub level: LogLevel,
    pub fields: HashMap<String, serde_json::Value>,
    pub target: String,
    pub filename: String,
    pub line_number: i64,
    #[serde(default)]
    pub span: serde_json::Value,
    #[serde(default)]
    pub spans: Vec<LogSpan>,
}

/// 日志关联的 tracing span 信息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct LogSpan {
    pub name: String,
    #[serde(flatten)]
    pub other_fields: HashMap<String, serde_json::Value>,
}

/// 日志级别。
#[derive(Default, Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Type)]
pub enum LogLevel {
    #[serde(rename = "TRACE")]
    Trace,
    #[default]
    #[serde(rename = "DEBUG")]
    Debug,
    #[serde(rename = "INFO")]
    Info,
    #[serde(rename = "WARN")]
    Warn,
    #[serde(rename = "ERROR")]
    Error,
}
