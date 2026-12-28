# ProgressesPane/components/

任务中心的三个列表视图。

- `UncompletedProgresses.vue`：未完成任务，展示失败原因，提供卡片内暂停/继续/重试/删除按钮；桌面保留右键批量菜单，移动端通过“多选”按钮进入勾选模式后批量继续/暂停/重试/删除。
- `CompletedProgresses.vue`：已完成任务，支持批量清理展示记录。
- `ExportProgresses.vue`：导出任务，展示 CBZ/PDF、当前章节/页数与失败原因；进度存于全局 `store.exportProgresses`，由 `DownloadEventsBridge` 订阅导出 SSE 维护。

列表直接渲染 Pinia 中的进度 Map；新增操作要保证任务不存在时接口幂等，移动端关键操作不能只依赖 hover、右键或双击。
