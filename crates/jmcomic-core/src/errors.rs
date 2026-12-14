use std::panic::Location;

use eyre::EyreHandler;
use serde::Serialize;
use specta::Type;
use tracing::instrument;
use tracing_error::SpanTrace;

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

/// 自定义 eyre 报告处理器，把错误链整理成结构化输出。
struct CustomEyreHandler {
    span_trace: SpanTrace,
    location: Option<&'static Location<'static>>,
}

impl EyreHandler for CustomEyreHandler {
    /// 按调试格式输出错误链。
    fn debug(
        &self,
        error: &(dyn std::error::Error + 'static),
        f: &mut std::fmt::Formatter<'_>,
    ) -> std::fmt::Result {
        use std::fmt::Write;

        let mut buf = String::new();

        writeln!(&mut buf, "Error:")?;
        writeln!(&mut buf, "   0: {error}")?;

        let mut current = error.source();
        let mut i = 1;
        while let Some(cause) = current {
            writeln!(&mut buf, "   {i}: {cause}")?;
            current = cause.source();
            i += 1;
        }

        if let Some(location) = self.location {
            writeln!(&mut buf, "Location:")?;
            writeln!(&mut buf, "   at {}:{}", location.file(), location.line())?;
        }

        let span_trace = format!("{}", self.span_trace);
        if !span_trace.is_empty() {
            writeln!(&mut buf, "SpanTrace:")?;
            writeln!(&mut buf, "{span_trace}")?;
        }

        write!(f, "{}", buf.trim_end())?;

        Ok(())
    }

    /// 记录错误首次产生的位置。
    fn track_caller(&mut self, location: &'static Location<'static>) {
        self.location = Some(location);
    }
}

#[instrument(level = "error", skip_all)]
/// 安装 eyre 错误报告钩子，统一日志格式。
pub fn install_custom_eyre_handler() -> eyre::Result<()> {
    eyre::set_hook(Box::new(|_error| {
        Box::new(CustomEyreHandler {
            span_trace: SpanTrace::capture(),
            location: None,
        })
    }))?;
    Ok(())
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
