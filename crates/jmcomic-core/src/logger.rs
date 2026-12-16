//! 日志初始化、文件轮转、级别热更新与清理。

use std::{
    io::{IsTerminal, Write},
    path::PathBuf,
    sync::OnceLock,
};

use eyre::{OptionExt, WrapErr};
use tracing::{Level, Subscriber};
use tracing_appender::{
    non_blocking::WorkerGuard,
    rolling::{RollingFileAppender, Rotation},
};
use tracing_error::ErrorLayer;
use tracing_subscriber::{
    filter::Targets,
    fmt::{format::JsonFields, layer, time::LocalTime, MakeWriter},
    layer::SubscriberExt,
    registry::LookupSpan,
    util::SubscriberInitExt,
    Layer, Registry,
};

use crate::{
    app::AppHandle,
    events::{Event, LogEvent},
    extensions::{AppHandleExt, EyreReportToMessage},
    types::LogLevel,
};

/// 把 tracing 日志行写入事件总线的写入器。
struct LogEventWriter {
    app: AppHandle,
}

impl Write for LogEventWriter {
    /// 把日志字节写入底层文件。
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let json_raw = String::from_utf8_lossy(buf).to_string();
        let _ = LogEvent { json_raw }.emit(&self.app);
        Ok(buf.len())
    }

    /// 刷新底层日志文件缓冲。
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// 日志事件写入器工厂，供 tracing subscriber 创建写入器。
struct LogEventWriterFactory {
    app: AppHandle,
}

impl MakeWriter<'_> for LogEventWriterFactory {
    /// 日志写入器类型别名，统一使用事件写入器。
    type Writer = LogEventWriter;

    /// 为指定日志级别创建文件写入器。
    fn make_writer(&self) -> Self::Writer {
        LogEventWriter {
            app: self.app.clone(),
        }
    }
}

/// 文件日志热重载回调，初始化后由服务端注入。
static RELOAD_FN: OnceLock<Box<dyn Fn() -> eyre::Result<()> + Send + Sync>> = OnceLock::new();
/// 日志级别热更新回调，初始化后由服务端注入。
static SET_LOG_LEVEL_FN: OnceLock<Box<dyn Fn(Level) -> eyre::Result<()> + Send + Sync>> =
    OnceLock::new();
/// 日志工作线程守卫，保证退出前刷新并释放后台线程。
static GUARD: OnceLock<parking_lot::Mutex<Option<WorkerGuard>>> = OnceLock::new();

/// 把业务日志级别转换为 tracing 级别。
fn to_tracing_level(level: LogLevel) -> Level {
    match level {
        LogLevel::Trace => Level::TRACE,
        LogLevel::Debug => Level::DEBUG,
        LogLevel::Info => Level::INFO,
        LogLevel::Warn => Level::WARN,
        LogLevel::Error => Level::ERROR,
    }
}

/// 只放行本项目和 HTTP 服务端的日志，避免 debug 级别被依赖库刷屏。
fn app_targets(lib_target: &str, level: Level) -> Targets {
    Targets::new()
        .with_target(lib_target, level)
        .with_target("jmcomic_server", level)
}

/// 初始化 tracing：控制台、文件日志、前端日志事件和级别过滤。
#[tracing::instrument(level = "error", skip_all)]
pub fn init(app: &AppHandle) -> eyre::Result<()> {
    let lib_module_path = module_path!();
    let lib_target = lib_module_path.split("::").next().ok_or_eyre(format!(
        "解析lib_target失败: lib_module_path={lib_module_path}"
    ))?;
    let max_level = to_tracing_level(app.get_config().read().log_level);
    let target_filter = app_targets(lib_target, max_level);
    let (target_filter_layer, target_filter_handle) =
        tracing_subscriber::reload::Layer::new(target_filter);
    let (file_layer, guard) = create_file_layer(app)?;
    let (reloadable_file_layer, reload_handle) = tracing_subscriber::reload::Layer::new(file_layer);
    let console_layer = layer()
        .with_writer(std::io::stdout)
        .with_timer(LocalTime::rfc_3339())
        .with_ansi(std::io::stdout().is_terminal())
        .with_file(true)
        .with_line_number(true)
        .pretty();
    let log_event_factory = LogEventWriterFactory { app: app.clone() };
    // 不要在这里使用 `.with_filter(...)`。tracing-subscriber 的 reload 层与
    // Filtered 层组合时，切换文件日志会丢失 FilterId 并触发 panic。
    let log_event_layer = layer()
        .with_writer(log_event_factory)
        .with_timer(LocalTime::rfc_3339())
        .with_file(true)
        .with_line_number(true)
        .json();

    Registry::default()
        .with(target_filter_layer)
        .with(reloadable_file_layer)
        .with(console_layer)
        .with(log_event_layer)
        .with(ErrorLayer::new(JsonFields::default()))
        .init();

    GUARD.get_or_init(|| parking_lot::Mutex::new(guard));
    RELOAD_FN.get_or_init(move || {
        let app = app.clone();
        Box::new(move || {
            let (file_layer, guard) = create_file_layer(&app)?;
            reload_handle.reload(file_layer).wrap_err("reload失败")?;
            *GUARD.get().ok_or_eyre("GUARD未初始化")?.lock() = guard;
            Ok(())
        })
    });

    let lib_target = lib_target.to_string();
    SET_LOG_LEVEL_FN.get_or_init(move || {
        Box::new(move |level| {
            let target_filter = app_targets(&lib_target, level);
            target_filter_handle
                .reload(target_filter)
                .wrap_err("重载日志级别失败")
        })
    });

    Ok(())
}

/// 配置变更后重建文件日志层。
#[tracing::instrument(level = "error", skip_all)]
pub fn reload_file_logger() -> eyre::Result<()> {
    RELOAD_FN.get().ok_or_eyre("RELOAD_FN未初始化")?()
}

/// 热更新日志级别。
#[tracing::instrument(level = "error", skip_all)]
pub fn set_log_level(level: LogLevel) -> eyre::Result<()> {
    let set_level = SET_LOG_LEVEL_FN
        .get()
        .ok_or_eyre("SET_LOG_LEVEL_FN未初始化")?;
    set_level(to_tracing_level(level))
}

#[tracing::instrument(level = "error", skip_all)]
/// 创建按天滚动的文件日志层。
fn create_file_layer<S>(
    app: &AppHandle,
) -> eyre::Result<(Box<dyn Layer<S> + Send + Sync>, Option<WorkerGuard>)>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    let enable_file_logger = app.get_config().read().enable_file_logger;
    if !enable_file_logger {
        // 这里不能用 `.with_filter(LevelFilter::OFF)`：reload 动态替换 Filtered 层时
        // tracing-subscriber 找不到 FilterId，会在下一次日志写入时 panic。
        let sink_layer = layer()
            .with_writer(std::io::sink)
            .with_timer(LocalTime::rfc_3339())
            .with_ansi(false)
            .with_file(true)
            .with_line_number(true)
            .json();
        return Ok((Box::new(sink_layer), None));
    }
    let logs_dir = logs_dir(app).wrap_err("获取日志目录失败")?;
    let file_appender = RollingFileAppender::builder()
        .filename_prefix("jmcomic")
        .filename_suffix("log")
        .rotation(Rotation::DAILY)
        .build(&logs_dir)
        .wrap_err("创建RollingFileAppender失败")?;
    let (non_blocking_appender, guard) = tracing_appender::non_blocking(file_appender);
    let file_layer = layer()
        .with_writer(non_blocking_appender)
        .with_timer(LocalTime::rfc_3339())
        .with_ansi(false)
        .with_file(true)
        .with_line_number(true)
        .json();
    Ok((Box::new(file_layer), Some(guard)))
}

/// 返回并确保日志目录存在。
pub fn logs_dir(app: &AppHandle) -> eyre::Result<PathBuf> {
    Ok(app.paths().logs_dir.clone())
}

/// 清理超过保留天数的文件日志。
pub fn prune_file_logs(dir: &std::path::Path, retention_days: u64) -> eyre::Result<u64> {
    if retention_days == 0 || !dir.exists() {
        return Ok(0);
    }
    let cutoff = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(retention_days * 86_400))
        .unwrap_or(std::time::UNIX_EPOCH);
    let mut removed = 0_u64;
    for entry in std::fs::read_dir(dir)? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                let message = eyre::Report::from(err).to_message(); // coverage-exclude: 日志目录项读取失败的 IO 竞态防御分支
                tracing::warn!(message, "读取日志目录项失败，已跳过"); // coverage-exclude: 日志目录项读取失败的 IO 竞态防御分支
                continue; // coverage-exclude: 日志目录项读取失败的 IO 竞态防御分支
            }
        };
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(_) => continue, // coverage-exclude: 日志元数据读取失败的 IO 竞态防御分支
        };
        if !metadata.is_file() {
            continue;
        }
        let modified = metadata.modified().unwrap_or(std::time::UNIX_EPOCH);
        if modified < cutoff {
            if let Err(err) = std::fs::remove_file(entry.path()) {
                let message = eyre::Report::from(err).to_message(); // coverage-exclude: 过期日志删除失败的 IO 防御分支
                tracing::warn!(message, path = %entry.path().display(), "删除过期日志失败");
            // coverage-exclude: 过期日志删除失败的 IO 防御分支
            } else {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        sync::OnceLock,
        time::{Duration, SystemTime},
    };

    use tracing::Level;

    use super::{
        app_targets, init, prune_file_logs, reload_file_logger, set_log_level, to_tracing_level,
    };
    use crate::{test_support::TestApp, types::LogLevel};

    /// 全局 subscriber 只能安装一次，多个用例共享同一次初始化。
    fn init_once() -> &'static TestApp {
        static INIT: OnceLock<TestApp> = OnceLock::new();
        INIT.get_or_init(|| {
            let test_app = TestApp::with_config(|config| {
                config.enable_file_logger = true;
                config.log_level = LogLevel::Debug;
            });
            init(&test_app.app).expect("初始化日志");
            test_app
        })
    }

    /// 测试用例：日志级别映射覆盖全部枚举值。
    #[test]
    fn 日志级别映射覆盖全部枚举值() {
        assert_eq!(to_tracing_level(LogLevel::Trace), Level::TRACE);
        assert_eq!(to_tracing_level(LogLevel::Debug), Level::DEBUG);
        assert_eq!(to_tracing_level(LogLevel::Info), Level::INFO);
        assert_eq!(to_tracing_level(LogLevel::Warn), Level::WARN);
        assert_eq!(to_tracing_level(LogLevel::Error), Level::ERROR);
    }

    /// 测试用例：目标过滤器只放行本项目与 HTTP 服务端。
    #[test]
    fn 目标过滤器只放行本项目与服务端() {
        let targets = app_targets("jmcomic_core", Level::DEBUG);
        assert!(targets.would_enable("jmcomic_core", &Level::DEBUG));
        assert!(targets.would_enable("jmcomic_server", &Level::DEBUG));
        assert!(!targets.would_enable("hyper", &Level::DEBUG));
    }

    /// 测试用例：初始化后可以热更新级别、重建文件日志并写事件日志。
    #[test]
    fn 初始化后可热更新与重建文件日志() {
        let test_app = init_once();
        tracing::info!("初始化后的日志会同时进入文件、控制台与事件总线");
        set_log_level(LogLevel::Warn).expect("热更新日志级别");
        tracing::warn!(answer = 42, "警告级别日志");
        reload_file_logger().expect("重建文件日志");
        set_log_level(LogLevel::Debug).expect("恢复调试级别");
        assert!(super::logs_dir(&test_app.app).is_ok());
    }

    /// 测试用例：超过保留天数的文件日志会被清理，保留期为零时直接跳过。
    #[test]
    fn 清理过期文件日志() {
        let dir = std::env::temp_dir().join(format!("jmcomic-logs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        assert_eq!(prune_file_logs(&dir.join("不存在"), 7).unwrap(), 0);
        assert_eq!(prune_file_logs(&dir, 0).unwrap(), 0);

        let old = dir.join("jmcomic.old.log");
        let fresh = dir.join("jmcomic.new.log");
        fs::write(&old, "old").unwrap();
        fs::write(&fresh, "new").unwrap();
        let stale = SystemTime::now() - Duration::from_secs(10 * 86_400);
        let file = fs::OpenOptions::new().write(true).open(&old).unwrap();
        file.set_times(fs::FileTimes::new().set_modified(stale))
            .unwrap();
        drop(file);
        fs::create_dir_all(dir.join("子目录")).unwrap();

        assert_eq!(prune_file_logs(&dir, 7).unwrap(), 1);
        assert!(!old.exists());
        assert!(fresh.exists());
        assert!(dir.join("子目录").exists());
        fs::remove_dir_all(&dir).unwrap();
    }
    /// 测试用例：禁用文件日志时使用 sink 层，写入器 flush 为无操作。
    #[test]
    fn sink层与写入器刷新() {
        use crate::extensions::AppHandleExt;
        let test_app = init_once();
        let mut config = test_app.app.get_config().read().clone();
        config.enable_file_logger = false;
        test_app.app.replace_config(config);
        let (_layer, guard) =
            super::create_file_layer::<tracing_subscriber::Registry>(&test_app.app)
                .expect("创建 sink 层");
        assert!(guard.is_none());

        let mut writer = super::LogEventWriter {
            app: test_app.app.clone(),
        };
        use std::io::Write as _;
        assert_eq!(writer.write(b"{\"message\":\"x\"}").unwrap(), 15);
        writer.flush().unwrap();
    }
}
