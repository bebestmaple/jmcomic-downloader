# docker/

容器运行辅助文件。

- `entrypoint.sh`：容器入口。按 `PUID`/`PGID` 修正 `/data` 属主，使用 `setpriv` 降权后启动服务；`DATA_CHOWN` 可关闭自动 chown。
- 根目录 `Dockerfile` 使用多阶段构建：前端 `pnpm build`、Rust release 编译、运行时仅保留二进制与静态资源。
- 根目录 `docker-compose.yml` 面向部署；`docker-compose.build.yml` 用于本地构建镜像。

## 约定

- 入口脚本必须兼容 `sh`（不是所有镜像都有 bash）。
- 不写死 UID/GID；默认 `1000:1000`，允许环境变量覆盖。
- 新增运行时依赖要同步 Dockerfile、CI 容器冒烟测试和 `docs/deploy.md`。
