use serde::Serialize;
use specta::Type;

/// 命令层统一返回类型，成功返回数据、失败返回可序列化错误。
pub type CommandResult<T> = Result<T, CommandError>;

/// 可序列化的命令错误，供前端直接展示标题与详情。
#[derive(Debug, Type, Serialize)]
pub struct CommandError {
    /// 错误标题。
    pub err_title: String,
    /// 消息内容。
    pub message: String,
}

impl CommandError {
    /// 把任意错误包装为带标题的 `CommandError`。
    pub fn from<E>(err_title: &str, err: E) -> Self
    where
        E: Into<eyre::Report>,
    {
        let message = format!("{:?}", err.into());
        tracing::error!(err_title, message);
        Self {
            err_title: err_title.to_string(),
            message,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用例：command error 保留标题和完整错误链。
    #[test]
    fn command_error_保留标题和完整错误链() {
        let report = eyre::eyre!("底层失败").wrap_err("中间层");
        let error = CommandError::from("下载失败", report);
        assert_eq!(error.err_title, "下载失败");
        assert!(error.message.contains("中间层"));
        assert!(error.message.contains("底层失败"));
    }

    /// 测试用例：command error 可以直接从字符串构造。
    #[test]
    fn command_error_可以直接从字符串构造() {
        let error = CommandError::from("标题", eyre::eyre!("纯文本错误"));
        assert_eq!(error.err_title, "标题");
        assert!(error.message.contains("纯文本错误"));
    }

    /// 测试用例：command error 可以被序列化。
    #[test]
    fn command_error_可以被序列化() {
        let error = CommandError::from("标题", eyre::eyre!("错误"));
        let json = serde_json::to_value(&error).unwrap();
        assert_eq!(json["err_title"], "标题");
        assert!(json["message"].as_str().unwrap().contains("错误"));
    }
}
