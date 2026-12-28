# SettingsDialog/components/

设置弹窗的分区表单组件。

- 每个分区只负责自己的字段与校验提示，配置对象由父组件 `../SettingsDialog.vue` 传入并回写。
- 下载/目录格式、导出策略、网络并发、阅读转码、服务端清理分别位于五个分区，不要跨分区放字段。
- `SettingField.vue` 提供标签、说明、控件的统一布局；`SettingHint.vue` 展示帮助与风险提示。
- `ServerSettings.vue` 的存储占用卡片展示各目录明细（含单独列出的“在线阅读暂存” `onlineStaging`，对应下载目录中的 `.在线阅读中-*`，不计入下载占用）、下载目录所在磁盘总容量/可用容量/可用百分比与低空间预警（可用 <10% 或 <5 GiB），说明统计缓存 60 秒且清理/删除后立即刷新；容量文本统一使用 `src/utils/formatBytes.ts`。
- 字段命名与后端 `Config` 的 camelCase 序列化保持一致。
- 修改字段后同步：后端 `Config`、归一化逻辑、设置页、README 环境变量/说明、相关测试。
