use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

#[derive(Debug)]
pub struct AppError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

pub type ApiResult<T> = Result<T, AppError>;

impl AppError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized", message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden", message)
    }

    pub fn internal(error: impl std::fmt::Display) -> Self {
        tracing::error!(error = %error, "服务端内部错误");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            "服务端内部错误",
        )
    }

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
    fn from(error: eyre::Report) -> Self {
        Self::internal(error)
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(error: rusqlite::Error) -> Self {
        Self::internal(error)
    }
}

impl From<serde_json::Error> for AppError {
    fn from(error: serde_json::Error) -> Self {
        Self::internal(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn permission_error() -> eyre::Report {
        eyre::Report::new(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Permission denied (os error 13)",
        ))
        .wrap_err("读取章节页面失败")
    }

    #[test]
    fn 权限错误会附带排查提示() {
        let error = AppError::from_eyre("读取章节页面失败", permission_error());
        assert_eq!(error.code, "permission_denied");
        assert!(error.message.contains("PUID/PGID"), "{}", error.message);
    }

    #[test]
    fn 其他错误保持原提示() {
        let error = AppError::from_eyre("读取章节页面失败", eyre::eyre!("文件不存在"));
        assert_eq!(error.code, "operation_failed");
        assert_eq!(error.message, "读取章节页面失败");
    }
}
