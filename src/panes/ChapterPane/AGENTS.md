# ChapterPane/

漫画详情与章节操作页。

- `ChapterPane.vue`：封面、标题、作者、标签、章节列表、下载/导出模式切换。
- `components/ChapterDownloadPanel.vue`：选择章节创建下载任务、显示已下载状态，支持单章阅读与带确认的删除本地文件。
- `components/ChapterExportPanel.vue`：选择 CBZ/PDF、导出范围与进度。

数据来自 `store.pickedComic` 与后端章节接口；下载/导出事件由全局 SSE 桥接更新。返回列表时使用 `store.chapterReturnTab` 回到来源页。
