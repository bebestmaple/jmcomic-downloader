# jmcomic-server

Axum Web 服务。采用 `src/lib.rs` + 薄 `src/main.rs` 结构：库导出可测试模块，二进制只做启动装配。

## 启动流程

1. 读取 `DATA_DIR`（默认 `/data`）、`PORT`（默认 `9063`）等环境变量，创建目录。
2. 打开 SQLite，执行结构迁移与旧库备份。
3. 初始化配置服务、认证服务、`AppHandle`、后台任务。
4. 首次启动要求 `ADMIN_USERNAME` / `ADMIN_PASSWORD` 创建管理员。
5. 获取实例锁，启动 HTTP 服务与维护任务。

## 功能

- 单管理员认证：Argon2id 密码哈希、随机会话 Token（库中只存哈希）、HttpOnly Cookie。
- REST API：配置、JM 登录、搜索/推荐/排行/收藏/每周、下载任务、库存、导出、日志、备份、同步。
- SSE：下载/导出/日志实时事件，以及在线阅读整章转为正式下载的 `online-chapter-finalized-event`。
- 阅读器：章节目录与 CBZ/ZIP 页面、Range、ETag、按需转码缓存、阅读进度。
- 维护：启动清理、每日清理、过期导出/备份/缓存回收。

## 约束

- 业务逻辑优先放 `jmcomic-core`，这里只做 HTTP 适配。
- 公开项必须有中文文档（`#![deny(missing_docs)]`）。
- 认证中间件之外的受保护路由必须要求 `CurrentUser`；新增路由要检查未登录返回 401。
- 测试统一使用 `test_support::TestServer`，不要连接真实 JM 站点。
