# ChapterPane/

漫画详情与章节操作页。

- `ChapterPane.vue`：封面、标题、作者、标签、章节列表、下载/导出模式切换。
- `components/ChapterDownloadPanel.vue`：选择章节创建下载任务、显示已下载状态与章节阅读进度（已读/x/y 页）、“只看未读完”筛选、“检查完整性”异常摘要与异常章节行内“重新下载”，支持单章阅读与带确认的删除本地文件。章节是否可勾选看 `isDownloaded === true`，是否可读看 `chapterDownloadDir != null || isCbzExported === true`；因此空章节目录章节会恢复可勾选重新下载，同时已导出 CBZ 仍显示阅读按钮。完整性报告来自 `GET /api/v1/library/comics/:id/integrity`；重新下载已下载异常章节先删本地残留再创建下载任务，删除失败保留报告可重试。
- `components/ChapterExportPanel.vue`：选择 CBZ/PDF、导出范围与进度。

数据来自 `store.pickedComic` 与后端章节接口；下载/导出事件由全局 SSE 桥接更新。`ChapterPane.vue` 监听 `pickedComic`（`immediate`）调用 `getComicProgress` 为章节补阅读进度，顶部按钮优先续读最近未读完的本地章节，无本地章节时从第一话在线阅读；刷新直达详情也依赖此 immediate watch 恢复。详情 URL 带 `from` 来源，返回列表使用路由历史/`store.chapterReturnTab` 回到来源页及原筛选。
