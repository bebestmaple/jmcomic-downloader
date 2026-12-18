# ChapterPane/

漫画详情与章节操作页。

- `ChapterPane.vue`：封面、标题、作者、标签、章节列表、下载/导出模式切换。
- `components/ChapterDownloadPanel.vue`：选择章节创建下载任务、显示已下载状态，支持单章阅读与带确认的删除本地文件。章节是否可勾选看 `isDownloaded === true`，是否可读看 `chapterDownloadDir != null || isCbzExported === true`；因此空章节目录章节会恢复可勾选重新下载，同时已导出 CBZ 仍显示阅读按钮。
- `components/ChapterExportPanel.vue`：选择 CBZ/PDF、导出范围与进度。

数据来自 `store.pickedComic` 与后端章节接口；下载/导出事件由全局 SSE 桥接更新。返回列表时使用 `store.chapterReturnTab` 回到来源页。
