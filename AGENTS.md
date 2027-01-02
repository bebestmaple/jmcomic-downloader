# AGENTS.md

本文件面向 AI 编码助手，说明仓库整体结构、常用命令和修改约束。人类部署说明见 `README.md` 与 `docs/deploy.md`。

## 项目是什么

单用户、自托管的禁漫天堂下载器与在线漫画阅读器：

- 后端：Rust + Axum + SQLite，负责登录认证、JM 上游请求、下载调度、导出、库存扫描和阅读接口。
- 前端：Vue 3 + Pinia + Naive UI + UnoCSS，构建为纯静态资源，由后端同源提供。
- 部署：Docker / Docker Compose，目标环境是低配 NAS 或个人服务器；发布镜像默认构建 linux/amd64，arm64 可按需手动触发多架构构建或本地构建。

桌面版已移除，不依赖 Tauri；浏览器通过 HTTP API 与 SSE 使用全部功能。

## 项目记忆（长期有效）

本节记录已经定型的决策和踩过的坑。除非需求明确改变，不要重新讨论或推翻。

### 产品边界

- 只做单用户自托管：一个管理员，不做注册、多租户、角色权限和共享库。
- 只做下载与阅读：搜索、推荐、收藏、每周必看是辅助入口，不扩展成通用漫画管理平台。
- 不内置 HTTPS、证书申请和反向代理；公网访问由用户在外层 Nginx/Caddy 终止 TLS。
- 不提供服务器文件浏览器；目录通过环境变量配置，库存通过扫描 `downloads` 识别。
- 目标设备是低配 NAS，可能跑在 arm64、双核、小内存上。性能优化优先保证低配可用，再追求吞吐。

### 架构决策

- `jmcomic-core` 不依赖 Axum/Tauri，承载 JM 协议、下载、导出、路径和领域模型；`jmcomic-server` 只做 HTTP 适配和启动装配。
- 前端是 Vue 3 SPA，由 Axum 同源托管；`src/bindings.ts` 是手写 Web API/SSE 适配层的统一出口，具体拆分为 `src/api/types.ts`、`http.ts`、`commands.ts`、`events.ts`，不是自动生成代码。
- v1 只支持 SQLite。配置、管理员、会话、阅读进度、下载任务快照、导出记录、审计都在数据库；漫画元数据继续用目录内的 `元数据.json`，不迁库。
- 上游只读浏览接口使用进程内短 TTL 缓存（`UPSTREAM_CACHE_TTL_SEC`，默认 60 秒，0 禁用），只缓存成功响应；登录、清凭据、同步收藏夹、保存配置会清空缓存。缓存模块在 `crates/jmcomic-server/src/cache.rs`。
- 存储占用概览使用 `StorageCache`（`crates/jmcomic-server/src/storage.rs`，默认 TTL 60 秒）：首次同步扫描一次，过期后立即返回旧快照并在后台单飞刷新；清理缓存或删除库存后必须调用 `state.storage_cache.invalidate()`，失效前启动的刷新结果会被 generation 丢弃。概览同时通过 `fs2` 返回下载目录所在文件系统的总容量/可用容量，可用低于 10% 或 5 GiB 时标记 `lowSpace`。
- 本地库存列表使用 `InventoryCache`（`crates/jmcomic-server/src/inventory.rs`，TTL 取 `dir_scan_cache_ttl_sec`，0 禁用缓存）：首次同步扫描，过期或失效后立即返回旧 JSON 并通过 `x-inventory-stale: 1` 通知前端，后台单飞刷新；创建下载任务、删除库存、保存扫描配置会主动失效，事件监听在下载完成及 CBZ/PDF 导出结束时失效。前端库存页首次加载后才显示全屏转圈，后续进入先展示已有列表并静默刷新，`stale=1` 时按递增间隔重拉；新增会改变库存文件结构的操作时记得调用 `state.inventory_cache.invalidate()`。
- 响应安全头统一由 `router.rs::apply_security_headers` 写入，包含 `Content-Security-Policy`：脚本仅同源、样式放行内联（Vue/Naive UI）、图片放行同源/data/blob 及两个封面兜底域名 `cdn-msp2.jmapiproxy2.cc`、`cdn-msp.18comic.vip`；如新增外链资源域，必须同步更新 CSP 常量并跑浏览器冒烟。HSTS 不在应用内设置，由 HTTPS 反向代理负责。
- 未下载章节在线阅读走 `online_reader.rs`：`GET /api/v1/online/comics/:comic_id/chapters/:chapter_id/pages` 返回清单（`source=online`），`GET .../pages/:page` 由服务端代取上游图片、按打散规则还原后返回同源图片；复用 `jmcomic_core::chapter_media`，不创建下载任务。边看边把已读页面保存到 `<downloads>/<漫画名>/.在线阅读中-<章节名>-<清单指纹>/`；暂存目录没有元数据，未读完整章不会出现在库存。整章页面齐全后，当前页保存请求立即返回，由后台任务原子替换为正式章节目录并写入 `元数据.json`、`章节元数据.json`，补齐封面后清空相关缓存并广播 `OnlineChapterFinalizedEvent::Finalized`，前端 `DownloadEventsBridge` 收到后自动同步漫画详情/阅读会话/列表状态，并通过 `jm:library-changed` 让库存页和书架页刷新，之后可离线阅读并出现在库存。在线章节目标在首次保存时异步扫描一次已保存页并维护内存页码集合，后续 O(1) 判断整章齐全，避免每页扫描目录；章节清单缓存在 `OnlineChapterCache`（10 分钟 TTL、最多 64 章，缓存键为漫画 ID + 章节 ID），在线阅读漫画详情缓存在 `OnlineComicCache`（10 分钟 TTL、最多 32 本，切换章节时与章节清单并行加载），两者复用 `online_reader/cache.rs::TtlFlightCache`（按 key 单飞、容量淘汰、清空用 generation 防止旧加载回填）；图片响应使用版本化 URL + ETag，已落盘页面通过异步元信息检查后直接流式读盘不回源，条件请求返回 304 且不访问上游，上游并发上限 4，还原/转码复用共享转码并发限制器；`OnlineImageFlights`（基于通用单飞组件 `flight.rs::SingleFlight`）只合并同版本进行中的请求，不保留已完成图片；阅读图片转码 `reader::image_service::transcode_to_cache`（经 `reader.rs` 重导出为 `reader::transcode_to_cache`）复用同一通用单飞组件，按缓存路径合并同图并发转码。登录/清凭据/保存配置调用 `clear_upstream_caches()` 只清章节清单、漫画详情与上游响应缓存，不删除已落盘页面；维护任务会把超期的 `.在线阅读中-*` 当孤儿临时目录清理。
- 选 SQLite 是因为单用户、零外部服务、备份就是一个文件；不要为“以后可能多用户”提前引入 MySQL/PostgreSQL 或 ORM。
- 元数据不迁库，是为了让下载目录保持可移植：把旧桌面版的 `downloads` 直接挂进来就能扫描识别，不依赖数据库。
- 启动路径与密钥来自环境变量，业务配置以 SQLite 中的值为准；设置页保存即写库并热更新，不需要重启。
- 路径类字段（下载/导出目录）始终由 `DATA_DIR`、`DOWNLOAD_DIR`、`EXPORT_DIR` 覆盖，设置页和数据库旧值都不能改；改路径要改环境变量并重启。
- 认证使用 Argon2id；会话是随机 Token，数据库只存 Token 哈希，Cookie `jm_session` 为 HttpOnly、SameSite=Lax，默认 7 天。这样数据库泄露不能直接复用会话。
- JM 账号密码只在用户勾选“记住我”时用 AES-256-GCM 加密入库；普通配置保存不能覆盖或清空它，清除凭据必须走专用接口。
- 首次启动必须提供 `ADMIN_USERNAME` / `ADMIN_PASSWORD`；已有管理员后忽略这两个变量，重置密码走专用命令。
- 日志默认写 Docker stdout；文件日志、级别、保留天数都是配置项，不用环境变量控制。默认保留 30 天。
- API 统一在 `/api/v1` 下，错误返回 `{"error":{"code","message"}}`；前端依赖这个结构做提示和 401 跳转。
- 实时进度用 SSE，不用 WebSocket：只有服务端单向推送，HTTP 反向代理更容易透传；客户端落后时发 `resync`，断线后重拉任务快照，不做事件回放。
- 前端页面按标签懒挂载，下载/导出进度统一走 SSE 桥接组件，不在每个页面重复订阅。`DownloadEventsBridge` 先注册全部 SSE 监听再拉取任务快照，并将同一漫画的在线阅读整章转正式、下载完成、导出完成事件按漫画 ID 合并为排队同步，避免连续事件重复发同步请求或旧响应覆盖新状态。
- 配置自动保存统一走 `src/utils/configSave.ts`：`AppContent.vue` 加载配置后记录 JSON 快照基线，只有真实变化才防抖调用 `saveConfig`，保存按串行队列执行且失败不更新基线；页面内触发保存的按钮统一用 `saveConfigIfChanged(store.config)`，不要各自直接调用 `save_config`，避免刷新页面或未改动时重复写配置。
- 前端使用自建 History API 路由（`src/router.ts`，不引入 vue-router）：`/search`、`/recommend`、`/bookshelf`、`/favorite`、`/weekly`、`/downloaded`、`/progress`、`/comics/:id`、`/reader/:comicId/:chapterId`；各标签页筛选/分页写入 query 并从 URL 初始化，漫画详情带 `from` 来源，阅读器页码写 `page`，阅读器返回优先依赖 `history.state.readerBack`；刷新、前进后退与直接打开均按路由恢复。无路由环境（组件单测）回退 `useStore()`；根路径 `/` 会被 replace 整理为 `/search`（保留合法查询参数），未知路径也 replace 为 `/search`。
- 阅读进度保存走 `ReaderPane/progressSaveQueue.ts`（`ReadingProgressSaveQueue`），并由 `ReaderPane/useReaderProgress.ts` 封装防抖提交与已读/未读操作：防抖快照按页面串行提交、合并为最新快照并保留 keepalive 标记；`onBeforeUnmount` 调用 `flushPendingOnUnmount()` 用最近快照补交防抖中的进度，保证 popstate 清空会话后仍能保存。
- Vite 只固定拆分 `vue`/`pinia` 与图标库分块，不把 `naive-ui` 整包打成单 chunk，让组件按页面懒加载拆包并避免 500KB 警告。

### 数据与任务生命周期

- 数据目录：`downloads/` 漫画、`exports/` 导出、`tmp/` 临时文件、`logs/` 文件日志、`db/jmcomic.db`、`secrets/jm.key`、`cache/reader-images/` 阅读缓存。
- 下载使用 `.下载中-*` 临时目录，在线阅读使用 `.在线阅读中-*` 暂存目录，完成后原子替换；启动时恢复中断的替换备份并跳过两类临时目录，清理 `.part`、原子写临时文件、0 字节图片和过期孤儿目录。
- 运行中/排队中的下载任务重启后自动续跑；暂停任务保持暂停；失败任务不自动重试。
- 导出任务不跨重启恢复，上次运行中的任务标记为 `Interrupted`，由用户重新发起；导出文件默认不自动清理（`exportRetentionDays=0`）。
- 维护任务启动时先跑一次，之后默认每 24 小时一次：孤儿临时目录 24 小时、临时 ZIP、过期导出、日志、7 天前已结束的下载快照、30 天前审计/导出记录，以及过期会话（启动时也会清理一次）；手动清理复用同一套规则。
- 日志在线查看默认只返回最近 5000 行（可通过 `limit` 调整，最大 20000 行），按行流式解析并用定长窗口保留最新记录，避免大文件整份进浏览器内存；需要完整内容时使用日志下载接口。
- 库存扫描支持 `dir_fmt` 允许的任意层级分类目录。现有递归扫描是为这个需求设计的，不要为了“更快”直接换成只扫一层；优化前先读 `utils.rs` 的扫描说明。
- SQLite 使用 WAL；不要把数据库放在 NFS/SMB 等网络文件系统上。备份至少包含 `db/jmcomic.db` 与 `secrets/jm.key`。
- 完整备份归档格式为 `formatVersion=2`：`manifest.json` 记录每个条目的 `path`/`sizeBytes`/`sha256`，构建时边写 ZIP 边流式计算摘要；实现集中在 `crates/jmcomic-server/src/backup.rs`。恢复命令 `jmcomic-server restore-backup <zip>` 需要服务停止（会获取实例锁），校验路径白名单、大小、SHA-256 与 SQLite 文件头后在 `<DATA_DIR>/backups/` 生成 `pre-restore-<时间>.zip` 快照（同一毫秒冲突追加 `-N` 序号，最多保留 5 份；快照失败只告警不阻断），再暂存并原子替换，失败回滚且不改现有数据，兼容旧版 `formatVersion=1` 无校验归档。
- 自动备份默认关闭（`auto_backup_enabled=false`），间隔 `auto_backup_interval_hours` 默认 24（归一化 1–720），保留 `auto_backup_retention_count` 默认 7（归一化 1–60）；`backup.rs` 启动后立即检查一次，之后每 600 秒检查是否到期，`auto_backup_lock` 单飞锁避免与配置触发的检查并发重复备份；保存配置首次启用自动备份或调整间隔/保留份数时 `trigger_auto_backup` 立即申请锁并强制生成一次。备份写入 `<DATA_DIR>/backups/auto-backup-*.zip` 并按份数清理旧自动备份，写 `auto_backup`/`auto_backup_failed` 审计（失败审计 6 小时节流）。设置页通过 `GET /api/v1/admin/backups` 列出备份、`GET /api/v1/admin/backups/:name` 下载（文件名白名单校验、流式返回、审计）；恢复命令后打印快照路径。
- 导出任务记录持久化到 SQLite（含产物路径与状态），`GET /api/v1/exports` 返回最近 50 条历史，`DELETE /api/v1/exports/:id` 拒绝排队/运行中任务（409 `export_in_progress`），删除记录时同步删除导出目录内关联产物（越界 403）并写审计；导出中心把实时进度与持久化历史按漫画+格式去重，优先展示实时 `Processing`，SSE 首帧 `resync` 后刷新历史与库状态。导出产物路径支持 CBZ/PDF 单章、合并 PDF 与跳过已导出等策略。
- 库存完整性检查 `GET /api/v1/library/comics/:id/integrity`（`library.rs`）合并扫描章节目录与元数据章节：目录有可读图片时检查空目录/损坏或 0 字节图片/页码缺口；目录为空或缺失时回退检查同章节 CBZ/ZIP 归档是否可解析、归档内图片头是否可识别及页码缺口，归档可读不误报，既无目录页也无归档时才报告空目录；返回检查章节数（目录或归档章节）与摘要（最多 5 个坏文件、10 个缺页）；前端章节面板可展示异常并触发重新下载。PDF 仅用于导出，不在阅读/完整性检查范围内。
- 本地库存删除接口：`DELETE /api/v1/library/comics/:comic_id` 删除整本下载目录，`DELETE /api/v1/library/comics/:comic_id/chapters/:chapter_id` 只删除该章节目录。必须校验目标目录 canonicalize 后位于下载根目录/漫画目录内；存在 Pending/Downloading/Paused 任务时返回 409 `download_in_progress`。删除成功后同步清空阅读进度、内存阅读缓存、整本删除时清理封面缩略图缓存、写审计事件（`delete_downloaded_comic` / `delete_downloaded_chapter`）并失效存储概览缓存；已导出的 PDF/CBZ 不删除。

### 阅读器决策

- 章节来源分三种：已下载目录、`exports/` 中同名 CBZ/ZIP、以及未下载章节的在线阅读（`source=online`）。前端统一用 `src/utils/chapter.ts::isChapterLocallyReadable` 判定本地可读：有 `chapterDownloadDir` 或 `isCbzExported` 走本地接口，否则走 `/api/v1/online/...`；章节列表展示全部章节，支持本地/在线章节连续切换。
- 未下载章节在章节列表中显示“在线读”，漫画详情页顶部“开始阅读”在本地无章节时从第一话在线打开（有本地已下载章节时优先续读最近未读完章节，否则打开第一个本地章节）；阅读器底栏对在线来源显示“在线”标记，页面可正常使用翻页、Webtoon、预取、重试和进度保存，不创建下载任务；已读页面会边看边落到下载目录隐藏暂存目录，整章齐全后自动转正式章节。
- 章节列表显示阅读进度（已读或“x/y 页”）并支持“只看未读完”筛选；漫画详情挂载时（`pickedComic` watch `immediate`）就拉取 `GET /api/v1/reading/progress/comic?comicId=...` 为全部章节补进度标记，已读完的章节不作为“继续阅读”目标。慢加载时不要重复请求或用旧漫画结果覆盖新漫画。
- 继续阅读记录可来自本地或在线阅读：`reading_progress` 保存可选的 `comic_name`/`chapter_title`（schema v4，旧库自动补列并先备份），本地校验不可读时按名称回退为 `online=true` 的在线续读条目；书架点击在线条目会拉取上游漫画详情后打开阅读器。
- 归档只读 ZIP 中央目录，单页按需解压，不整包展开；跳过 `ComicInfo.xml`、目录项和加密项；按归档内路径自然排序。
- 图片转码默认关闭。开启后按浏览器 `Accept` 选择 WebP/JPEG/PNG，只有结果严格小于原图才写缓存，失败回退原图；服务端不做 AVIF 编码。
- 转码并发按 CPU 核心数一半限制在 1–4；同一缓存路径的并发转码通过 `flight.rs::SingleFlight` 单飞合并，完成后不保留结果；缓存有 TTL 和容量上限，属于可再生数据。
- 阅读手势、预加载页数、双页/RTL、Webtoon 都要兼顾手机和平板；低配设备自动降低预取，不能一次性把整章图片塞进 DOM。Webtoon 仅对当前页前后窗口挂载 `<img>`（当前页后取 `preloadAhead`，前保留 2 页，至少前瞻 2 页），窗口外保留带比例占位的空元素，窗口随滚动移动自动挂载/卸载。
- 阅读器图片预取统一走 `ReaderPane/imagePrefetchQueue.ts`（并发上限 2、按 `readerPrefetch.ts` 由近到远排序、窗口变化/切章/退出时取消过期请求）；下一章预取在章末前 4 页触发，清单请求带 `AbortSignal`，并预热前 2–3 张图片。前端 `utils/chapter.ts` 缓存成功且非空的章节页清单 5 分钟（最多 12 章），缓存键区分本地/在线来源，单次请求超过 20 秒会中止并提示超时；`store.openReader` 会缓存漫画详情，书架在线续读优先复用其中仍包含目标章节的缓存。新增相关行为要同步测试与文档。

### 部署与发布

- 默认端口 `9063`；`SERVER_ADDR` 优先级高于 `PORT`。
- 容器入口按 `PUID`/`PGID` 修正 `/data` 属主后降权运行；`auto` 只做浅层检查，避免每次启动遍历整库；`DATA_CHOWN=never` 可跳过。
- `LOW_RESOURCE_MODE=true`（或 `1/yes/on`）会在配置加载与保存归一化后套用低配预设（`Config::apply_low_resource_preset`）：收敛并发、关闭转码、限制缓存与更新检查频率，且不会放大用户已设得更保守的值。
- 镜像发布到 GHCR：`Publish.yml` 通过 `workflow_run` 等待 `CI` 成功且来源是分支 push 后才发布（PR 的 CI 不触发），`v*` 标签与 `workflow_dispatch` 也可触发；默认仅 `linux/amd64`，需要 arm64 时手动指定 `platforms=linux/amd64,linux/arm64`。CI 对纯 Markdown 变更走 `paths-ignore`。
- 当前主线是 `reader` 分支；`main`、`web` 是历史分支，不要在新功能上并行维护三套实现。

### 当前状态

- 项目由 Tauri 桌面版改造而来；桌面壳、Tauri 命令和前端直连调用已移除，不要恢复。
- 大型文件已按职责拆分：`routes.rs` 的配置/日志/备份在 `routes/{config,logs,backups}.rs`，`db.rs` 的配置/会话/进度在 `db/{config,sessions,progress}.rs`，阅读器 Webtoon 布局在 `ReaderPane/useReaderWebtoonLayout.ts`；继续扩展时优先沿用对应模块，不要重新堆回单文件。
- `reader` 分支已具备：Web 登录、SQLite 配置与任务持久化、URL 路由与刷新/返回状态恢复（筛选分页/详情/阅读器页码）、搜索/推荐/书架续读/收藏/每周、章节下载、CBZ/PDF 导出与持久化导出历史（去重/删除/SSE resync）、库存扫描/完整性体检/异常章节重下与删除（章节/整本/批量）、章节级阅读进度标记与继续阅读、可靠的串行阅读进度保存、目录与 CBZ/ZIP 阅读、未下载章节在线阅读（边读边保存到下载目录、整章自动转正式已下载并补齐离线封面、前端自动同步状态、书架可续读）、已下载漫画更新检查（只标注不下载）、存储概览（缓存、在线阅读暂存分区 + 磁盘余量与低空间预警）、CSP 安全头、带 SHA-256 校验的备份、自动定时备份/备份列表下载/恢复前快照与 `restore-backup` 命令、`LOW_RESOURCE_MODE` 低配预设、Playwright 冒烟与 Webtoon 接缝视觉回归、SSE 进度、Docker/GHCR 发布和完整目录文档。
- 质量目标是 99% 覆盖率；新增或修改逻辑必须补测试，不要以“历史代码没测”为理由跳过。前端用 `pnpm test`（Vitest，纯逻辑测试默认 node 环境；需要挂载组件的测试在文件首行写 `// @vitest-environment happy-dom`，用 `@vue/test-utils` 并 mock `bindings.ts`），提交前需通过 `pnpm run lint`、`pnpm run format:check`（CI 的 `web` job 同样执行）与 `pnpm run build`；后端用 `cargo test --workspace`。
- 后端覆盖率门禁为 `mkdir -p target/coverage && cargo llvm-cov --workspace --lcov --output-path target/coverage/lcov.info --ignore-run-fail && python3 scripts/coverage_gate.py target/coverage/lcov.info --min 99`。统计口径排除 `test_support.rs` 测试夹具；确实不可达的防御分支（锁中毒、并发竞态、平台专属分支、日志宏多行续行、测试专用断言等）可在行尾加 `// coverage-exclude: 原因` 标注，禁止用它掩盖可测逻辑，能补测试的优先补测试。
- 明确不做：多用户、文件浏览、桌面端、元数据入库、内置 HTTPS、AVIF 服务端编码。
- 更新检查只回答“站点有没有新章节”，绝不能顺手创建下载任务（那是 `POST /api/v1/downloaded/update` 的行为）；频率由 `comicUpdateCheckMinIntervalHours` / `BatchSize` / `DelaySec` / `CooldownMinutes` 控制，默认不自动跑（`AutoHours=0`）。
- “更新库存”和“检查更新”都会逐本请求站点，二者必须共用 `JobKind::SiteScan` 互斥；新增库存类后台任务时也要占用它，否则会同时打两轮请求。
- 检查失败会写进 `comic_update_status.error`，前端必须单独显示“检查失败”，不能落回“已是最新”的外观。
- 检查结果记的是当时本地已下载章节数；本地章节变了就算过期，只能提示“待复核”，不能继续宣称“更新 +N”。
- 页面和弹窗都走 `defineAsyncComponent` 按需加载，新增页面记得沿用；`DownloadEventsBridge` 这类全局事件桥必须保持同步加载，否则会漏事件。
- 登录失败按来源计数（5 次 / 10 分钟）锁定 10 分钟；默认不信任任何代理头，按 TCP 连接地址计数（测试环境无连接信息时记为 `direct`）。只有 `TRUST_PROXY=true` 时才优先取 `X-Real-IP`，其次取 `X-Forwarded-For` 最右侧一项；直连部署禁止开启。

### 已知坑

- 生成导出文件名不要用 `Path::with_extension` 替换章节名，章节名里的点会被截断；应在原名后追加扩展名。
- 前端开发服务器代理到 `127.0.0.1:8080`，而服务端默认 `9063`；联调时显式 `PORT=8080`，否则代理打空。
- 两个 Rust 库都启用了 `#![deny(missing_docs)]`，新增公开项必须写中文文档，否则编译失败。
- 修改 DTO、枚举序列化名或接口路径时，必须同步 `src/api/types.ts` / `src/api/commands.ts`（对外仍由 `src/bindings.ts` 导出）、相关页面和测试。
- 未下载章节在线阅读的图片必须经服务端同源代理（不要在前端直接引用上游图片地址，CSP 只放行同源与封面 CDN）；在线章节分块还原与下载器共用 `jmcomic_core::chapter_media::restore_image_rgb` / `build_chapter_image_specs`，不要复制两套打散算法。
- 删除库存只动下载目录，不动 `exports/`；不要为了“省事”把已导出归档一起删掉。阅读缓存和进度清理是删除流程的一部分，新增相关缓存时记得接入失效逻辑。
- 章节目录是否“已下载”以可读性为准：至少包含一张非空的受支持图片（当前层普通文件）才算可读并写入 `chapterDownloadDir`/`isDownloaded`；空目录或仅有元数据时清空这两个字段但保留 `isCbzExported`/`isPdfExported` 标记，前端据此允许重新勾选下载，同时已导出的归档仍可阅读。库存扫描与阅读器共用 `jmcomic_core::utils::directory_has_readable_images` / `is_supported_image_path`，不要复制一套判定。
- 存储概览、清理、删除库存与清配置缓存后要检查 `storage_cache` 失效；新增目录统计不要绕过 `StorageCache` 在请求线程同步遍历大目录。
- `scripts/e2e_smoke.py` 在 CI 的 `e2e` job 运行，含分数 DPR（桌面 1.25、手机 2.625）、Webtoon 纯白页间接缝像素检查、URL 刷新恢复（库存筛选/详情/阅读器页码）、完整性与重新下载入口、导出历史持久化/导出中心刷新、自动备份开启即时生成真实备份、列表/下载，以及用 Playwright 路由模拟上游的桌面/手机在线阅读、在线续读和横向溢出检查；修改 Webtoon 布局、阅读器主题、在线阅读入口、路由或 CSP 后必须本地跑一次。
- 测试结束要删除自己创建的图片、目录、日志和临时文件；不要写入真实 `downloads/`。

## 目录导航

| 目录 | 职责 |
| --- | --- |
| `crates/jmcomic-core/` | 与 Web 无关的核心库：JM 客户端、下载器、导出、领域类型、配置、日志、事件 |
| `crates/jmcomic-server/` | Axum 服务：认证、SQLite、路由、阅读器、维护任务、启动装配 |
| `src/` | Vue 3 前端源码 |
| `docker/` | 容器入口脚本（PUID/PGID、降权运行） |
| `docs/` | 部署、升级、备份与故障排查文档 |
| `scripts/` | 覆盖率门禁等仓库辅助脚本（Python，CI 直接调用） |
| `.github/workflows/` | CI、GHCR 镜像发布、Issue 自动关闭 |
| `public/` | 原样拷贝到构建产物的静态文件 |
| `dist/`、`target/`、`node_modules/` | 生成物，禁止手改 |

每个源码目录下都有独立的 `AGENTS.md`，修改前先读对应目录的说明；`.github` 这类纯配置目录不单独放文档，约定集中写在本文件。

## 常用命令

```bash
# 后端
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
# 后端覆盖率报告与 99% 门禁（需安装 cargo-llvm-cov 与 llvm-tools-preview）
mkdir -p target/coverage && cargo llvm-cov --workspace --lcov --output-path target/coverage/lcov.info --ignore-run-fail
python3 scripts/coverage_gate.py target/coverage/lcov.info --min 99

# 前端
pnpm install
pnpm run lint
pnpm run format:check
pnpm test
pnpm run build

# 浏览器冒烟（需先构建前后端，安装 playwright、pillow 与 Chromium）
python3 scripts/e2e_smoke.py

# 本地联调（前端 5005，代理到后端 8080；两个终端分别执行）
DATA_DIR=./data PORT=8080 cargo run -p jmcomic-server
pnpm run dev

# 容器
docker compose up -d --build
```

## 关键约束

- 所有公开 Rust API 必须有中文文档注释；两个库已启用 `#![deny(missing_docs)]`。
- 代码注释、提交信息使用中文；提交信息遵循 Conventional Commits，例如 `fix: 修复阅读进度边界`。
- 配置、用户、会话、任务在 SQLite；漫画元数据仍是下载目录下的 `元数据.json`，不要迁进数据库。
- 下载任务重启后自动续跑；导出任务不恢复，由用户重新发起。
- 阅读图片缓存位于 `<data>/cache/reader-images`，属于可再生数据，不能当作唯一副本。
- 目标设备性能有限：避免无界并发、一次性读入大文件、无界递归扫描；新增缓存必须可失效、可清理。
- 修改代码必须补测试，覆盖正常、边界、异常和性能敏感路径；覆盖率目标是 99%。
- 测试必须清理自己创建的图片、目录、日志和临时文件；不要在仓库里留下运行产物。
- 不引入 HTTPS/反向代理逻辑；如需公网 HTTPS，由用户外部反代。

## 推荐阅读顺序

1. `README.md` 了解功能与部署方式。
2. `crates/jmcomic-core/AGENTS.md` 与 `crates/jmcomic-core/src/AGENTS.md` 了解业务核心。
3. `crates/jmcomic-server/src/AGENTS.md` 了解 HTTP 层与数据流。
4. `src/AGENTS.md` 了解前端结构与接口适配层。
