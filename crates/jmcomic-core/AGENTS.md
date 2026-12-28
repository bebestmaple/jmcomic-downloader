# jmcomic-core

与 Web 框架无关的核心业务库。入口是 `src/lib.rs`，对外通过 `AppHandle` 暴露共享状态和能力。

## 功能模块

- `src/jm_client.rs` / `src/api_failover.rs`：JM 上游接口、签名、Cookie、域名故障转移与重试。
- `src/chapter_media.rs`：章节图片清单过滤/URL 组装/打散分块计算，以及 `restore_image_rgb` 打散还原；下载器和在线阅读共用，不要各自复制实现。
- `src/downloader/`：下载任务队列、章节任务、单图下载、并发控制、暂停/恢复与持久化。
- `src/export/`：CBZ / PDF 导出，导出锁、跳过策略、临时文件与事件。
- `src/types/`：领域模型（`Comic`、`ChapterInfo`、搜索结果、排序枚举等）。
- `src/responses/`：上游 JSON 的原始 DTO，只负责反序列化映射。
- `src/config.rs`：运行配置、归一化、API 域名选择与阅读转码参数。
- `src/events.rs`：下载、导出、日志以及在线阅读整章转为正式下载（`OnlineChapterFinalizedEvent`）等 SSE 事件定义。
- `src/logger.rs`：控制台/文件日志与前端日志事件。
- `src/paths.rs`：数据目录布局与环境变量覆盖。
- `src/utils.rs`：目录扫描、ID 映射缓存、自然排序、原子写文件等公共工具。

## 关键约定

- `AppHandle::new` 会启动后台任务，测试中必须在 tokio runtime 内构造（见 `src/test_support.rs`）。
- 漫画目录结构：`<download_dir>/<漫画名>/元数据.json`，章节页在章节目录或同名 `.cbz/.zip`。
- 修改目录格式、扫描缓存或文件命名时，必须同时检查旧数据兼容和缓存失效。
- 下载/导出事件通过 `EventBus` 广播；新增事件要同步前端 `src/bindings.ts`。
- 不在这里引入 Axum、Cookie、HTTP 状态码等 Web 概念。
- 新增或修改章节图片来源规则（支持格式、分块数、URL）时同时检查下载器和 `jmcomic-server/src/online_reader.rs` 的在线阅读行为。
