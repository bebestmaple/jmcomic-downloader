# .github/workflows/

持续集成与发布流水线。

- `ci.yml`：三个作业
  1. 前端：安装 pnpm、`pnpm run build`、`pnpm test`。
  2. Rust：`cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`。
  3. Docker：构建镜像并启动容器做健康检查冒烟。
- `Publish.yml`：构建并推送多架构镜像到 `ghcr.io/bebestmaple/jmcomic-downloader`，使用 `concurrency` 避免同一 ref 并发发布。
- `close-default-title-issue.yml`：关闭标题为默认模板的无效 Issue。

## 注意

- 分支尚未可构建时可使用 `[skip ci]`，但发布前必须本地跑完整 CI 等价命令。
- 修改缓存、镜像源或构建参数时，同时验证 amd64/arm64。
- 不在工作流里打印密钥、Token 或用户数据。
