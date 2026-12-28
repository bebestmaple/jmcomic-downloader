# ChapterPane/components/

章节页的操作面板。

- `ChapterDownloadPanel.vue`：章节多选、全选、批量下载、单章阅读/重试、阅读进度标记与“只看未读完”、完整性检查及异常章节重新下载、删除本地章节；调用 `commands.createDownloadTasks / createDownloadTask`、`commands.checkComicIntegrity`、`commands.deleteDownloadedChapter`，删除成功后触发 `jm:reading-progress` 事件并调用 `reload` 刷新漫画详情。重新下载已下载异常章节会先删残留再建任务；组件测试覆盖在线读入口、进度筛选、完整性展示与重下失败重试。
- `ChapterExportPanel.vue`：CBZ/PDF、整本/选中章节导出；订阅导出事件展示进度。

面板不直接操作 DOM 外的全局状态，章节选择状态尽量留在本组件，提交时再写入后端。空章节目录由后端返回 `isDownloaded` 缺失、`isCbzExported` 可能为 `true` 的形态，前端不要用 `chapterDownloadDir` 或导出标记阻断重新下载勾选。章节进度来自 `getComicProgress`（按章节），与下载状态分开渲染，不把进度误当成 `isDownloaded`。
