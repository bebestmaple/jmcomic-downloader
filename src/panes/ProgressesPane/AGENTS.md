# ProgressesPane/

任务中心：下载与导出进度。

- `ProgressesPane.vue`：三个子标签（未完成、已完成、导出），汇总统计与批量操作。
- `components/UncompletedProgresses.vue`：运行中/暂停/失败任务，支持暂停、恢复、删除、显式重试与移动端“多选”批量操作；失败任务展示 `errorReason`。
- `components/CompletedProgresses.vue`：已完成下载记录与清理。
- `components/ExportProgresses.vue`：CBZ/PDF 导出中心，合并 Pinia 实时进度 `store.exportProgresses` 与服务端持久化历史（`GET /api/v1/exports`）展示，支持下载、右键/移动端删除记录（`DELETE /api/v1/exports/:id`）和空态提示；组件测试见 `ExportProgresses.component.test.ts`。

导出展示去重规则：同漫画同格式存在实时 `Processing` 时隐藏后端 Running/Pending 历史占位并优先展示真实进度；实时项在历史已有终态时不再展示运行态，等待 `jm:exports-changed` 延迟刷新清理。SSE 首帧 `resync` 或重连时触发 `jm:resync` 清理卡住项并重新拉取历史；导出结束/失败/历史变化通过 `jm:exports-changed` 刷新历史。进度主要来自 SSE 事件，统一由 `DownloadEventsBridge.vue` 写入 `store.progresses` / `store.exportProgresses`；页面首次打开时用任务列表与导出历史接口补齐快照。切换页面后进度不丢失。
