# ProgressesPane/

任务中心：下载与导出进度。

- `ProgressesPane.vue`：三个子标签（未完成、已完成、导出），汇总统计与批量操作。
- `components/UncompletedProgresses.vue`：运行中/暂停/失败任务，支持暂停、恢复、删除、显式重试与移动端“多选”批量操作；失败任务展示 `errorReason`。
- `components/CompletedProgresses.vue`：已完成下载记录与清理。
- `components/ExportProgresses.vue`：CBZ/PDF 导出任务进度与结果，只读 Pinia 全局 `store.exportProgresses`；组件测试见 `ExportProgresses.component.test.ts`。

进度主要来自 SSE 事件，统一由 `DownloadEventsBridge.vue` 写入 `store.progresses` / `store.exportProgresses`；页面首次打开时用任务列表接口补齐快照。切换页面后进度不丢失。
