use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use specta::Type;

/// 前端日志查看器使用的结构化日志元数据。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct LogMetadata {
    /// 时间戳。
    pub timestamp: String,
    /// 等级。
    pub level: LogLevel,
    /// 结构化字段。
    pub fields: HashMap<String, serde_json::Value>,
    /// 日志目标模块。
    pub target: String,
    /// 文件名。
    pub filename: String,
    /// 源码行号。
    pub line_number: i64,
    #[serde(default)]
    /// 日志跨度。
    pub span: serde_json::Value,
    #[serde(default)]
    /// 日志跨度列表。
    pub spans: Vec<LogSpan>,
}

/// 日志关联的 tracing span 信息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct LogSpan {
    /// 名称。
    pub name: String,
    #[serde(flatten)]
    /// 其他扩展字段。
    pub other_fields: HashMap<String, serde_json::Value>,
}

/// 日志级别。
#[derive(Default, Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Type)]
pub enum LogLevel {
    #[serde(rename = "TRACE")]
    /// 跟踪级别。
    Trace,
    #[default]
    #[serde(rename = "DEBUG")]
    /// 调试级别。
    Debug,
    #[serde(rename = "INFO")]
    /// 信息级别。
    Info,
    #[serde(rename = "WARN")]
    /// 警告级别。
    Warn,
    #[serde(rename = "ERROR")]
    /// 错误级别。
    Error,
}
