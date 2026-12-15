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
