//! 统一 HTTP 错误类型与 JSON 错误响应。

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

/// 统一的 HTTP 业务错误，包含状态码、机器可读 code 和中文消息。
#[derive(Debug)]
pub struct AppError {
    /// 状态。
    pub status: StatusCode,
    /// 状态码。
    pub code: &'static str,
    /// 消息内容。
    pub message: String,
}

/// 业务处理器的统一返回类型。
pub type ApiResult<T> = Result<T, AppError>;

impl AppError {
    /// 创建带状态码和错误码的业务错误。
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    /// 构造 400 参数错误。
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }

    /// 构造 401 未登录错误。
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized", message)
    }

    /// 构造 404 资源不存在错误。
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    /// 构造 403 禁止访问错误。
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden", message)
    }

    /// 构造 500 内部错误，并把详细原因写入日志。
    pub fn internal(error: impl std::fmt::Display) -> Self {
        tracing::error!(error = %error, "服务端内部错误");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            "服务端内部错误",
        )
    }

    /// 把 `eyre::Report` 转成业务错误，并识别常见的目录权限问题。
    pub fn from_eyre(context: &str, error: eyre::Report) -> Self {
        tracing::error!(error = ?error, context, "业务操作失败");
        // 容器里最常见的失败是挂载目录属主不对，直接把排查方向写进提示，省得用户只看一句“读取失败”。
        let permission_denied = error
            .chain()
            .filter_map(|cause| cause.downcast_ref::<std::io::Error>())
            .any(|io_error| io_error.kind() == std::io::ErrorKind::PermissionDenied);
        if permission_denied {
            return Self::new(
                StatusCode::BAD_REQUEST,
                "permission_denied",
                format!("{context}：文件权限不足，请检查数据目录属主与容器 PUID/PGID 设置"),
            );
        }
        Self::new(StatusCode::BAD_REQUEST, "operation_failed", context)
    }
}

impl IntoResponse for AppError {
    /// 把应用错误转换为 HTTP 响应。
    fn into_response(self) -> Response {
        let body = Json(json!({
            "error": {
                "code": self.code,
                "message": self.message,
            }
        }));
        (self.status, body).into_response()
    }
}

impl From<eyre::Report> for AppError {
    /// 把 eyre 错误转换为应用错误。
    fn from(error: eyre::Report) -> Self {
        Self::internal(error)
    }
}

impl From<rusqlite::Error> for AppError {
    /// 把 eyre 错误转换为应用错误。
    fn from(error: rusqlite::Error) -> Self {
        Self::internal(error)
    }
}

impl From<serde_json::Error> for AppError {
    /// 把 eyre 错误转换为应用错误。
    fn from(error: serde_json::Error) -> Self {
        Self::internal(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试辅助：permission error。
    fn permission_error() -> eyre::Report {
        eyre::Report::new(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Permission denied (os error 13)",
        ))
        .wrap_err("读取章节页面失败")
    }

    /// 测试用例：权限错误会附带排查提示。
    #[test]
    fn 权限错误会附带排查提示() {
        let error = AppError::from_eyre("读取章节页面失败", permission_error());
        assert_eq!(error.code, "permission_denied");
        assert!(error.message.contains("PUID/PGID"), "{}", error.message);
    }

    /// 测试用例：其他错误保持原提示。
    #[test]
    fn 其他错误保持原提示() {
        let error = AppError::from_eyre("读取章节页面失败", eyre::eyre!("文件不存在"));
        assert_eq!(error.code, "operation_failed");
        assert_eq!(error.message, "读取章节页面失败");
    }

    /// 测试用例：常用构造器返回对应的状态码与错误码。
    #[test]
    fn 常用构造器返回对应状态码() {
        assert_eq!(
            AppError::bad_request("参数错误").status,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(AppError::bad_request("参数错误").code, "bad_request");
        assert_eq!(
            AppError::unauthorized("请先登录").status,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(AppError::not_found("不存在").code, "not_found");
        assert_eq!(
            AppError::forbidden("禁止访问").status,
            StatusCode::FORBIDDEN
        );
        let internal = AppError::internal("数据库炸了");
        assert_eq!(internal.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(internal.message, "服务端内部错误");
    }

    /// 测试用例：错误响应是统一的 JSON 结构。
    #[tokio::test]
    async fn 错误响应是统一_json_结构() {
        let response = AppError::not_found("漫画不存在").into_response();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["error"]["code"], "not_found");
        assert_eq!(json["error"]["message"], "漫画不存在");
    }

    /// 测试用例：eyre、SQLite 与 JSON 错误都会转成 500。
    #[test]
    fn 底层错误统一转换为内部错误() {
        let eyre_error = AppError::from(eyre::eyre!("底层失败"));
        assert_eq!(eyre_error.status, StatusCode::INTERNAL_SERVER_ERROR);

        let sqlite_error = AppError::from(rusqlite::Error::InvalidQuery);
        assert_eq!(sqlite_error.code, "internal_error");

        let json_error =
            AppError::from(serde_json::from_str::<serde_json::Value>("not json").unwrap_err());
        assert_eq!(json_error.status, StatusCode::INTERNAL_SERVER_ERROR);
    }
}
