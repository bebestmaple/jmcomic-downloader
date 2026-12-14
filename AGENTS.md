# AGENTS.md

本文件面向 AI 编码助手，说明仓库整体结构、常用命令和修改约束。人类部署说明见 `README.md` 与 `docs/deploy.md`。

## 项目是什么

单用户、自托管的禁漫天堂下载器与在线漫画阅读器：

- 后端：Rust + Axum + SQLite，负责登录认证、JM 上游请求、下载调度、导出、库存扫描和阅读接口。
- 前端：Vue 3 + Pinia + Naive UI + UnoCSS，构建为纯静态资源，由后端同源提供。
- 部署：Docker / Docker Compose，目标环境是低配 NAS 或个人服务器，支持 amd64 / arm64。

桌面版已移除，不依赖 Tauri；浏览器通过 HTTP API 与 SSE 使用全部功能。

## 目录导航

| 目录 | 职责 |
| --- | --- |
| `crates/jmcomic-core/` | 与 Web 无关的核心库：JM 客户端、下载器、导出、领域类型、配置、日志、事件 |
| `crates/jmcomic-server/` | Axum 服务：认证、SQLite、路由、阅读器、维护任务、启动装配 |
| `src/` | Vue 3 前端源码 |
| `docker/` | 容器入口脚本（PUID/PGID、降权运行） |
| `docs/` | 部署、升级、备份与故障排查文档 |
| `.github/workflows/` | CI、GHCR 镜像发布、Issue 自动关闭 |
| `public/` | 原样拷贝到构建产物的静态文件 |
| `dist/`、`target/`、`node_modules/` | 生成物，禁止手改 |

每个源码目录下都有独立的 `AGENTS.md`，修改前先读对应目录的说明。

## 常用命令

```bash
# 后端
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 前端
pnpm install
pnpm run build

# 本地联调（前端 5005，代理到后端 8080）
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
- 目标设备性能有限：避免无界并发、一次性读入大文件、全库递归扫描；新增缓存必须可失效、可清理。
- 测试必须清理自己创建的图片、目录、日志和临时文件；不要在仓库里留下运行产物。
- 不引入 HTTPS/反向代理逻辑；如需公网 HTTPS，由用户外部反代。

## 推荐阅读顺序

1. `README.md` 了解功能与部署方式。
2. `crates/jmcomic-core/AGENTS.md` 与 `crates/jmcomic-core/src/AGENTS.md` 了解业务核心。
3. `crates/jmcomic-server/src/AGENTS.md` 了解 HTTP 层与数据流。
4. `src/AGENTS.md` 了解前端结构与接口适配层。
