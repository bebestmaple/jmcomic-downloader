# jmcomic-server/src

服务端源码地图。请求从 `router.rs` 进入，经 `routes.rs` / `reader.rs` 调用 core，数据落地在 `db.rs`。

## 文件职责

| 文件 | 作用 |
| --- | --- |
| `main.rs` | 进程启动、实例锁、管理员引导、信号处理；保持薄 |
| `lib.rs` | 模块导出、`build_router`、监听地址解析 |
| `router.rs` | 路由表、安全响应头、SPA 回退、健康检查 |
| `routes.rs` | 配置、JM 代理、下载任务、库存、导出、日志、同步接口 |
| `reader.rs` | 阅读页面清单、图片流、封面缩略图、转码缓存、阅读进度、继续阅读游标分页 |
| `cache.rs` | 上游只读浏览接口的短 TTL 内存缓存（`UPSTREAM_CACHE_TTL_SEC`，默认 60 秒，0 禁用） |
| `storage.rs` | 各数据目录存储占用统计，供设置页存储概览使用 |
| `auth.rs` | 管理员创建、登录、会话、限流、改密、重置密码 |
| `db.rs` | SQLite 表结构、迁移、配置/用户/会话/任务/进度/审计读写 |
| `config_service.rs` | 配置读写、字段加密、旧配置迁移与脱敏 |
| `maintenance.rs` | 启动清理、每日维护、手动清理（导出/备份/缓存/临时文件）与清理报告 |
| `state.rs` | `ServerState`、后台任务单飞锁、任务类型 |
| `error.rs` | 统一 JSON 错误与权限提示 |
| `test_support.rs` | 临时目录 + 真实 SQLite + 真实路由的测试夹具 |
| `api_tests.rs` | HTTP 集成测试 |

## 请求与数据流

- 浏览器 -> `router` -> 认证层 -> handler -> core -> SQLite/文件系统。
- 错误统一为 `{"error":{"code","message"}}`，不要返回裸字符串。
- 配置保存在 SQLite；漫画元数据保持在下载目录的 `元数据.json`。
- 阅读图片和封面缩略图缓存位于 `<data>/cache/reader-images`，可按 TTL/容量清理。
- 继续阅读用 `(updated_at, comic_id)` 游标分页；接口返回 `items`/`hasMore`/`nextCursor`，不要改回 offset。
- 上游只读接口结果可进 `state.upstream_cache`；登录、清凭据、同步收藏夹、保存配置后要清空缓存，失败响应不缓存。
- 完整备份接口 `/api/v1/admin/backup` 输出 ZIP（`manifest.json` + `db/jmcomic.db` + `secrets/jm.key`），不是裸 SQLite 文件。
- 存储接口：`GET /api/v1/admin/storage` 返回各分区占用；`POST /api/v1/admin/storage/cleanup` 按当前保留策略手动清理并写审计。

## 修改提示

- 新接口要同时补 `api_tests.rs` 正常、边界、未登录用例。
- 修改路由路径要同步前端 `src/bindings.ts`、README/部署文档。
- 涉及文件路径的接口必须 canonicalize 并校验位于允许根目录内。
