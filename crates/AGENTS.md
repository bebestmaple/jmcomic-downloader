# crates/

Rust workspace，包含两个 crate，依赖方向只能是 `jmcomic-server -> jmcomic-core`。

- `jmcomic-core/`：纯业务库，不依赖 Axum，也不依赖 Tauri。可被测试、CLI 或未来的其他入口复用。
- `jmcomic-server/`：Web 服务与启动装配，负责把 core 的能力暴露为 HTTP API。

## 修改原则

- 网络、下载、导出、路径规则等业务逻辑放 core；HTTP 参数校验、状态码、Cookie、SSE 放 server。
- core 不读取环境变量之外的 Web 配置，不感知请求上下文。
- server 不复制 core 的路径推导和下载状态判断，统一调用 core 的公开方法。
- 两个 crate 的公开项都要有中文文档；`cargo clippy --workspace --all-targets -- -D warnings` 必须通过。
