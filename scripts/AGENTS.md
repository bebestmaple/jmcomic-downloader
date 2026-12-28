# scripts 目录说明

本目录放仓库级辅助脚本，供本地开发和 CI 调用，不参与 Rust/前端编译。

## coverage_gate.py

- 作用：读取 `cargo llvm-cov --workspace --lcov` 产物，按项目统一口径计算后端行覆盖率并执行 99% 门禁。
- 统计口径：
  - 排除 `test_support.rs` 测试夹具文件（可用 `--ignore-filename-regex` 追加）。
  - 读取源码中的 `// coverage-exclude: 原因` 行尾标注，以及 `// coverage-exclude-start` / `// coverage-exclude-end` 区域标注，剔除对应行。
  - 标注只允许用于确实不可达的防御分支（锁中毒、并发竞态、平台专属分支、日志宏续行、测试夹具/断言分支）；可测逻辑必须补真实用例，禁止用标注掩盖。
- 常用参数：`--min 99`（门禁阈值）、`--list-uncovered N`（查看剩余缺口）、`--output PATH`（写出过滤后的 lcov）。
- 调用入口：`.github/workflows/ci.yml` 的 `coverage` 任务；本地命令见根目录 `AGENTS.md` 与 `README.md`。


## e2e_smoke.py

- 作用：浏览器端冒烟与视觉回归测试，使用 Playwright 覆盖桌面（1440x900，1.25 倍分数 DPR）、手机（390x844，2.625 倍 DPR）以及独立桌面上下文。
- 覆盖链路：管理员登录 → 本地库存（`/downloaded` 筛选写 URL 刷新恢复、详情 `/comics/:id?from=downloaded` 刷新恢复、检查完整性提示、打开/退出阅读器、ArrowRight 翻页到 `page=2` 刷新后仍为 `2 / 3`）→ Webtoon 模式滚动到两页接缝并截图像素检查（纯白页面接缝区域最小亮度需 ≥230，防止分数 DPR 下透出黑线）→ 导出 CBZ 并等待 `/api/v1/exports` 记录 Completed，直接打开/刷新 `/progress?pane=export` 仍显示「CBZ 导出完成」与下载按钮 → 搜索未下载漫画并通过 Playwright 路由模拟上游详情/在线图片，验证桌面和手机点击“在线读”、在线标记、图片加载、通过注入假 EventSource + 状态化同步/库存/继续阅读路由模拟整章转正式后详情页/库存页/书架自动同步且无需刷新、退出保存进度、书架在线续读 → 设置页存储占用与磁盘余量 → 清理过期缓存 → 下载完整备份并校验 ZIP 内含 `manifest.json`（`formatVersion=2`，含 `sizeBytes`/`sha256`）、`db/jmcomic.db`、`secrets/jm.key`，自动备份开关/配置可见；本地临时实例模式下还会放入 `auto-backup-*.zip` 验证备份列表刷新显示且下载接口返回 ZIP → 卡片确认删除整本漫画并验证下载目录被删除；同时断言页面无横向溢出和脚本错误。
- 默认行为：自动用临时数据目录启动 `target/debug/jmcomic-server`，写入一本三页纯白测试漫画，跑完清理临时目录；`--base-url` 可指向已运行实例（此模式跳过删除库存测试），`--keep-data` 保留截图与数据，`--chromium` 或 `CHROMIUM_PATH` 指定浏览器路径。
- 依赖：先执行 `pnpm run build` 与 `cargo build -p jmcomic-server`；Python 环境安装 `playwright`、`pillow` 并准备 Chromium。
- 调用入口：`.github/workflows/ci.yml` 的 `e2e` 任务；本地命令 `python3 scripts/e2e_smoke.py`。
