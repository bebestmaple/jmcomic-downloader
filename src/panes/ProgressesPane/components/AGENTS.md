# ProgressesPane/components/

任务中心的三个列表视图。

- `UncompletedProgresses.vue`：未完成任务，按状态分组，提供暂停/恢复/删除。
- `CompletedProgresses.vue`：已完成任务，支持批量清理展示记录。
- `ExportProgresses.vue`：导出任务，展示 CBZ/PDF、当前章节/页数与失败原因。

列表使用虚拟滚动（`virtua`）承载大量任务；新增操作要保证任务不存在时接口幂等。
