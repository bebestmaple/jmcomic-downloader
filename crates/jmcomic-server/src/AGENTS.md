# jmcomic-server/src

服务端源码地图。请求从 `router.rs` 进入，经 `routes.rs` / `reader.rs` 调用 core，数据落地在 `db.rs`。

## 文件职责

| 文件 | 作用 |
| --- | --- |
| `main.rs` | 进程启动、实例锁、管理员引导、信号处理；保持薄 |
| `lib.rs` | 模块导出、`build_router`、监听地址解析 |
| `router.rs` | 路由表、安全响应头、SPA 回退、健康检查 |
| `routes.rs` | JM 代理、下载任务、库存、导出（含导出历史/删除/产物路径）、同步、存储与事件接口；配置/日志/备份分别拆到 `routes/config.rs`、`routes/logs.rs`、`routes/backups.rs` |
| `backup.rs` | 完整备份清单 v2 与 SHA-256 校验、ZIP 构建、备份归档校验与原子恢复、自动定时备份（启动立即检查、到期检查、单飞锁、配置变更即时触发与强制备份、保留清理、失败审计节流）、恢复前 `pre-restore-*.zip` 快照 |
| `reader.rs` | 阅读器模块入口：共享类型/常量/进程内缓存 state、封面与页面清单/图片/漫画接口；子模块 `reader/archive.rs`（目录/归档章节定位、归档扫描与页面校验）、`reader/image_service.rs`（图片流、封面缩略图、归档解压缓存、转码与单飞、缓存清理、Range 响应）、`reader/progress.rs`（进度读写、继续阅读游标分页）；内嵌测试已迁至 `reader/*_tests.rs` |
| `library.rs` | 本地库存完整性检查（目录与 CBZ/ZIP 归档章节的空目录/损坏图片/缺页摘要）与库存删除（整本/章节目录校验、活动任务拦截、进度/缓存清理、审计） |
| `flight.rs` | 通用异步单飞组件 `SingleFlight<T>`：同键并发加载只执行一次领队、等待者复用结果，完成/失败/取消后清理条目且不保留结果；在线阅读图片与阅读图片转码共用 |
| `online_reader/cache.rs` | 在线阅读通用 `TtlFlightCache<T>` 与 `OnlineChapterCache`/`OnlineComicCache`，支持 TTL、容量淘汰、按 key 单飞和 `clear` generation；测试在 `online_reader/tests.rs` |
| `online_reader.rs` | 未下载章节在线阅读：章节清单/漫画详情 TTL 缓存（`online_reader/cache.rs`：`TtlFlightCache` 按 key 单飞、容量淘汰、generation 防清空回填）、同源图片代理、打散还原与条件缓存、边读边保存到下载目录；整章齐全后调用 `jmcomic_core::chapter_storage::finalize_chapter_directory` 转正式下载（保留旧正式目录已有页）、尝试 `ensure_comic_cover` 补齐离线封面、清库存与存储缓存并广播 `OnlineChapterFinalizedEvent::Finalized`；在线续读封面 |
| `cache.rs` | 上游只读浏览接口的短 TTL 内存缓存（`UPSTREAM_CACHE_TTL_SEC`，默认 60 秒，0 禁用） |
| `storage.rs` | 各数据目录存储占用统计、60 秒单飞缓存与文件系统磁盘余量/低空间判定；下载目录中 `.在线阅读中-*` 暂存文件单列 `onlineStaging`，不计入 `downloads` 但计入总计 |
| `inventory.rs` | 本地库存列表响应的 TTL 缓存、stale-while-revalidate 后台单飞刷新、下载/导出事件自动失效监听 |
| `auth.rs` | 管理员创建、登录、会话、限流、改密、重置密码 |
| `db.rs` | SQLite 表结构、迁移、任务/审计/更新状态读写；配置/通用状态在 `db/config.rs`，用户与会话在 `db/sessions.rs`，阅读进度在 `db/progress.rs`；`Database::run_blocking` 把同步 SQLite 操作包装到 `spawn_blocking`，异步 handler 统一走它或 `spawn_blocking` 避免阻塞运行时；测试已拆分到 `db/*.rs` |
| `config_service.rs` | 配置读写、字段加密、旧配置迁移与脱敏、`LOW_RESOURCE_MODE` 预设接入 |
| `maintenance.rs` | 启动清理、每日维护、手动清理（过期会话、导出/备份/缓存/临时文件）与清理报告 |
| `state.rs` | `ServerState`、后台任务单飞锁、任务类型 |
| `error.rs` | 统一 JSON 错误与权限提示 |
| `test_support.rs` | 临时目录 + 真实 SQLite + 真实路由的测试夹具 |
| `api_tests.rs` | HTTP 集成测试 |

## 请求与数据流

- 浏览器 -> `router` -> 认证层 -> handler -> core -> SQLite/文件系统。
- 错误统一为 `{"error":{"code","message"}}`，不要返回裸字符串。
- 配置保存在 SQLite；漫画元数据保持在下载目录的 `元数据.json`。
- 阅读图片和封面缩略图缓存位于 `<data>/cache/reader-images`，可按 TTL/容量清理；在线阅读的页面按下载目录规范保存（暂存目录 `.在线阅读中-<章节目录名>-<指纹>`，整章齐全后转正式章节目录），不使用 `reader-images` 磁盘缓存。
- 在线阅读接口：`GET /api/v1/online/comics/:comic_id/chapters/:chapter_id/pages` 与 `GET .../pages/:page`；清单缓存 `state.online_reader_cache`（10 分钟 TTL、最多 64 章、单飞加载），漫画详情缓存 `state.online_comic_cache`（10 分钟 TTL、最多 32 本；`load_online_comic` 同时并行拉取详情与章节 specs），`state.online_image_flights`（`flight.rs::SingleFlight` 包装）只合并同版本进行中的图片请求，不缓存完成图。章节缓存键包含漫画 ID 与章节 ID，避免不同漫画串用同一章节；已读页写入 `<downloads>/<漫画名>/.在线阅读中-<章节目录名>-<指纹>/`，未读完整章无元数据、不进库存；`OnlineChapterTarget` 首次保存时异步扫描一次已有页面并维护内存页码集合，之后增量 O(1) 判断齐全；整章齐全后当前图片响应先返回，后台任务执行 `finalize_online_chapter`：复用 `jmcomic_core::chapter_storage::finalize_chapter_directory`（与下载器共用同章节锁、原子替换、失败回滚、写 `元数据.json`/`章节元数据.json` 并清目录/章节缓存）转正式章节目录，正式目录已有残缺页时会先合并再替换避免丢页；随后尝试 `ensure_comic_cover` 补齐 `cover.jpg`（失败仅告警、不阻断转正式），再同时失效 `inventory_cache` 与 `storage_cache` 并广播 `OnlineChapterFinalizedEvent::Finalized`，供前端自动同步详情、列表以及库存/书架状态。`TaskSnapshot` 与 `DownloadEvent::TaskUpdate` 携带 `errorReason` 失败摘要，并由 SQLite `download_tasks.error` 持久化。登录/清凭据/保存配置调用 `state.clear_upstream_caches()` 只清章节清单、漫画详情与上游响应缓存，不删除已落盘页面。图片使用版本化 URL/ETag 与条件 304，已落盘页用 `ReaderStream`（64KB 缓冲）流式返回，不整文件读入内存；空文件或读取失败回退上游；上游拉取并发上限 4，分块还原与下载器共用 `jmcomic_core::chapter_media`。
- 阅读器解析章节目录时复用 `jmcomic_core::utils::directory_has_readable_images`，页面清单跳过 0 字节图片；空目录不会被当作可读章节，导出标记保留后 CBZ/ZIP 仍可经导出目录回退阅读。
- 继续阅读用 `(updated_at, comic_id)` 游标分页；接口返回 `items`/`hasMore`/`nextCursor`，不要改回 offset。`reading_progress.comic_name`/`chapter_title` 为 schema v4 新增列（旧库升级自动补列），本地不可读时据此生成 `online=true` 的在线续读条目。
- 上游只读接口结果可进 `state.upstream_cache`；登录、清凭据、同步收藏夹、保存配置后要清空缓存，失败响应不缓存。
- 完整备份接口 `/api/v1/admin/backup` 输出 ZIP（`manifest.json` + `db/jmcomic.db` + `secrets/jm.key`），不是裸 SQLite 文件；`manifest.json` 为 `formatVersion=2`，每个条目含 `sizeBytes` 与 `sha256`。恢复走 `bootstrap.rs::restore_backup_command` / `backup.rs::restore_backup_archive`，需要先停服获取实例锁，兼容 v1 旧归档；替换前在 `<DATA_DIR>/backups/` 生成 `pre-restore-<时间>.zip` 快照（同毫秒冲突追加 `-N`，最多保留 5 份；快照失败仅告警不阻断）。自动备份由 `spawn_auto_backup` 启动后立即检查一次、之后每 600 秒检查 `auto_backup_if_due`（`auto_backup_lock` 单飞锁，抢锁失败跳过），默认关闭，配置为 `auto_backup_enabled` / `auto_backup_interval_hours`（1–720）/ `auto_backup_retention_count`（1–60）；`routes::save_config` 首次启用或调整间隔/保留份数时调用 `trigger_auto_backup`，等待锁后强制生成一次。自动备份写入 `backups/auto-backup-*.zip` 并清理旧自动备份，写 `auto_backup`/`auto_backup_failed` 审计（失败 6 小时节流）。`GET /api/v1/admin/backups` 列出备份，`GET /api/v1/admin/backups/:name` 校验文件名后流式下载并写审计。
- 存储接口：`GET /api/v1/admin/storage` 返回各分区占用、下载目录所在磁盘容量与 `lowSpace` 标记；详情来自 `state.storage_cache`（60 秒 TTL，过期后台单飞刷新），清理缓存或删除漫画后要 `invalidate()`。`POST /api/v1/admin/storage/cleanup` 按当前保留策略手动清理并写审计。
- 库存接口：`GET /api/v1/downloaded` 走 `state.inventory_cache`（TTL 取配置 `dir_scan_cache_ttl_sec`，0 表示禁用缓存直接扫描）；首次同步扫描，TTL 过期或已失效时立即返回旧快照并带 `x-inventory-stale: 1`，后台单飞刷新；响应带 `Cache-Control: no-store`。创建下载任务、删除漫画/章节、保存扫描相关配置会主动 `invalidate()`，`bootstrap.rs` 还会启动事件监听在下载完成、CBZ/PDF 导出结束时自动失效。目录扫描逻辑保持在 `get_downloaded_comics_inner`，不要绕过缓存直接扫描。
- 库存完整性接口 `GET /api/v1/library/comics/:comic_id/integrity` 由 `library.rs::check_comic_integrity` 实现：合并扫描章节目录与元数据章节，目录有可读图片时检查空目录/0 字节或解码失败图片/页码缺口；否则回退 `reader.rs::resolve_chapter_archive_path` 检查同章节 CBZ/ZIP 的中央目录、图片头与页码缺口（`inspect_archive_pages` 只读每页前 32 字节），空目录但归档可读不误报；返回 `checkedChapters`（目录或归档章节）与 `issues`（损坏文件最多 5 条、缺页最多 10 条）。
- 库存删除接口：`DELETE /api/v1/library/comics/:comic_id` 删除整本，`DELETE /api/v1/library/comics/:comic_id/chapters/:chapter_id` 删除单章，由 `library.rs` 实现；存在活动下载任务返回 409 `download_in_progress`，目标必须 canonicalize 后位于允许根目录，成功后清理阅读进度、内存阅读缓存、封面缓存（整本）与存储缓存，已导出文件不动。
- 导出历史接口：`GET /api/v1/exports` 返回最近 50 条持久化导出记录（含产物路径/状态），`DELETE /api/v1/exports/:export_id` 拒绝排队/运行中任务（409 `export_in_progress`），删除记录时同步删除导出目录内的关联产物（越界 403）并写审计；`POST /api/v1/exports/{cbz,pdf}[/chapters]` 创建任务时写记录，导出完成后更新实际产物路径与状态。SSE `/api/v1/events` 每条连接首帧发送 `event: resync`（data `connected`），供前端断线/刷新后重新拉取任务、导出历史和库状态。
- 阅读进度批量接口：`GET /api/v1/reading/progress/comic?comicId=:id` 返回当前用户该漫画各章节的阅读进度（按章节映射），供详情页章节列表标记与继续阅读。
- 安全响应头由 `router.rs::apply_security_headers` 统一添加：除 nosniff/X-Frame-Options/Referrer-Policy/Permissions-Policy 外还包含 CSP，允许同源脚本与内联样式、同源/data/blob 图片以及两个封面 CDN 域名；新增外链域必须同步更新 `CONTENT_SECURITY_POLICY`。

## 修改提示

- 新接口要同时补 `api_tests.rs` 正常、边界、未登录用例；异步路由中不要直接同步调用 SQLite、配置读写或目录扫描，统一用 `state.db.run_blocking(...)` 或 `spawn_blocking`（审计等辅助写也走 `routes.rs::record_audit_async`；`/api/v1/sync/*` 目录扫描与配置保存/清凭据/记住 JM 凭据都已放到阻塞线程池）。
- 日志读取接口 `/api/v1/logs/content` 支持 `limit`（默认 5000、最大 20000），用 `VecDeque` 只保留最近 N 条解析结果；返回顺序仍按日志从旧到新。
- 过期会话在启动时以及每日/手动维护中清理；`run_retention_cleanup` 的清理结果包含 `pruned_sessions`。
- 修改路由路径要同步前端 `src/bindings.ts`、README/部署文档。
- 涉及文件路径的接口必须 canonicalize 并校验位于允许根目录内。
