# jmcomic-core/src

按职责拆分的核心库源码。建议按以下顺序阅读：

1. `lib.rs`：模块导出与 crate 约束。
2. `app.rs`：`AppHandle` / `AppInner`，配置、JM 客户端、下载管理器、事件总线的共享入口。
3. `config.rs`、`paths.rs`：配置字段、归一化、数据目录布局。
4. `jm_client.rs`、`api_failover.rs`：上游请求与线路切换。
5. `downloader/`、`export/`：耗时任务与文件产物。
6. `types/`、`responses/`：领域模型与上游 DTO。
7. `events.rs`、`logger.rs`：可观测性。
8. `utils.rs`：扫描、缓存、自然排序、原子写。

## 文件速查

| 文件 | 作用 |
| --- | --- |
| `app.rs` | 应用级共享状态与配置热替换 |
| `config.rs` | 配置结构、默认值、字段归一化与 `LOW_RESOURCE_MODE` 低配预设（含自动备份开关/间隔 1–720/保留份数 1–60） |
| `paths.rs` | `AppPaths` 与 `DATA_DIR` 等环境变量 |
| `jm_client.rs` | 登录、搜索、详情、收藏、章节、图片下载 |
| `api_failover.rs` | 多域名探测、失败转移、首选线路记忆 |
| `task.rs` | 下载任务记录与状态快照 |
| `events.rs` | 事件枚举与广播总线 |
| `logger.rs` | tracing 初始化、文件日志轮转、级别热更新 |
| `utils.rs` | 元数据扫描、章节可读性判定（`is_supported_image_path` / `directory_has_readable_images`）、章节缓存、自然排序、原子写 |
| `chapter_storage.rs` | 公共章节最终落盘/替换与离线封面补齐：`finalize_chapter_directory`（按 `ChapterFinalizePolicy` 合并或替换、备份与失败回滚、写漫画/章节元数据、清目录缓存）和 `ensure_comic_cover`（按配置补下载 `cover.jpg`）；下载器与在线阅读共用，禁止各自再写一套替换逻辑 |
| `test_support.rs` | 仅测试使用的临时 `AppHandle` 夹具 |

## 修改提示

- 公开项必须写中文文档，否则 `#![deny(missing_docs)]` 会让编译失败。
- 新增缓存要定义 TTL、容量上限和失效入口。
- 文件写入优先复用 `utils::write_file_atomically`，避免半截文件。
- 测试产生的目录使用 `tempfile`，不要写到真实下载目录。
